use super::*;
use crate::cutover::Inputs;
use crate::prepare::{
    ImageEngine, PullError,
    feed::{FeedError, ReleaseFeed},
    operation::{Choice, Completion, execute_with, preview_with},
    outcome,
};
use crate::release::tests::verify_synthetic;
use std::io::ErrorKind;

const TARGET: &str = "fixture-target";

#[derive(Default)]
struct Fake {
    calls: Vec<&'static str>,
    apply_fails: bool,
    new_unhealthy: bool,
    health_times_out: bool,
    rollback_fails: bool,
    previous_unhealthy: bool,
    damage_journal: Option<PathBuf>,
}
impl Effects for Fake {
    type Error = ErrorKind;
    fn apply(&mut self, binding: &Binding, _: &Intent) -> Result<(), Self::Error> {
        assert_eq!(binding.target, TARGET);
        self.calls.push("apply");
        if self.apply_fails { Err(ErrorKind::Other) } else { Ok(()) }
    }
    fn new_health(&mut self, _: &Binding, _: &Intent, deadline: Instant) -> Result<bool, Self::Error> {
        assert!(deadline > Instant::now());
        self.calls.push("new health");
        if let Some(path) = &self.damage_journal {
            std::fs::write(path.join("cutover-journal.json"), b"corrupt").unwrap();
        }
        if self.health_times_out { Err(ErrorKind::TimedOut) } else { Ok(!self.new_unhealthy) }
    }
    fn rollback(&mut self, _: &Binding, _: &Intent) -> Result<(), Self::Error> {
        self.calls.push("rollback");
        if self.rollback_fails { Err(ErrorKind::Other) } else { Ok(()) }
    }
    fn previous_health(&mut self, _: &Binding, _: &Intent, deadline: Instant) -> Result<bool, Self::Error> {
        assert!(deadline > Instant::now());
        self.calls.push("previous health");
        Ok(!self.previous_unhealthy)
    }
}
fn evidence(generation: u64) -> (ApplyDecision, VerifiedIdentity, VerifiedIdentity, BackupCapability) {
    let binding = Binding { target: TARGET.into(), generation };
    let approved = Intent {
        inputs: Inputs { approved_prepared_release: "candidate".into(), previous_verified_identity: "previous".into() },
        verified_backup: "backup".into(),
    };
    (
        ApplyDecision { binding: binding.clone(), approved: approved.clone(), affirmative: true },
        VerifiedIdentity { binding: binding.clone(), reference: approved.inputs.approved_prepared_release, verified: true },
        VerifiedIdentity { binding: binding.clone(), reference: approved.inputs.previous_verified_identity.clone(), verified: true },
        BackupCapability {
            binding,
            reference: approved.verified_backup,
            previous: approved.inputs.previous_verified_identity,
            available: true,
            restore_verified: true,
        },
    )
}
fn driver(directory: impl AsRef<Path>) -> Driver {
    Driver::new(directory, TARGET.into())
}
fn run(driver: &Driver, fake: &mut Fake) -> Outcome {
    let (decision, candidate, previous, backup) = evidence(1);
    driver.apply(decision, candidate, previous, backup, fake)
}
#[test]
fn success_requires_new_health_and_durable_terminal() {
    let root = tempfile::tempdir().unwrap();
    let driver = driver(root.path());
    let mut fake = Fake::default();
    assert_eq!(run(&driver, &mut fake), Outcome::Succeeded);
    assert_eq!(fake.calls, ["apply", "new health"]);
    let approved = evidence(1).0;
    assert_eq!(
        driver.observe(),
        Ok(journal::Status::Terminal { binding: approved.binding, intent: approved.approved, outcome: journal::Terminal::Succeeded })
    );
}
#[test]
fn backup_and_decision_and_identity_are_independent_prerequisites() {
    let root = tempfile::tempdir().unwrap();
    let driver = driver(root.path());
    let mut fake = Fake::default();
    for mode in 0..11 {
        let (mut decision, mut candidate, mut previous, mut backup) = evidence(1);
        match mode {
            0 => backup.available = false,
            1 => backup.restore_verified = false,
            2 => decision.affirmative = false,
            3 => candidate.verified = false,
            4 => previous.binding.generation += 1,
            5 => backup.binding.generation += 1,
            6 => candidate.reference = "substitute".into(),
            7 => previous.reference = "substitute".into(),
            8 => backup.reference = "substitute".into(),
            9 => backup.previous = "unrelated-previous".into(),
            _ => decision.binding.target = "unrelated-target".into(),
        }
        assert_eq!(driver.apply(decision, candidate, previous, backup, &mut fake), Outcome::Aborted);
    }
    assert!(fake.calls.is_empty());
    assert_eq!(driver.observe(), Ok(journal::Status::Empty));
}
#[test]
fn completed_approval_cannot_be_reapplied_after_restart_or_a_later_attempt() {
    let root = tempfile::tempdir().unwrap();
    let mut fake = Fake::default();
    assert_eq!(run(&driver(root.path()), &mut fake), Outcome::Succeeded);
    fake.calls.clear();
    assert_eq!(run(&driver(root.path()), &mut fake), Outcome::JournalError(journal::Error::ApprovalConflict));
    assert!(fake.calls.is_empty());
    let (decision, candidate, previous, backup) = evidence(2);
    assert_eq!(driver(root.path()).apply(decision, candidate, previous, backup, &mut fake), Outcome::Succeeded);
    fake.calls.clear();
    assert_eq!(run(&driver(root.path()), &mut fake), Outcome::JournalError(journal::Error::ApprovalConflict));
    assert!(fake.calls.is_empty());
}
#[test]
fn journal_failure_prevents_mutation_and_terminal_error_is_not_success() {
    let root = tempfile::tempdir().unwrap();
    let mut fake = Fake::default();
    assert!(matches!(run(&driver(root.path().join("missing")), &mut fake), Outcome::JournalError(_)));
    assert!(fake.calls.is_empty());
    let driver = driver(root.path());
    fake.damage_journal = Some(root.path().into());
    assert!(matches!(run(&driver, &mut fake), Outcome::JournalError(_)));
    assert_eq!(driver.observe(), Ok(journal::Status::Interrupted));
}
#[test]
fn bad_health_rolls_back_and_checks_previous() {
    let root = tempfile::tempdir().unwrap();
    let driver = driver(root.path());
    let mut fake = Fake { new_unhealthy: true, ..Fake::default() };
    assert_eq!(run(&driver, &mut fake), Outcome::RolledBack);
    assert_eq!(fake.calls, ["apply", "new health", "rollback", "previous health"]);
    assert!(matches!(driver.observe(), Ok(journal::Status::Terminal { outcome: journal::Terminal::VerifiedRollback, .. })));
}
#[test]
fn apply_error_and_health_timeout_use_rollback_in_order() {
    let root = tempfile::tempdir().unwrap();
    let mut fake = Fake { apply_fails: true, ..Fake::default() };
    assert_eq!(run(&driver(root.path()), &mut fake), Outcome::RolledBack);
    assert_eq!(fake.calls, ["apply", "rollback", "previous health"]);
    let root = tempfile::tempdir().unwrap();
    let mut fake = Fake { health_times_out: true, ..Fake::default() };
    assert_eq!(run(&driver(root.path()), &mut fake), Outcome::RolledBack);
    assert_eq!(fake.calls, ["apply", "new health", "rollback", "previous health"]);
    assert_eq!(
        bounded_health(Instant::now(), |_| -> Result<bool, ErrorKind> { panic!("expired budget must not invoke the adapter") }),
        Event::Unhealthy
    );
}
#[test]
fn failed_rollback_or_previous_health_needs_manual_recovery() {
    for rollback_fails in [true, false] {
        let root = tempfile::tempdir().unwrap();
        let mut fake = Fake { new_unhealthy: true, rollback_fails, previous_unhealthy: true, ..Fake::default() };
        assert_eq!(run(&driver(root.path()), &mut fake), Outcome::ManualRecovery);
    }
}
#[test]
fn fresh_driver_observes_interruption_without_replay() {
    let root = tempfile::tempdir().unwrap();
    let decision = evidence(1).0;
    drop(journal::begin_bound(root.path(), decision.binding, decision.approved).unwrap());
    let driver = driver(root.path());
    assert_eq!(driver.observe(), Ok(journal::Status::Interrupted));
    let mut fake = Fake::default();
    assert!(matches!(run(&driver, &mut fake), Outcome::JournalError(_)));
    assert!(fake.calls.is_empty());
}

