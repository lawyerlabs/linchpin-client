//! Linux cutover orchestration. `crate::stack` supplies the Compose adapter; the tests
//! supply fixtures.
//!
//! Evidence is independently supplied by the adapter: these types do not
//! perform release, backup, restore, or health verification. A trusted operator
//! surface is responsible for collecting approval; the driver binds it to the
//! installation, evidence and one persisted, strictly increasing generation.

use super::{
    Event, Intent, State,
    journal::{self, Binding},
};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const HEALTH_BUDGET: Duration = Duration::from_secs(10);

/// A separate affirmative decision, consumed by `apply` even when it fails.
pub struct ApplyDecision {
    pub binding: Binding,
    pub approved: Intent,
    pub affirmative: bool,
}

/// Adapter assertion bound to the approved target and generation.
pub struct VerifiedIdentity {
    pub binding: Binding,
    pub reference: String,
    pub verified: bool,
}

/// Adapter assertion of a retained copy that a rollback can restore.
/// A discarded scratch restore archive does not meet this contract.
pub struct BackupCapability {
    pub binding: Binding,
    pub previous: String,
    pub reference: String,
    pub available: bool,
    pub restore_verified: bool,
}

/// Only post-intent effects are exposed. Errors and unknown outcomes are failures.
/// Health adapters must enforce the deadline on all I/O and process waits and
/// return errors on timeout. This synchronous driver cannot preempt an adapter.
pub trait Effects {
    type Error;
    fn apply(&mut self, binding: &Binding, intent: &Intent) -> Result<(), Self::Error>;
    fn new_health(&mut self, binding: &Binding, intent: &Intent, deadline: Instant) -> Result<bool, Self::Error>;
    fn rollback(&mut self, binding: &Binding, intent: &Intent) -> Result<(), Self::Error>;
    fn rollback_needs_restart(&self) -> bool {
        false
    }
    fn previous_health(&mut self, binding: &Binding, intent: &Intent, deadline: Instant) -> Result<bool, Self::Error>;
}

fn bounded_health<E>(deadline: Instant, check: impl FnOnce(Instant) -> Result<bool, E>) -> Event {
    if Instant::now() < deadline && matches!(check(deadline), Ok(true)) && Instant::now() < deadline { Event::Healthy } else { Event::Unhealthy }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Aborted,
    Succeeded,
    RolledBack,
    RollbackReady,
    ManualRecovery,
    /// Journal failures may leave durable state uncertain and require investigation.
    JournalError(journal::Error),
}

pub struct Driver {
    directory: PathBuf,
    target: String,
}

impl Driver {
    pub fn new(directory: impl AsRef<Path>, target: String) -> Self {
        Self { directory: directory.as_ref().to_owned(), target }
    }

    /// Read-only restart observation: never invokes effects or replays an intent.
    pub fn observe(&self) -> Result<journal::Status, journal::Error> {
        journal::status(&self.directory)
    }

    pub fn apply<E: Effects>(
        &self,
        decision: ApplyDecision,
        candidate: VerifiedIdentity,
        previous: VerifiedIdentity,
        backup: BackupCapability,
        effects: &mut E,
    ) -> Outcome {
        if !decision.affirmative
            || decision.binding.target != self.target
            || candidate.binding != decision.binding
            || previous.binding != decision.binding
            || backup.binding != decision.binding
            || candidate.reference != decision.approved.inputs.approved_prepared_release
            || previous.reference != decision.approved.inputs.previous_verified_identity
            || backup.previous != previous.reference
            || backup.reference != decision.approved.verified_backup
            || !candidate.verified
            || !previous.verified
            || !backup.available
            || !backup.restore_verified
        {
            return Outcome::Aborted;
        }
        let binding = decision.binding;
        let Some(state) = State::begin(decision.approved.inputs) else {
            return Outcome::Aborted;
        };
        let State::PersistIntent(intent) = state.transition(Event::BackupVerified(backup.reference)) else {
            return Outcome::Aborted;
        };
        let attempt = match journal::begin_bound(&self.directory, binding.clone(), intent.clone()) {
            Ok(attempt) => attempt,
            Err(error) => return Outcome::JournalError(error),
        };
        let mut state = State::PersistIntent(intent).transition(Event::IntentPersisted);
        loop {
            state = match state {
                State::Apply(ref intent) => {
                    state.clone().transition(if effects.apply(&binding, intent).is_ok() { Event::ApplySucceeded } else { Event::ApplyFailed })
                }
                State::CheckNewHealth(ref intent) => state
                    .clone()
                    .transition(bounded_health(Instant::now() + HEALTH_BUDGET, |deadline| effects.new_health(&binding, intent, deadline))),
                State::Rollback(ref intent) => {
                    let restored = effects.rollback(&binding, intent).is_ok();
                    if restored && effects.rollback_needs_restart() {
                        return match attempt.finish(journal::Terminal::RollbackReady) {
                            Ok(()) => Outcome::RollbackReady,
                            Err(error) => Outcome::JournalError(error),
                        };
                    }
                    state.clone().transition(if restored { Event::RollbackSucceeded } else { Event::RollbackFailed })
                }
                State::CheckPreviousHealth(ref intent) => state
                    .clone()
                    .transition(bounded_health(Instant::now() + HEALTH_BUDGET, |deadline| effects.previous_health(&binding, intent, deadline))),
                State::Succeeded | State::RolledBack | State::ManualRecovery => {
                    let (terminal, outcome) = match state {
                        State::Succeeded => (journal::Terminal::Succeeded, Outcome::Succeeded),
                        State::RolledBack => (journal::Terminal::VerifiedRollback, Outcome::RolledBack),
                        _ => (journal::Terminal::ManualRecovery, Outcome::ManualRecovery),
                    };
                    return match attempt.finish(terminal) {
                        Ok(()) => outcome,
                        Err(error) => Outcome::JournalError(error),
                    };
                }
                _ => return Outcome::JournalError(journal::Error::Uncertain),
            };
        }
    }
}

#[cfg(test)]
mod backup_fixture;
#[cfg(all(test, feature = "compose-rehearsal", target_os = "linux"))]
mod docker_fixture;
#[cfg(all(test, feature = "compose-rehearsal", target_os = "linux"))]
mod joint_fixture;

#[cfg(test)]
mod tests;
