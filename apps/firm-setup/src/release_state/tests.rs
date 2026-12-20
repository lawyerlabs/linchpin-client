use super::{LOCK, RECORD, RecordError, RecordOutcome, SelectError, load, record, select_with};
use crate::release::VerifyError;
use crate::release::tests::{synthetic_envelope, verify_synthetic};
use std::fs::File;

#[cfg(any(feature = "production", feature = "windows-pilot"))]
use super::select;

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

#[test]
fn selection_accepts_only_a_strictly_newer_published_release() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let seven = synthetic_envelope(7, "seven", "published");

    // With no recorded release, the first published candidate is selected.
    let selected = select_with(path, &seven, verify_synthetic).unwrap();
    assert_eq!(selected.manifest().revision, 7);
    assert!(load(path, verify_synthetic).unwrap().is_none());

    record(path, &seven, verify_synthetic).unwrap();
    assert!(select_with(path, &synthetic_envelope(8, "eight", "published"), verify_synthetic).is_ok());
}

#[test]
fn selection_rejects_unknown_signer_tamper_replay_and_digest_mismatch_without_mutating_state() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let seven = synthetic_envelope(7, "seven", "published");
    record(path, &seven, verify_synthetic).unwrap();
    std::fs::remove_file(path.join(LOCK)).unwrap();
    let before = std::fs::read(path.join(RECORD)).unwrap();

    // Same and older revisions are replays, never an update.
    assert!(matches!(select_with(path, &synthetic_envelope(7, "seven", "published"), verify_synthetic), Err(SelectError::Replay)));
    assert!(matches!(select_with(path, &synthetic_envelope(6, "six", "published"), verify_synthetic), Err(SelectError::Replay)));
    // The same revision bound to a different manifest digest is equivocation.
    assert!(matches!(select_with(path, &synthetic_envelope(7, "other-seven", "published"), verify_synthetic), Err(SelectError::DigestMismatch)));
    // A signed withdrawal cannot start an update even when newer.
    assert!(matches!(select_with(path, &synthetic_envelope(8, "eight", "withdrawn"), verify_synthetic), Err(SelectError::Withdrawn)));

    let tampered = String::from_utf8(seven.clone()).unwrap().replace("\"revision\": 7", "\"revision\": 9");
    assert!(matches!(select_with(path, tampered.as_bytes(), verify_synthetic), Err(SelectError::Invalid(VerifyError::Signature))));
    let unknown = String::from_utf8(seven.clone()).unwrap().replace("synthetic-release-test", "unknown-signer");
    assert!(matches!(select_with(path, unknown.as_bytes(), verify_synthetic), Err(SelectError::Invalid(VerifyError::UnknownKey))));

    assert_eq!(std::fs::read(path.join(RECORD)).unwrap(), before);
    assert!(!path.join(LOCK).exists());
}

#[test]
fn selection_fails_closed_on_malformed_current_state_without_replacing_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let raw = b"{incomplete";
    std::fs::write(path.join(RECORD), raw).unwrap();
    let candidate = synthetic_envelope(8, "eight", "published");
    assert!(matches!(select_with(path, &candidate, verify_synthetic), Err(SelectError::Corrupt)));
    assert_eq!(std::fs::read(path.join(RECORD)).unwrap(), raw);
    assert!(!path.join(LOCK).exists());
}

#[cfg(feature = "windows-pilot")]
#[test]
fn configured_selection_rejects_the_legacy_synthetic_pilot_role() {
    use crate::release::tests::synthetic_v2;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let pilot = include_bytes!("../../tests/fixtures/synthetic-windows-pilot-release.json");
    assert!(matches!(select(path, pilot), Err(SelectError::Invalid(VerifyError::Manifest))));
    // A normal firm-stack release is signed by the other, uncompiled trust mode.
    assert!(matches!(select(path, &synthetic_v2("published")), Err(SelectError::Invalid(VerifyError::UnknownKey))));
}

#[cfg(feature = "production")]
#[test]
fn configured_selection_rejects_the_pilot_release_as_an_unknown_signer() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let pilot = include_bytes!("../../tests/fixtures/synthetic-windows-pilot-release.json");
    assert!(matches!(select(path, pilot), Err(SelectError::Invalid(VerifyError::UnknownKey))));
}

#[test]
fn v3_state_advances_monotonically_and_refuses_replay() {
    use crate::release::tests::{synthetic_v3_release, verify_configured_test};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let five = synthetic_v3_release(5, "five", "published");
    assert_eq!(record(path, &five, verify_configured_test).unwrap(), RecordOutcome::Recorded);
    assert_eq!(load(path, verify_configured_test).unwrap().unwrap().manifest().revision, 5);
    assert!(matches!(record(path, &synthetic_v3_release(4, "four", "published"), verify_configured_test), Err(RecordError::Downgrade)));
    assert!(matches!(record(path, &synthetic_v3_release(5, "other", "published"), verify_configured_test), Err(RecordError::Conflict)));
    assert_eq!(record(path, &synthetic_v3_release(6, "six", "published"), verify_configured_test).unwrap(), RecordOutcome::Recorded);
    assert_eq!(load(path, verify_configured_test).unwrap().unwrap().manifest().revision, 6);
    assert!(matches!(select_with(path, &synthetic_v3_release(6, "six", "published"), verify_configured_test), Err(SelectError::Replay)));
    assert!(select_with(path, &synthetic_v3_release(7, "seven", "published"), verify_configured_test).is_ok());
}

#[test]
fn a_schema_two_recorded_state_fails_closed_under_the_configured_verifier() {
    use crate::release::tests::{synthetic_v2, verify_configured_test};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    // Recorded by the permissive legacy seam, which still accepts schema 2.
    record(path, &synthetic_v2("published"), verify_synthetic).unwrap();
    // The configured firm-stack verifier accepts only schema 3, so the stored
    // schema-2 state is corrupt rather than silently usable, and a new schema-2
    // candidate is rejected before it can replace the record.
    assert!(matches!(load(path, verify_configured_test), Err(RecordError::Corrupt)));
    assert!(matches!(record(path, &synthetic_v2("published"), verify_configured_test), Err(RecordError::InvalidCandidate(VerifyError::Manifest))));
}