const FIXTURE: &str = include_str!("../../../../../linchpin/contracts/firm-apps/fixtures/release-v3-envelope.json");

struct FixtureFeed;
impl ReleaseFeed for FixtureFeed {
    fn fetch_current(&self) -> Result<Vec<u8>, FeedError> {
        Ok(FIXTURE.as_bytes().to_vec())
    }
}
struct ExactEngine;
impl ImageEngine for ExactEngine {
    fn pull(&mut self, reference: &str) -> Result<String, PullError> {
        Ok(reference.to_owned())
    }
}

/// preview + execute over the signed fixture, asserting the durable outcome is
/// `Prepared` for the verified release; returns the opaque cutover reference
/// derived from that release id/revision.
fn prepare_release(directory: &Path) -> String {
    let feed = FixtureFeed;
    let candidate = preview_with(&feed, verify_synthetic).unwrap();
    let expected = outcome::ReleaseIdentity::from(candidate.release());
    let completion = execute_with(candidate, Choice::Confirm, &feed, directory, &mut ExactEngine, verify_synthetic).unwrap();
    assert!(matches!(completion, Completion::Attempted(Ok(_))));
    assert!(matches!(
        outcome::status(directory).unwrap(),
        outcome::Status::Prepared { identity, .. } if identity == expected
    ));
    format!("{}-{}", expected.release_id, expected.revision)
}

