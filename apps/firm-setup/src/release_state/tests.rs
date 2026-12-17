use super::{LOCK, RECORD, RecordError, RecordOutcome, load, record};
use crate::release::tests::{synthetic_envelope, verify_synthetic};
use std::fs::File;

#[test]
fn preparation_guard_fences_writers_and_rejects_stale_or_conflicting_candidates() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let current = synthetic_envelope(7, "seven", "published");
    record(path, &current, verify_synthetic).unwrap();
    let guard = super::PreparationGuard::acquire(path).unwrap();
    let check = |bytes: &[u8]| guard.check_with(&verify_synthetic(bytes).unwrap(), verify_synthetic);
    assert!(check(&current).is_ok());
    assert!(matches!(check(&synthetic_envelope(6, "six", "published")), Err(RecordError::Downgrade)));
    assert!(matches!(check(&synthetic_envelope(7, "other", "published")), Err(RecordError::Conflict)));
    assert!(check(&synthetic_envelope(8, "eight", "published")).is_ok());
    assert!(matches!(record(path, &current, verify_synthetic), Err(RecordError::Busy)));
    drop(guard);
    assert_eq!(record(path, &current, verify_synthetic).unwrap(), RecordOutcome::Unchanged);
}

#[test]
fn accepted_state_advances_but_does_not_downgrade_or_equivocate() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let envelope = |revision, id| synthetic_envelope(revision, id, "published");
    let record = |bytes: &[u8]| record(path, bytes, verify_synthetic);
    let release = envelope(7, "seven");

    assert!(load(path, verify_synthetic).unwrap().is_none());
    assert_eq!(record(&release).unwrap(), RecordOutcome::Recorded);
    assert_eq!(record(&release).unwrap(), RecordOutcome::Unchanged);
    assert!(matches!(record(&envelope(6, "six")), Err(RecordError::Downgrade)));
    assert!(matches!(record(&envelope(7, "different-seven")), Err(RecordError::Conflict)));
    assert_eq!(load(path, verify_synthetic).unwrap().unwrap().manifest().release_id, "seven");
    assert_eq!(record(&envelope(8, "eight")).unwrap(), RecordOutcome::Recorded);
    assert_eq!(load(path, verify_synthetic).unwrap().unwrap().manifest().release_id, "eight");
}

#[test]
fn withdrawn_or_tampered_metadata_cannot_replace_a_record() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let original = synthetic_envelope(2, "published", "published");
    record(path, &original, verify_synthetic).unwrap();

    let withdrawn = synthetic_envelope(3, "stop", "withdrawn");
    assert!(matches!(record(path, &withdrawn, verify_synthetic), Err(RecordError::Withdrawn)));
    let tampered = String::from_utf8(original.clone()).unwrap().replace("\"revision\": 2", "\"revision\": 5");
    assert!(matches!(record(path, tampered.as_bytes(), verify_synthetic), Err(RecordError::InvalidCandidate(_))));
    assert_eq!(std::fs::read(path.join(RECORD)).unwrap(), original);
}

#[test]
fn an_existing_corrupt_record_is_not_cleared_as_a_first_run() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let raw = b"{incomplete";
    std::fs::write(path.join(RECORD), raw).unwrap();
    let release = synthetic_envelope(7, "seven", "published");
    assert!(matches!(load(path, verify_synthetic), Err(RecordError::Corrupt)));
    assert!(matches!(record(path, &release, verify_synthetic), Err(RecordError::Corrupt)));
    assert_eq!(std::fs::read(path.join(RECORD)).unwrap(), raw);
}

#[cfg(unix)]
#[test]
fn a_dangling_record_link_is_corrupt_and_not_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let missing = path.join("missing-record");
    let record_path = path.join(RECORD);
    std::os::unix::fs::symlink(&missing, &record_path).unwrap();
    let release = synthetic_envelope(7, "seven", "published");
    assert!(matches!(load(path, verify_synthetic), Err(RecordError::Corrupt)));
    assert!(matches!(record(path, &release, verify_synthetic), Err(RecordError::Corrupt)));
    assert_eq!(std::fs::read_link(record_path).unwrap(), missing);
}

#[cfg(unix)]
#[test]
fn a_failed_directory_sync_is_not_success() {
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(super::sync_directory(&dir.path().join("missing")), Err(RecordError::DurabilityUncertain(_))));
}

#[test]
fn a_competing_writer_does_not_change_the_record() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let lock = File::create(path.join(LOCK)).unwrap();
    lock.try_lock().unwrap();
    let release = synthetic_envelope(7, "seven", "published");
    assert!(matches!(record(path, &release, verify_synthetic), Err(RecordError::Busy)));
    assert!(load(path, verify_synthetic).unwrap().is_none());
}
