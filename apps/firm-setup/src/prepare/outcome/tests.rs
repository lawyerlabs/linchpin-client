use super::*;
use crate::release::IMAGE_ROLES_V4;
use crate::release::tests::{synthetic_v3, synthetic_v4, verify_synthetic};

fn release() -> VerifiedRelease {
    verify_synthetic(&synthetic_v3("published")).unwrap()
}

fn begin(directory: &Path) -> Result<Attempt, Error> {
    begin_for(directory, &release())
}

fn roles() -> Vec<String> {
    IMAGE_ROLES.iter().map(|role| (*role).to_owned()).collect()
}

#[test]
fn prepared_and_failed_outcomes_survive_reopen() {
    let root = tempfile::tempdir().unwrap();
    let attempt = begin(root.path()).unwrap();
    let id = attempt.id();
    let stored: Record = serde_json::from_slice(&fs::read(root.path().join(RECORD)).unwrap()).unwrap();
    assert_eq!(stored.identity, ReleaseIdentity::from(&release()));
    assert!(matches!(status(root.path()).unwrap(), Status::Interrupted));
    attempt.finish(Terminal::Prepared { verified_roles: roles() }).unwrap();
    let release = release();
    let expected = ReleaseIdentity {
        release_id: release.manifest().release_id.clone(),
        revision: release.manifest().revision,
        manifest_hash: release.manifest_hash(),
    };
    assert_eq!(status(root.path()).unwrap(), Status::Prepared { attempt: id, identity: expected.clone(), verified_roles: roles() });
    let next = begin(root.path()).unwrap();
    assert_ne!(id, next.id());
    let id = next.id();
    next.finish(Terminal::Failed { verified_roles: roles()[..2].to_vec(), class: FailureClass::PullFailed }).unwrap();
    assert_eq!(
        status(root.path()).unwrap(),
        Status::Failed { attempt: id, identity: expected, verified_roles: roles()[..2].to_vec(), class: FailureClass::PullFailed }
    );
}

#[test]
fn active_or_abandoned_attempt_blocks_writers_and_is_not_success() {
    let root = tempfile::tempdir().unwrap();
    let attempt = begin(root.path()).unwrap();
    assert!(matches!(begin(root.path()), Err(Error::Busy)));
    drop(attempt);
    assert_eq!(status(root.path()).unwrap(), Status::Interrupted);
    assert!(matches!(begin(root.path()), Err(Error::Busy)));
}

#[test]
fn simultaneous_writers_have_only_one_owner() {
    let root = tempfile::tempdir().unwrap();
    let barrier = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        let first = scope.spawn(|| {
            barrier.wait();
            begin(root.path())
        });
        let second = scope.spawn(|| {
            barrier.wait();
            begin(root.path())
        });
        let results = [first.join().unwrap(), second.join().unwrap()];
        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
        assert_eq!(results.iter().filter(|result| matches!(result, Err(Error::Busy))).count(), 1);
    });
    assert_eq!(status(root.path()).unwrap(), Status::Interrupted);
}

#[test]
fn invalid_roles_cannot_be_recorded_as_success() {
    let root = tempfile::tempdir().unwrap();
    let attempt = begin(root.path()).unwrap();
    assert_eq!(attempt.finish(Terminal::Prepared { verified_roles: roles()[..2].to_vec() }), Err(Error::InvalidOutcome));
    assert_eq!(status(root.path()).unwrap(), Status::Interrupted);
}

#[test]
fn foreign_or_partial_record_is_never_replaced() {
    let root = tempfile::tempdir().unwrap();
    let record = root.path().join(RECORD);
    std::fs::write(&record, b"{\"format\":").unwrap();
    assert_eq!(status(root.path()), Err(Error::Corrupt));
    assert_eq!(begin(root.path()).err(), Some(Error::Corrupt));
    assert_eq!(std::fs::read(&record).unwrap(), b"{\"format\":");
}

#[test]
fn unbound_existing_record_fails_closed() {
    let root = tempfile::tempdir().unwrap();
    let bytes = br#"{"format":1,"attempt":1,"terminal":{"Prepared":{"verified_roles":["app","auth","share","init","backup","tailscale"]}}}"#;
    fs::write(root.path().join(RECORD), bytes).unwrap();
    assert_eq!(status(root.path()), Err(Error::Corrupt));
    assert_eq!(begin(root.path()).err(), Some(Error::Corrupt));
    assert_eq!(fs::read(root.path().join(RECORD)).unwrap(), bytes);
}