/// Apply an intent bound to `release_ref`, with the candidate identity reference
/// supplied separately so a mismatched binding can also be exercised.
fn cutover_attempt(directory: &Path, release_ref: &str, candidate_ref: &str, fake: &mut Fake) -> Outcome {
    let binding = Binding { target: TARGET.into(), generation: 1 };
    let approved = Intent {
        inputs: Inputs { approved_prepared_release: release_ref.into(), previous_verified_identity: "previous".into() },
        verified_backup: "backup".into(),
    };
    let candidate = VerifiedIdentity { binding: binding.clone(), reference: candidate_ref.into(), verified: true };
    let previous = VerifiedIdentity { binding: binding.clone(), reference: approved.inputs.previous_verified_identity.clone(), verified: true };
    let backup = BackupCapability {
        binding: binding.clone(),
        reference: approved.verified_backup.clone(),
        previous: approved.inputs.previous_verified_identity.clone(),
        available: true,
        restore_verified: true,
    };
    Driver::new(directory, TARGET.into()).apply(ApplyDecision { binding, approved, affirmative: true }, candidate, previous, backup, fake)
}

#[test]
fn prepared_signed_release_drives_success_and_is_never_replayed() {
    let root = tempfile::tempdir().unwrap();
    let release_ref = prepare_release(root.path());
    let mut fake = Fake::default();
    // A candidate identity reference different from the approved prepared release
    // aborts before any effect or journal mutation.
    assert_eq!(cutover_attempt(root.path(), &release_ref, "unrelated-release", &mut fake), Outcome::Aborted);
    assert!(fake.calls.is_empty());
    assert_eq!(journal::status(root.path()).unwrap(), journal::Status::Empty);
    assert_eq!(cutover_attempt(root.path(), &release_ref, &release_ref, &mut fake), Outcome::Succeeded);
    assert_eq!(fake.calls, ["apply", "new health"]);
    assert!(matches!(
        driver(root.path()).observe(),
        Ok(journal::Status::Terminal { intent, outcome: journal::Terminal::Succeeded, .. }) if intent.inputs.approved_prepared_release == release_ref
    ));
    fake.calls.clear();
    assert_eq!(cutover_attempt(root.path(), &release_ref, &release_ref, &mut fake), Outcome::JournalError(journal::Error::ApprovalConflict));
    assert!(fake.calls.is_empty());
}

#[test]
fn prepared_signed_release_unhealthy_new_rolls_back_and_is_never_replayed() {
    let root = tempfile::tempdir().unwrap();
    let release_ref = prepare_release(root.path());
    let mut fake = Fake { new_unhealthy: true, ..Fake::default() };
    assert_eq!(cutover_attempt(root.path(), &release_ref, &release_ref, &mut fake), Outcome::RolledBack);
    assert_eq!(fake.calls, ["apply", "new health", "rollback", "previous health"]);
    assert!(matches!(
        driver(root.path()).observe(),
        Ok(journal::Status::Terminal { intent, outcome: journal::Terminal::VerifiedRollback, .. }) if intent.inputs.approved_prepared_release == release_ref
    ));
    fake.calls.clear();
    assert_eq!(cutover_attempt(root.path(), &release_ref, &release_ref, &mut fake), Outcome::JournalError(journal::Error::ApprovalConflict));
    assert!(fake.calls.is_empty());
}

#[test]
fn prepared_signed_release_interrupted_cutover_is_not_replayed() {
    let root = tempfile::tempdir().unwrap();
    let release_ref = prepare_release(root.path());
    assert!(matches!(outcome::status(root.path()).unwrap(), outcome::Status::Prepared { .. }));
    let approved = Intent {
        inputs: Inputs { approved_prepared_release: release_ref.clone(), previous_verified_identity: "previous".into() },
        verified_backup: "backup".into(),
    };
    drop(journal::begin_bound(root.path(), Binding { target: TARGET.into(), generation: 1 }, approved).unwrap());
    let driver = driver(root.path());
    assert_eq!(driver.observe(), Ok(journal::Status::Interrupted));
    let mut fake = Fake::default();
    assert!(matches!(cutover_attempt(root.path(), &release_ref, &release_ref, &mut fake), Outcome::JournalError(_)));
    assert!(fake.calls.is_empty());
}
