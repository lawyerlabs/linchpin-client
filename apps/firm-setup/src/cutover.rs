//! Pure cutover protocol. All evidence and side effects are supplied by a future driver.
//!
//! The caller must independently verify the approved, prepared candidate and the
//! previous installed identity before constructing `Inputs`. These identifiers are
//! references to that evidence, not verification performed by this module. The
//! driver must serialize operations, durably persist the complete intent before
//! acknowledging it, and make health checks external and bounded (including a
//! timeout). An error or unknown result must never be reported as healthy.

// Fixture orchestration only; not compiled into the installer.
#[cfg(all(target_os = "linux", any(test, feature = "compose-rehearsal")))]
pub mod driver;
pub mod journal;

/// References to evidence already verified by the caller, not release verification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inputs {
    pub approved_prepared_release: String,
    pub previous_verified_identity: String,
}

/// The complete intent that must survive a process interruption.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Intent {
    pub inputs: Inputs,
    pub verified_backup: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    VerifyBackup(Inputs),
    PersistIntent(Intent),
    Apply(Intent),
    CheckNewHealth(Intent),
    Rollback(Intent),
    CheckPreviousHealth(Intent),
    Succeeded,
    RolledBack,
    ManualRecovery,
    /// An existing intent was observed at startup; it is never automatically replayed.
    Interrupted(Intent),
    Aborted,
}

/// Results are assertions by the driver; failure includes timeout and unknown outcome.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    BackupVerified(String),
    BackupFailed,
    IntentPersisted,
    IntentPersistenceFailed,
    ApplySucceeded,
    ApplyFailed,
    Healthy,
    Unhealthy,
    RollbackSucceeded,
    RollbackFailed,
}

impl State {
    /// Reject missing evidence references. This does not verify the evidence itself.
    pub fn begin(inputs: Inputs) -> Option<Self> {
        if inputs.approved_prepared_release.trim().is_empty() || inputs.previous_verified_identity.trim().is_empty() {
            None
        } else {
            Some(Self::VerifyBackup(inputs))
        }
    }

    /// Startup with an outstanding durable intent always requires operator recovery.
    pub fn interrupted(intent: Intent) -> Self {
        Self::Interrupted(intent)
    }

    /// Invalid or out-of-order results leave the state unchanged.
    pub fn transition(self, event: Event) -> Self {
        match (self, event) {
            (Self::VerifyBackup(inputs), Event::BackupVerified(backup)) if !backup.trim().is_empty() => {
                Self::PersistIntent(Intent { inputs, verified_backup: backup })
            }
            (Self::VerifyBackup(_), Event::BackupFailed) => Self::Aborted,
            (Self::PersistIntent(intent), Event::IntentPersisted) => Self::Apply(intent),
            (Self::PersistIntent(_), Event::IntentPersistenceFailed) => Self::Aborted,
            (Self::Apply(intent), Event::ApplySucceeded) => Self::CheckNewHealth(intent),
            (Self::Apply(intent), Event::ApplyFailed) | (Self::CheckNewHealth(intent), Event::Unhealthy) => Self::Rollback(intent),
            (Self::CheckNewHealth(_), Event::Healthy) => Self::Succeeded,
            (Self::Rollback(intent), Event::RollbackSucceeded) => Self::CheckPreviousHealth(intent),
            (Self::Rollback(_), Event::RollbackFailed) | (Self::CheckPreviousHealth(_), Event::Unhealthy) => Self::ManualRecovery,
            (Self::CheckPreviousHealth(_), Event::Healthy) => Self::RolledBack,
            (state, _) => state,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Event, Inputs, State};

    fn start() -> State {
        State::begin(Inputs { approved_prepared_release: "candidate".into(), previous_verified_identity: "previous".into() }).unwrap()
    }

    fn persisted() -> State {
        start().transition(Event::BackupVerified("backup".into())).transition(Event::IntentPersisted)
    }

    #[test]
    fn prerequisites_and_order_are_required() {
        assert!(State::begin(Inputs { approved_prepared_release: String::new(), previous_verified_identity: "old".into() }).is_none());
        assert!(State::begin(Inputs { approved_prepared_release: "new".into(), previous_verified_identity: " ".into() }).is_none());
        let initial = start();
        assert_eq!(initial.clone().transition(Event::IntentPersisted), initial);
        assert_eq!(initial.clone().transition(Event::BackupVerified(String::new())), initial);
        assert_eq!(initial.clone().transition(Event::BackupFailed), State::Aborted);
        let pending = initial.transition(Event::BackupVerified("backup".into()));
        assert_eq!(pending.clone().transition(Event::ApplySucceeded), pending);
        assert_eq!(pending.transition(Event::IntentPersistenceFailed), State::Aborted);
    }

    #[test]
    fn success_requires_external_health_after_apply() {
        let applying = persisted();
        assert_eq!(applying.clone().transition(Event::Healthy), applying);
        let checking = applying.transition(Event::ApplySucceeded);
        assert!(matches!(checking, State::CheckNewHealth(_)));
        assert_eq!(checking.transition(Event::Healthy), State::Succeeded);
    }

    #[test]
    fn failure_requires_rollback_and_previous_health() {
        for failing in [persisted().transition(Event::ApplyFailed), persisted().transition(Event::ApplySucceeded).transition(Event::Unhealthy)] {
            assert!(matches!(failing, State::Rollback(_)));
            assert_eq!(failing.clone().transition(Event::RollbackFailed), State::ManualRecovery);
            let checking = failing.transition(Event::RollbackSucceeded);
            assert!(matches!(checking, State::CheckPreviousHealth(_)));
            assert_eq!(checking.clone().transition(Event::Unhealthy), State::ManualRecovery);
            assert_eq!(checking.transition(Event::Healthy), State::RolledBack);
        }
    }

    #[test]
    fn restart_never_replays_intent() {
        let State::Apply(intent) = persisted() else { panic!("expected intent") };
        let interrupted = State::interrupted(intent);
        for event in [Event::IntentPersisted, Event::ApplySucceeded, Event::RollbackSucceeded, Event::Healthy] {
            assert_eq!(interrupted.clone().transition(event), interrupted);
        }
    }
}
