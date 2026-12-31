//! Joint disposable rehearsal: synthetic archive restore and separate runtime rollback.
use super::{backup_fixture, docker_fixture, *};
use crate::cutover::Inputs;
use std::{path::Path, time::Duration};

struct Joint {
    docker: docker_fixture::Fixture<docker_fixture::Docker>,
    backup: backup_fixture::Fixture,
    evidence: backup_fixture::Evidence,
    binding: Binding,
    intent: Intent,
    fail_rollback: bool,
    calls: Vec<&'static str>,
}

impl Drop for Joint {
    fn drop(&mut self) {
        if self.docker.cleanup().is_err() {
            eprintln!("fixture cleanup failed; inspect daemon state before retrying");
        }
    }
}

impl Joint {
    fn check(&self, binding: &Binding, intent: &Intent) -> Result<(), ()> {
        if *binding == self.binding && *intent == self.intent { Ok(()) } else { Err(()) }
    }
    fn docker_intent(&self) -> Intent {
        Intent {
            inputs: Inputs { approved_prepared_release: "fixture-candidate".into(), previous_verified_identity: "fixture-previous".into() },
            verified_backup: self.intent.verified_backup.clone(),
        }
    }
    fn approval(&mut self) -> (ApplyDecision, VerifiedIdentity, VerifiedIdentity, BackupCapability) {
        let binding = self.binding.clone();
        let intent = self.intent.clone();
        (
            ApplyDecision { binding: binding.clone(), approved: intent.clone(), affirmative: true },
            VerifiedIdentity { binding: binding.clone(), reference: intent.inputs.approved_prepared_release, verified: true },
            VerifiedIdentity { binding: binding.clone(), reference: intent.inputs.previous_verified_identity.clone(), verified: true },
            BackupCapability {
                binding,
                previous: intent.inputs.previous_verified_identity,
                reference: intent.verified_backup,
                available: self.backup.is_running(),
                // The retained child verifies this invocation's exact archive
                // before returning inspect evidence. No second archive is used.
                restore_verified: true,
            },
        )
    }
}
impl Effects for Joint {
    type Error = ();
    fn apply(&mut self, binding: &Binding, intent: &Intent) -> Result<(), ()> {
        self.check(binding, intent)?;
        // Require a fresh, correlated reply from the same child immediately
        // before any Docker mutation. It is a process-lifetime capability only.
        let current = self.backup.confirm_retained(Instant::now() + Duration::from_secs(10)).map_err(|_| ())?;
        if current != self.evidence {
            return Err(());
        }
        self.calls.push("apply");
        self.docker.apply(binding, &self.docker_intent()).map_err(|_| ())
    }
    fn new_health(&mut self, binding: &Binding, intent: &Intent, deadline: Instant) -> Result<bool, ()> {
        self.check(binding, intent)?;
        self.calls.push("new health");
        self.docker.new_health(binding, &self.docker_intent(), deadline).map_err(|_| ())
    }
    fn rollback(&mut self, binding: &Binding, intent: &Intent) -> Result<(), ()> {
        self.check(binding, intent)?;
        self.calls.push("restore");
        if self.fail_rollback {
            // Inject loss of the actual retained child. The real protocol call
            // below must fail before any runtime rollback can be invoked.
            self.backup.expire().map_err(|_| ())?;
        }
        let restored = self.backup.restore(Instant::now() + Duration::from_secs(10)).map_err(|_| ())?;
        if restored != self.evidence || restored.identifiers().1 != intent.verified_backup {
            return Err(());
        }
        self.calls.push("runtime rollback");
        self.docker.rollback(binding, &self.docker_intent()).map_err(|_| ())
    }
    fn previous_health(&mut self, binding: &Binding, intent: &Intent, deadline: Instant) -> Result<bool, ()> {
        self.check(binding, intent)?;
        self.calls.push("previous health");
        self.docker.previous_health(binding, &self.docker_intent(), deadline).map_err(|_| ())
    }
}