#[test]
fn changed_record_is_not_overwritten_by_finish() {
    let root = tempfile::tempdir().unwrap();
    let attempt = begin(root.path()).unwrap();
    let record = root.path().join(RECORD);
    std::fs::write(&record, b"foreign").unwrap();
    assert_eq!(attempt.finish(Terminal::Prepared { verified_roles: roles() }), Err(Error::Corrupt));
    assert_eq!(std::fs::read(record).unwrap(), b"foreign");
    assert_eq!(status(root.path()).unwrap(), Status::Interrupted);
}

#[test]
fn changed_identity_cannot_be_finished() {
    let root = tempfile::tempdir().unwrap();
    let attempt = begin(root.path()).unwrap();
    let path = root.path().join(RECORD);
    let mut record: Record = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    record.identity.manifest_hash[0] ^= 1;
    fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();
    assert_eq!(attempt.finish(Terminal::Prepared { verified_roles: roles() }), Err(Error::Corrupt));
    assert_eq!(status(root.path()).unwrap(), Status::Interrupted);
}

#[test]
fn failed_terminal_write_does_not_report_prepared() {
    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let attempt = begin(&root).unwrap();
    let moved = parent.path().join("moved");
    std::fs::rename(&root, &moved).unwrap();
    assert!(attempt.finish(Terminal::Prepared { verified_roles: roles() }).is_err());
    assert_eq!(status(&moved).unwrap(), Status::Interrupted);
}

#[test]
fn failed_marker_removal_cannot_report_success() {
    let root = tempfile::tempdir().unwrap();
    let attempt = begin(root.path()).unwrap();
    let marker = root.path().join(LOCK);
    fs::remove_file(&marker).unwrap();
    fs::create_dir(&marker).unwrap();
    assert_eq!(attempt.finish(Terminal::Prepared { verified_roles: roles() }), Err(Error::Storage));
    assert_eq!(status(root.path()).unwrap(), Status::Interrupted);
    assert!(matches!(begin(root.path()), Err(Error::Busy)));
}

#[test]
fn unconfirmed_directory_sync_fences_a_visible_terminal_record() {
    let root = tempfile::tempdir().unwrap();
    let attempt = begin(root.path()).unwrap();
    let record = Record {
        format: 2,
        attempt: attempt.id(),
        identity: ReleaseIdentity::from(&release()),
        terminal: Some(Terminal::Prepared { verified_roles: roles() }),
    };
    assert_eq!(write_record_with_sync(root.path(), &record, |_| Err(Error::Storage)), Err(Error::Storage));
    assert_eq!(status(root.path()).unwrap(), Status::Interrupted);
    drop(attempt);
    assert_eq!(status(root.path()).unwrap(), Status::Interrupted);
}

#[test]
fn legacy_not_published_class_still_deserializes() {
    assert_eq!(serde_json::from_str::<FailureClass>("\"NotPublishedV2\"").unwrap(), FailureClass::NotPublished);
}

fn roles_v4() -> Vec<String> {
    IMAGE_ROLES_V4.iter().map(|role| (*role).to_owned()).collect()
}

#[test]
fn schema4_attempt_requires_seven_roles_and_reads_back() {
    let root = tempfile::tempdir().unwrap();
    let release = verify_synthetic(&synthetic_v4("published")).unwrap();
    let attempt = begin_for(root.path(), &release).unwrap();
    assert_eq!(attempt.finish(Terminal::Prepared { verified_roles: roles() }), Err(Error::InvalidOutcome));
    assert_eq!(status(root.path()).unwrap(), Status::Interrupted);
    // The refused attempt stays blocked, so the success case uses a new directory.
    assert!(begin(root.path()).is_err());
    let root = tempfile::tempdir().unwrap();
    let attempt = begin_for(root.path(), &verify_synthetic(&synthetic_v4("published")).unwrap()).unwrap();
    attempt.finish(Terminal::Prepared { verified_roles: roles_v4() }).unwrap();
    assert!(matches!(status(root.path()).unwrap(), Status::Prepared { .. }));
    // Seven roles do not finish a schema-3 attempt.
    let root = tempfile::tempdir().unwrap();
    let attempt = begin(root.path()).unwrap();
    assert_eq!(attempt.finish(Terminal::Prepared { verified_roles: roles_v4() }), Err(Error::InvalidOutcome));
}