fn setup(image: &str, child: &Path, mode: docker_fixture::Candidate, fail_rollback: bool) -> Joint {
    // NewRetained verifies the archive from this invocation before inspect.
    // Encrypted digests from independently created archives are not comparable.
    let mut backup = backup_fixture::Fixture::start(child).unwrap();
    let evidence = backup.inspect(Instant::now() + Duration::from_secs(10)).unwrap();
    let (attempt, backup_id) = evidence.identifiers();
    let binding = Binding { target: format!("fixture-{attempt}"), generation: 1 };
    let intent = Intent {
        inputs: Inputs { approved_prepared_release: format!("candidate-{attempt}"), previous_verified_identity: format!("previous-{attempt}") },
        verified_backup: backup_id,
    };
    let docker = docker_fixture::Fixture::new(docker_fixture::Docker, image.to_owned(), mode).unwrap();
    let mut joint = Joint { docker, backup, evidence, binding, intent, fail_rollback, calls: Vec::new() };
    joint.docker.create(false).unwrap();
    assert!(joint.docker.health(false, Instant::now() + Duration::from_secs(10)).unwrap());
    joint
}

#[test]
fn opt_in_joint_disposable_rehearsal() {
    if std::env::var("LINCHPIN_CUTOVER_JOINT_OPT_IN").as_deref() != Ok("yes") {
        return;
    }
    let image = std::env::var("LINCHPIN_CUTOVER_FIXTURE_IMAGE_ID").expect("trusted full local image ID required");
    let child = std::env::var("LINCHPIN_CUTOVER_BACKUP_CHILD").expect("trusted absolute child binary required");
    assert!(Path::new(&child).is_absolute());
    for (mode, fail, expected) in [
        (docker_fixture::Candidate::Healthy, false, Outcome::Succeeded),
        (docker_fixture::Candidate::Unhealthy, false, Outcome::RolledBack),
        (docker_fixture::Candidate::Unhealthy, true, Outcome::ManualRecovery),
    ] {
        let root = tempfile::tempdir().unwrap();
        let mut joint = setup(&image, Path::new(&child), mode, fail);
        let driver = Driver::new(root.path(), joint.binding.target.clone());
        let (decision, candidate, previous, backup) = joint.approval();
        assert_eq!(driver.apply(decision, candidate, previous, backup, &mut joint), expected);
        match expected {
            Outcome::Succeeded => assert_eq!(joint.calls, ["apply", "new health"]),
            Outcome::RolledBack => assert_eq!(joint.calls, ["apply", "new health", "restore", "runtime rollback", "previous health"]),
            Outcome::ManualRecovery => assert_eq!(joint.calls, ["apply", "new health", "restore"]),
            _ => unreachable!(),
        }
        assert!(joint.docker.cleanup().is_ok());
        println!("synthetic cutover outcome: {expected:?}");
    }
    expired_backups_rehearsal(&image, &child);
    interrupted_intent_rehearsal(&image, &child);
}

fn expired_backups_rehearsal(image: &str, child: &str) {
    for expire_after_approval in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let mut joint = setup(image, Path::new(child), docker_fixture::Candidate::Healthy, false);
        let driver = Driver::new(root.path(), joint.binding.target.clone());
        if !expire_after_approval {
            joint.backup.expire().unwrap();
        }
        let (decision, candidate, previous, backup) = joint.approval();
        if expire_after_approval {
            joint.backup.expire().unwrap();
        }
        let outcome = driver.apply(decision, candidate, previous, backup, &mut joint);
        if expire_after_approval {
            assert_eq!(outcome, Outcome::ManualRecovery);
            assert_eq!(joint.calls, ["restore"]);
        } else {
            assert_eq!(outcome, Outcome::Aborted);
            assert_eq!(driver.observe(), Ok(journal::Status::Empty));
            assert!(joint.calls.is_empty());
        }
        assert!(joint.docker.health(false, Instant::now() + Duration::from_secs(10)).unwrap());
        assert!(joint.docker.cleanup().is_ok());
        println!("expired backup did not mutate the runtime: {outcome:?}");
    }
}

fn interrupted_intent_rehearsal(image: &str, child: &str) {
    let root = tempfile::tempdir().unwrap();
    let mut joint = setup(image, Path::new(child), docker_fixture::Candidate::Healthy, false);
    drop(journal::begin_bound(root.path(), joint.binding.clone(), joint.intent.clone()).unwrap());
    let driver = Driver::new(root.path(), joint.binding.target.clone());
    assert_eq!(driver.observe(), Ok(journal::Status::Interrupted));
    let (decision, candidate, previous, backup) = joint.approval();
    assert!(matches!(driver.apply(decision, candidate, previous, backup, &mut joint), Outcome::JournalError(_)));
    assert!(joint.calls.is_empty());
    assert!(joint.docker.health(false, Instant::now() + Duration::from_secs(10)).unwrap());
    assert!(joint.docker.cleanup().is_ok());
    println!("interrupted intent observed without replay");
}
