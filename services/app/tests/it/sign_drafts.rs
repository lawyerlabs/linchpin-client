//! Draft store behaviour: encryption at rest, expiry, limits, key file, atomic save,
//! concurrency guards, and state-dir ownership.

use linchpin_app::sign_drafts::{DraftError, DraftStore, InvitationOutcome, InvitationStatus, SubmissionOutcome, SubmissionStatus};
use std::cell::Cell;
use std::path::PathBuf;

const PDF: &[u8] = b"%PDF-1.7 synthetic client payload 0123456789";
// Auth user IDs are 32 lowercase hex characters (`ids::random_id`).
const OWNER: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f90";
const USER_B: &str = "0f9e8d7c6b5a49382716a5b4c3d2e1f0";
const PKG_MARKER: &str = "synthetic-package-marker-xyzzy";

thread_local! {
    static NOW: Cell<i64> = const { Cell::new(1_800_000_000) };
}

fn now() -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::from_timestamp(NOW.with(Cell::get), 0).unwrap()
}

fn set_now(t: i64) {
    NOW.with(|c| c.set(t));
}

pub(super) struct Dir(pub(super) PathBuf);
impl Dir {
    pub(super) fn new() -> Self {
        let mut raw = [0u8; 8];
        getrandom::fill(&mut raw).unwrap();
        let name: String = raw.iter().map(|b| format!("{b:02x}")).collect();
        let p = std::env::temp_dir().join(format!("linchpin-app-drafts-{name}"));
        // Do NOT pre-create; DraftStore::open creates it at 0700.
        Self(p)
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn pkg() -> serde_json::Value {
    serde_json::json!({"synthetic": true, "marker": PKG_MARKER, "fields": ["a", "b"]})
}

fn open(d: &Dir) -> DraftStore {
    set_now(1_800_000_000);
    DraftStore::open_with_clock(&d.0, now).unwrap()
}

fn all_files(root: &std::path::Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(root) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                out.extend(all_files(&p));
            } else {
                out.push(p);
            }
        }
    }
    out
}

#[test]
fn invitation_reservation_survives_restart_and_is_bound_to_owner_and_request() {
    let d = Dir::new();
    let s = open(&d);
    let draft = s.create(OWNER, OWNER, PDF.to_vec(), pkg()).unwrap();
    let start = s.start_submission(&draft.id, OWNER, &draft.revision, |_, _| Ok(vec![])).unwrap();
    let req = &start.submission.request_id;
    assert_eq!(s.reserve_invitation(&draft.id, OWNER, req, 0), Err(DraftError::SubmissionConflict));
    s.resolve_submission(&draft.id, OWNER, req, SubmissionOutcome::Accepted { request_id: req.clone(), body_hash: start.submission.body_hash })
        .unwrap();
    assert_eq!(s.reserve_invitation(&draft.id, USER_B, req, 0), Err(DraftError::NotFound));
    assert_eq!(s.reserve_invitation(&draft.id, OWNER, "stale", 0), Err(DraftError::SubmissionConflict));
    assert_eq!(s.reserve_invitation(&draft.id, OWNER, req, 10), Err(DraftError::InvitationSlotInvalid));
    s.reserve_invitation(&draft.id, OWNER, req, 0).unwrap();
    drop(s);
    let s = open(&d);
    assert_eq!(s.submission(&draft.id, OWNER).unwrap().unwrap().invitations[0], Some(InvitationStatus::Uncertain));
    assert_eq!(s.reserve_invitation(&draft.id, OWNER, req, 0), Err(DraftError::SubmissionConflict));
    assert_eq!(s.finish_invitation(&draft.id, OWNER, "stale", 0, InvitationOutcome::Accepted), Err(DraftError::SubmissionConflict));
    assert_eq!(s.finish_invitation(&draft.id, USER_B, req, 0, InvitationOutcome::Accepted), Err(DraftError::NotFound));
    s.finish_invitation(&draft.id, OWNER, req, 0, InvitationOutcome::Accepted).unwrap();
    assert_eq!(s.finish_invitation(&draft.id, OWNER, req, 0, InvitationOutcome::Failed), Err(DraftError::SubmissionConflict));
    assert_eq!(s.reserve_invitation(&draft.id, OWNER, req, 0), Err(DraftError::SubmissionConflict));
    s.reserve_invitation(&draft.id, OWNER, req, 9).unwrap();
    s.finish_invitation(&draft.id, OWNER, req, 9, InvitationOutcome::Failed).unwrap();
    assert_eq!(s.reserve_invitation(&draft.id, OWNER, req, 9), Err(DraftError::SubmissionConflict));
    let states = s.list(&[OWNER]).unwrap()[0].submission.as_ref().unwrap().invitations;
    assert_eq!(states[0], Some(InvitationStatus::Accepted));
    assert_eq!(states[9], Some(InvitationStatus::Failed));
    assert_eq!(states[1], None);
}

#[test]
fn concurrent_invitation_reservations_have_one_winner() {
    let d = Dir::new();
    let s = std::sync::Arc::new(open(&d));
    let draft = s.create(OWNER, OWNER, PDF.to_vec(), pkg()).unwrap();
    let start = s.start_submission(&draft.id, OWNER, &draft.revision, |_, _| Ok(vec![])).unwrap();
    let req = start.submission.request_id.clone();
    s.resolve_submission(&draft.id, OWNER, &req, SubmissionOutcome::Accepted { request_id: req.clone(), body_hash: start.submission.body_hash })
        .unwrap();
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let threads: Vec<_> = (0..2)
        .map(|_| {
            let s = s.clone();
            let barrier = barrier.clone();
            let id = draft.id.clone();
            let req = req.clone();
            std::thread::spawn(move || {
                barrier.wait();
                s.reserve_invitation(&id, OWNER, &req, 3)
            })
        })
        .collect();
    let results: Vec<_> = threads.into_iter().map(|t| t.join().unwrap()).collect();
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    assert_eq!(results.iter().filter(|r| **r == Err(DraftError::SubmissionConflict)).count(), 1);
    assert_eq!(s.submission(&draft.id, OWNER).unwrap().unwrap().invitations[3], Some(InvitationStatus::Uncertain));
}

#[test]
fn submission_recovers_after_restart_and_acceptance_requires_matching_evidence() {
    let d = Dir::new();
    let s = open(&d);
    let draft = s.create(OWNER, OWNER, PDF.to_vec(), pkg()).unwrap();
    let started = s.start_submission(&draft.id, OWNER, &draft.revision, |id, _| Ok(format!("body-{id}").into_bytes())).unwrap();
    assert_eq!(started.submission.status, SubmissionStatus::OutcomeUnknown);
    use sha2::Digest as _;
    assert_eq!(started.submission.body_hash.as_slice(), sha2::Sha256::digest(&*started.body).as_slice());
    let ciphertext = std::fs::read(d.0.join("drafts").join(format!("{}.bin", draft.id))).unwrap();
    assert!(!ciphertext.windows(started.submission.request_id.len()).any(|w| w == started.submission.request_id.as_bytes()));
    assert!(!ciphertext.windows(started.body.len()).any(|w| w == *started.body));
    assert_eq!(s.save(&draft.id, OWNER, vec![], pkg()).unwrap_err(), DraftError::SubmissionLocked);
    assert_eq!(s.delete(&draft.id), Err(DraftError::SubmissionLocked));
    assert_eq!(s.delete_if_revision(&draft.id, OWNER, &draft.revision), Err(DraftError::SubmissionLocked));
    drop(s);
    let s = open(&d);
    let recovered = s.submission(&draft.id, OWNER).unwrap().unwrap();
    assert_eq!(recovered, started.submission);
    assert_eq!(s.submission(&draft.id, USER_B), Err(DraftError::NotFound));
    assert_eq!(s.resolve_submission(&draft.id, USER_B, &recovered.request_id, SubmissionOutcome::NotSent), Err(DraftError::NotFound));
    assert_eq!(
        s.resolve_submission(
            &draft.id,
            OWNER,
            &recovered.request_id,
            SubmissionOutcome::Accepted { request_id: recovered.request_id.clone(), body_hash: [0; 32] }
        ),
        Err(DraftError::SubmissionConflict)
    );
    assert_eq!(s.read(&draft.id).unwrap().pdf.as_slice(), PDF);
    s.resolve_submission(
        &draft.id,
        OWNER,
        &recovered.request_id,
        SubmissionOutcome::Accepted { request_id: recovered.request_id.clone(), body_hash: recovered.body_hash },
    )
    .unwrap();
    assert!(s.read(&draft.id).unwrap().pdf.is_empty());
    assert_eq!(s.list(&[OWNER]).unwrap()[0].submission.as_ref().unwrap().status, SubmissionStatus::Accepted);
    assert_eq!(s.delete(&draft.id), Err(DraftError::SubmissionLocked));
    assert_eq!(s.delete_if_revision(&draft.id, OWNER, &draft.revision), Err(DraftError::SubmissionLocked));
}

#[test]
fn submission_retries_require_new_id_and_ignore_stale_updates() {
    let d = Dir::new();
    let s = open(&d);
    let draft = s.create(OWNER, OWNER, PDF.to_vec(), pkg()).unwrap();
    assert_eq!(s.start_submission(&draft.id, USER_B, &draft.revision, |_, _| Ok(vec![])).unwrap_err(), DraftError::NotFound);
    let first = s.start_submission(&draft.id, OWNER, &draft.revision, |_, _| Ok(b"first".to_vec())).unwrap();
    assert_eq!(s.start_submission(&draft.id, OWNER, &draft.revision, |_, _| Ok(vec![])).unwrap_err(), DraftError::SubmissionLocked);
    s.resolve_submission(&draft.id, OWNER, &first.submission.request_id, SubmissionOutcome::NotSent).unwrap();
    let retry = s.start_submission(&draft.id, OWNER, &draft.revision, |_, _| Ok(b"retry".to_vec())).unwrap();
    assert_ne!(retry.submission.request_id, first.submission.request_id);
    s.resolve_submission(&draft.id, OWNER, &retry.submission.request_id, SubmissionOutcome::NotSent).unwrap();
    let saved = s.save_if_revision(&draft.id, OWNER, &draft.revision, PDF.to_vec(), pkg()).unwrap();
    assert_eq!(s.delete_if_revision(&draft.id, USER_B, &saved.revision), Err(DraftError::NotFound));
    assert_eq!(s.delete_if_revision(&draft.id, OWNER, &draft.revision), Err(DraftError::SubmissionConflict));
    assert_eq!(s.save_if_revision(&draft.id, OWNER, &draft.revision, vec![], pkg()).unwrap_err(), DraftError::SubmissionConflict);
    let next = s.start_submission(&draft.id, OWNER, &saved.revision, |_, _| Ok(b"next".to_vec())).unwrap();
    assert_ne!(first.submission.request_id, next.submission.request_id);
    assert_eq!(
        s.resolve_submission(&draft.id, OWNER, &first.submission.request_id, SubmissionOutcome::Rejected(None)),
        Err(DraftError::SubmissionConflict)
    );
    s.resolve_submission(&draft.id, OWNER, &next.submission.request_id, SubmissionOutcome::Rejected(None)).unwrap();
    assert_eq!(s.read(&draft.id).unwrap().pdf.as_slice(), PDF);
    assert_eq!(s.start_submission(&draft.id, OWNER, &saved.revision, |_, _| Ok(vec![])).unwrap_err(), DraftError::SubmissionConflict);
    let corrected = s.save_if_revision(&draft.id, OWNER, &saved.revision, PDF.to_vec(), pkg()).unwrap();
    let third = s.start_submission(&draft.id, OWNER, &corrected.revision, |_, _| Ok(vec![])).unwrap();
    assert_ne!(next.submission.request_id, third.submission.request_id);
}

#[test]
fn concurrent_submission_start_has_one_winner() {
    let d = Dir::new();
    let s = std::sync::Arc::new(open(&d));
    let draft = s.create(OWNER, OWNER, PDF.to_vec(), pkg()).unwrap();
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let threads: Vec<_> = (0..2)
        .map(|_| {
            let s = s.clone();
            let barrier = barrier.clone();
            let id = draft.id.clone();
            let revision = draft.revision.clone();
            std::thread::spawn(move || {
                barrier.wait();
                s.start_submission(&id, OWNER, &revision, |_, _| Ok(b"body".to_vec()))
            })
        })
        .collect();
    let results: Vec<_> = threads.into_iter().map(|t| t.join().unwrap()).collect();
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    assert_eq!(results.iter().filter(|r| matches!(r, Err(DraftError::SubmissionLocked))).count(), 1);
}

#[test]
fn submission_expiry_uses_last_transition() {
    let d = Dir::new();
    let s = open(&d);
    let draft = s.create(OWNER, OWNER, PDF.to_vec(), pkg()).unwrap();
    set_now(1_800_000_000 + 20 * 24 * 3600);
    s.start_submission(&draft.id, OWNER, &draft.revision, |_, _| Ok(vec![])).unwrap();
    set_now(1_800_000_000 + 40 * 24 * 3600);
    assert!(s.submission(&draft.id, OWNER).unwrap().is_some());
    set_now(1_800_000_000 + 50 * 24 * 3600);
    // OutcomeUnknown is never swept, even past 30 days.
    assert_eq!(s.sweep_expired().unwrap(), 0);
    assert!(d.0.join("drafts").join(format!("{}.bin", draft.id)).exists());
}

// --- pre-existing tests (must not be weakened) ---

#[test]
fn round_trip_and_persists_across_reopen() {
    let d = Dir::new();
    let s = open(&d);
    let made = s.create(OWNER, OWNER, PDF.to_vec(), pkg()).unwrap();
    assert_eq!(s.read(&made.id).unwrap().pdf, made.pdf);
    drop(s);
    let s2 = open(&d);
    assert_eq!(s2.read(&made.id).unwrap().pdf.as_slice(), PDF);
}

#[test]
fn rejects_package_too_deep_for_reading() {
    let d = Dir::new();
    let s = open(&d);
    let mut nested = serde_json::Value::Null;
    for _ in 0..200 {
        nested = serde_json::Value::Array(vec![nested]);
    }

    assert!(matches!(s.create(OWNER, OWNER, PDF.to_vec(), nested), Err(DraftError::Corrupt)));
}

#[test]
fn save_updates_actor_and_content() {
    let d = Dir::new();
    let s = open(&d);
    let made = s.create(OWNER, OWNER, PDF.to_vec(), pkg()).unwrap();
    set_now(1_800_000_100);
    let saved = s.save(&made.id, USER_B, b"new".to_vec(), pkg()).unwrap();
    let read = s.read(&made.id).unwrap();
    assert_eq!(read.pdf.as_slice(), b"new".as_slice());
    assert_eq!(read.last_actor, USER_B);
    assert!(read.saved_at > made.saved_at);
    assert_eq!(read.created_at, saved.created_at);
}

#[test]
fn on_disk_bytes_do_not_contain_plaintext() {
    let d = Dir::new();
    let s = open(&d);
    s.create(OWNER, OWNER, PDF.to_vec(), pkg()).unwrap();

    // Build what we expect NOT to find on disk.
    let pdf_b64 = {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.encode(PDF)
    };

    for f in all_files(&d.0) {
        // Skip the lock file (expected to be small and unencrypted).
        if f.file_name().and_then(|n| n.to_str()) == Some("lock") {
            continue;
        }
        let bytes = std::fs::read(&f).unwrap();
        // Raw PDF bytes must not appear.
        assert!(!bytes.windows(PDF.len()).any(|w| w == PDF), "raw PDF in {}", f.display());
        // Base64-encoded PDF must not appear.
        assert!(!bytes.windows(pdf_b64.len()).any(|w| w == pdf_b64.as_bytes()), "base64 PDF in {}", f.display());
        // Owner string must not appear in plaintext.
        assert!(!bytes.windows(OWNER.len()).any(|w| w == OWNER.as_bytes()), "owner plaintext in {}", f.display());
        // Package marker must not appear in plaintext.
        assert!(!bytes.windows(PKG_MARKER.len()).any(|w| w == PKG_MARKER.as_bytes()), "package marker in {}", f.display());
    }
}

#[test]
fn garbled_or_swapped_record_fails_cleanly() {
    let d = Dir::new();
    let s = open(&d);
    let a = s.create(OWNER, OWNER, PDF.to_vec(), pkg()).unwrap();
    let b = s.create(OWNER, OWNER, b"other".to_vec(), pkg()).unwrap();
    let path_a = d.0.join("drafts").join(format!("{}.bin", a.id));
    let path_b = d.0.join("drafts").join(format!("{}.bin", b.id));
    let mut bytes = std::fs::read(&path_a).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    std::fs::write(&path_a, &bytes).unwrap();
    assert_eq!(s.read(&a.id), Err(DraftError::Corrupt));
    // A record moved under another ID fails: the ID is AAD.
    std::fs::copy(&path_b, &path_a).unwrap();
    assert_eq!(s.read(&a.id), Err(DraftError::Corrupt));
    std::fs::write(&path_a, b"").unwrap();
    assert_eq!(s.read(&a.id), Err(DraftError::Corrupt));
}

#[test]
fn key_file_is_private_and_wider_permissions_are_refused() {
    let d = Dir::new();
    let _ = open(&d);
    let key = d.0.join("draft.key");
    assert_eq!(std::fs::read(&key).unwrap().len(), 32);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(std::fs::metadata(&key).unwrap().permissions().mode() & 0o777, 0o600);
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(matches!(DraftStore::open(&d.0), Err(DraftError::BadKey(_))));
    }
}

#[test]
fn wrong_length_key_is_refused() {
    let d = Dir::new();
    std::fs::create_dir_all(&d.0).unwrap();
    let key = d.0.join("draft.key");
    std::fs::write(&key, [7u8; 31]).unwrap();
    // Dir 0700 and key 0600, so only the length check can refuse it.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&d.0, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    assert_eq!(DraftStore::open(&d.0).unwrap_err(), DraftError::BadKey("must be 32 bytes"));
}

#[test]
fn expired_drafts_read_as_not_found_and_sweep_removes_them() {
    let d = Dir::new();
    let s = open(&d);
    let old = s.create(OWNER, OWNER, PDF.to_vec(), pkg()).unwrap();
    set_now(1_800_000_000 + 30 * 24 * 3600 - 1);
    assert!(s.read(&old.id).is_ok(), "one second before expiry the draft is live");
    set_now(1_800_000_000 + 30 * 24 * 3600);
    assert_eq!(s.read(&old.id), Err(DraftError::NotFound));
    assert_eq!(s.sweep_expired().unwrap(), 1);
    assert!(!d.0.join("drafts").join(format!("{}.bin", old.id)).exists());
}

#[test]
fn saving_refreshes_expiry() {
    let d = Dir::new();
    let s = open(&d);
    let made = s.create(OWNER, OWNER, PDF.to_vec(), pkg()).unwrap();
    set_now(1_800_000_000 + 20 * 24 * 3600);
    s.save(&made.id, OWNER, PDF.to_vec(), pkg()).unwrap();
    set_now(1_800_000_000 + 40 * 24 * 3600);
    assert!(s.read(&made.id).is_ok());
}

#[test]
fn delete_removes_file_and_second_delete_is_not_found() {
    let d = Dir::new();
    let s = open(&d);
    let made = s.create(OWNER, OWNER, PDF.to_vec(), pkg()).unwrap();
    s.delete(&made.id).unwrap();
    assert!(!d.0.join("drafts").join(format!("{}.bin", made.id)).exists());
    assert_eq!(s.read(&made.id), Err(DraftError::NotFound));
    assert_eq!(s.delete(&made.id), Err(DraftError::NotFound));
}

#[test]
fn list_filters_by_owner_and_omits_pdf() {
    let d = Dir::new();
    let s = open(&d);
    let a = s.create(OWNER, OWNER, PDF.to_vec(), pkg()).unwrap();
    s.create(USER_B, USER_B, PDF.to_vec(), pkg()).unwrap();
    let got = s.list(&[OWNER]).unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].id, a.id);
    assert_eq!(got[0].owner, OWNER);
    assert!(s.list(&["nobody"]).unwrap().is_empty());
    assert_eq!(s.list(&[OWNER, USER_B]).unwrap().len(), 2);
}

#[test]
fn oversize_pdf_and_package_are_refused() {
    let d = Dir::new();
    let s = open(&d);
    let big_pdf = vec![0u8; 10 * 1024 * 1024 + 1];
    assert_eq!(s.create(OWNER, OWNER, big_pdf, pkg()).unwrap_err(), DraftError::PdfTooLarge);
    let big_pkg = serde_json::json!({"s": "x".repeat(16 * 1024 * 1024)});
    assert_eq!(s.create(OWNER, OWNER, PDF.to_vec(), big_pkg).unwrap_err(), DraftError::PackageTooLarge);
    assert!(s.list(&[OWNER]).unwrap().is_empty(), "refused drafts are not written");
}

#[test]
fn invalid_ids_are_refused_before_any_file_access() {
    let d = Dir::new();
    let s = open(&d);
    for bad in ["", "../draft.key", "ABCDEF0123456789abcdef0123456789", "0123", &"a".repeat(33)] {
        assert_eq!(s.read(bad), Err(DraftError::InvalidId), "{bad}");
        assert_eq!(s.delete(bad), Err(DraftError::InvalidId), "{bad}");
        assert_eq!(s.save(bad, "u", PDF.to_vec(), pkg()), Err(DraftError::InvalidId), "{bad}");
    }
    assert!(d.0.join("draft.key").exists());
}

#[test]
fn leftover_temp_file_does_not_corrupt_existing_draft() {
    let d = Dir::new();
    let s = open(&d);
    let made = s.create(OWNER, OWNER, PDF.to_vec(), pkg()).unwrap();
    // Simulate a crash mid-save: a partial temp file beside the record.
    std::fs::write(d.0.join("drafts").join(".tmp-crashed"), b"\x01partial").unwrap();
    assert_eq!(s.read(&made.id).unwrap().pdf.as_slice(), PDF);
    assert!(s.list(&[OWNER]).unwrap().iter().all(|x| x.id == made.id));
    assert_eq!(s.sweep_expired().unwrap(), 0);
}

// --- new hardening tests ---

/// A second `open` while the first store is alive must return `StateDirInUse`;
/// after the first store is dropped, a third open must succeed.
#[test]
fn second_open_fails_while_first_is_alive_and_succeeds_after_drop() {
    let d = Dir::new();
    let s1 = open(&d);
    let err = DraftStore::open_with_clock(&d.0, now).unwrap_err();
    assert_eq!(err, DraftError::StateDirInUse, "second opener should be refused");
    drop(s1);
    // After drop the lock is released; a new open must succeed.
    let _s3 = DraftStore::open_with_clock(&d.0, now).unwrap();
}

/// `save` after `delete` returns `NotFound` and must NOT recreate the file.
#[test]
fn save_after_delete_is_not_found_and_no_file_reappears() {
    let d = Dir::new();
    let s = open(&d);
    let made = s.create(OWNER, OWNER, PDF.to_vec(), pkg()).unwrap();
    s.delete(&made.id).unwrap();
    let err = s.save(&made.id, OWNER, b"new".to_vec(), pkg()).unwrap_err();
    assert_eq!(err, DraftError::NotFound);
    assert!(!d.0.join("drafts").join(format!("{}.bin", made.id)).exists());
}

/// Concurrent saves from multiple threads leave a readable draft equal to one of the writes.
#[test]
fn concurrent_saves_leave_valid_draft() {
    let d = Dir::new();
    let s = std::sync::Arc::new(open(&d));
    let made = s.create(OWNER, OWNER, PDF.to_vec(), pkg()).unwrap();
    let id = made.id.clone();

    let handles: Vec<_> = (0u8..8)
        .map(|i| {
            let s2 = std::sync::Arc::clone(&s);
            let id2 = id.clone();
            let content = vec![i; 16];
            std::thread::spawn(move || s2.save(&id2, OWNER, content, pkg()))
        })
        .collect();

    let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    // At least one save must succeed.
    assert!(results.iter().any(|r| r.is_ok()), "at least one save must succeed");

    // The on-disk draft must be readable and equal to exactly one of the successful writes.
    let on_disk = s.read(&id).unwrap();
    let winning_pdf = on_disk.pdf.clone();
    // Verify it matches a save that reported success.
    let matched = results.iter().any(|r| r.as_ref().is_ok_and(|draft| draft.pdf == winning_pdf));
    assert!(matched, "on-disk draft must equal one of the successful writes");
}

/// Injected clock: expire → save → sweep → draft still readable (refresh semantics).
#[test]
fn injected_clock_expire_save_sweep_readable() {
    let d = Dir::new();
    let s = open(&d);
    let made = s.create(OWNER, OWNER, PDF.to_vec(), pkg()).unwrap();

    // Advance to just before expiry, save to refresh.
    set_now(1_800_000_000 + 20 * 24 * 3600);
    s.save(&made.id, OWNER, PDF.to_vec(), pkg()).unwrap();

    // Advance past the original creation expiry but within the refreshed window.
    set_now(1_800_000_000 + 40 * 24 * 3600);
    // Sweep must not remove it (refresh window is from last save).
    assert_eq!(s.sweep_expired().unwrap(), 0);
    assert!(s.read(&made.id).is_ok(), "refreshed draft must still be readable");
}

/// A state dir with group/other bits set must be refused.
#[cfg(unix)]
#[test]
fn group_readable_state_dir_is_refused() {
    let d = Dir::new();
    // Pre-create with bad permissions.
    std::fs::create_dir_all(&d.0).unwrap();
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(&d.0, std::fs::Permissions::from_mode(0o755)).unwrap();
    let err = DraftStore::open_with_clock(&d.0, now).unwrap_err();
    assert!(matches!(err, DraftError::Io(_)), "open with g/o-readable dir must fail: {err:?}");
}

/// A symlinked key file must be refused.
#[cfg(unix)]
#[test]
fn symlinked_key_is_refused() {
    let d = Dir::new();
    // Open to create directory and key.
    let _s = open(&d);
    drop(_s);
    // Replace draft.key with a symlink pointing to itself.
    let key_path = d.0.join("draft.key");
    let target = d.0.join("draft.key.real");
    std::fs::rename(&key_path, &target).unwrap();
    std::os::unix::fs::symlink(&target, &key_path).unwrap();
    let err = DraftStore::open_with_clock(&d.0, now).unwrap_err();
    assert!(matches!(err, DraftError::BadKey(_)), "symlinked key must be refused: {err:?}");
}

/// An oversized on-disk record must be refused on read.
#[test]
fn oversized_record_refused_on_read() {
    let d = Dir::new();
    let s = open(&d);
    let made = s.create(OWNER, OWNER, PDF.to_vec(), pkg()).unwrap();
    let path = d.0.join("drafts").join(format!("{}.bin", made.id));
    // Overwrite with a file larger than MAX_RECORD (32 MiB).
    let huge = vec![0u8; 32 * 1024 * 1024 + 1];
    std::fs::write(&path, &huge).unwrap();
    assert_eq!(s.read(&made.id), Err(DraftError::RecordTooLarge));
}

/// Oversized owner/actor (> 64 bytes) or one with invalid characters is refused on
/// create and on save, and a refused save leaves the existing draft unchanged.
#[test]
fn oversized_or_invalid_owner_actor_is_refused() {
    let d = Dir::new();
    let s = open(&d);

    // 65-byte (too long) owner: must be refused on create.
    let long = "a".repeat(65);
    assert_eq!(s.create(&long, OWNER, PDF.to_vec(), pkg()).unwrap_err(), DraftError::OwnerActorInvalid, "long owner refused on create");
    // Invalid character (hyphen) in actor: must be refused on create.
    assert_eq!(s.create(OWNER, "bad-actor", PDF.to_vec(), pkg()).unwrap_err(), DraftError::OwnerActorInvalid, "hyphen in actor refused on create");
    // After both refused creates, no draft exists.
    assert!(s.list(&[OWNER]).unwrap().is_empty(), "no draft written after refused create");

    // Create a good draft, then verify a refused save does not corrupt it.
    let made = s.create(OWNER, OWNER, PDF.to_vec(), pkg()).unwrap();
    assert_eq!(s.save(&made.id, "bad-actor-2", b"new".to_vec(), pkg()).unwrap_err(), DraftError::OwnerActorInvalid, "invalid actor refused on save");
    // The original draft must still be readable and unchanged.
    let after = s.read(&made.id).unwrap();
    assert_eq!(after.pdf.as_slice(), PDF, "refused save must not alter existing draft");
    assert_eq!(after.last_actor, OWNER, "last_actor unchanged after refused save");
}

/// Concurrent save vs delete: exactly one deleter races one saver per iteration.
/// The mutex serialises them, so exactly one wins the first critical section.
/// Invariants that must hold unconditionally:
///   - delete returns Ok (the draft existed when this test created it, and only
///     the deleter can remove it, so it must succeed on the first holder).
///   - save returns Ok (held lock first) or NotFound (delete held lock first);
///     any other error fails the test.
///   - After both threads return, the file is absent and read returns NotFound.
#[test]
fn concurrent_save_vs_delete_consistent() {
    use std::sync::{Arc, Barrier};

    const ITERS: usize = 20;
    let d = Dir::new();
    let s = Arc::new(open(&d));

    for _ in 0..ITERS {
        let made = s.create(OWNER, OWNER, PDF.to_vec(), pkg()).unwrap();
        let id = made.id.clone();
        let barrier = Arc::new(Barrier::new(2));

        let s_save = Arc::clone(&s);
        let id_save = id.clone();
        let b_save = Arc::clone(&barrier);
        let saver = std::thread::spawn(move || {
            b_save.wait();
            s_save.save(&id_save, OWNER, b"updated".to_vec(), pkg())
        });

        let s_del = Arc::clone(&s);
        let id_del = id.clone();
        let b_del = Arc::clone(&barrier);
        let deleter = std::thread::spawn(move || {
            b_del.wait();
            s_del.delete(&id_del)
        });

        let save_res = saver.join().unwrap();
        let del_res = deleter.join().unwrap();

        // Delete must always succeed: the draft existed, only the deleter removes it.
        assert_eq!(del_res, Ok(()), "delete must return Ok, got {del_res:?}");

        // Save must be Ok (locked first) or NotFound (delete locked first).
        assert!(save_res.is_ok() || save_res == Err(DraftError::NotFound), "save must be Ok or NotFound, got {save_res:?}");

        // After both threads return, the file must be absent and read must be NotFound.
        let path = d.0.join("drafts").join(format!("{id}.bin"));
        assert!(!path.exists(), "file must not exist after delete, iter result: save={save_res:?}");
        assert_eq!(s.read(&id), Err(DraftError::NotFound), "read must be NotFound after delete");
    }
}

/// Sweep vs save at the expiry boundary: a real race between one sweeper (clock
/// past expiry) and one saver (clock inside the retention window).
///
/// Setup (all per-thread thread-locals, set before the barrier):
///   sweeper thread: clock = created_at + 31 days  → draft is expired from its view
///   saver thread:   clock = created_at + 20 days  → draft is live from its view
///
/// Allowed outcomes (mutex serialises the two critical sections):
///   save Ok  → saver held the mutex first; draft now has refreshed saved_at;
///              sweep must not remove it (sweep re-reads under the lock and sees
///              the new saved_at which is only 20 days old); draft must be readable
///              with the saved content after both threads return.
///   save NotFound → sweep held the mutex first and removed the draft;
///                   after both threads return the draft must be absent.
///
/// Any other save result fails the test.
#[test]
fn sweep_vs_save_near_expiry_boundary() {
    use std::sync::{Arc, Barrier};

    const ITERS: usize = 20;
    const BASE: i64 = 1_800_000_000;
    const RETENTION: i64 = 30 * 24 * 3600;

    let d = Dir::new();
    let s = Arc::new(open(&d));

    for _ in 0..ITERS {
        // Create the draft with the main thread's clock at BASE.
        set_now(BASE);
        let made = s.create(OWNER, OWNER, PDF.to_vec(), pkg()).unwrap();
        let id = made.id.clone();

        let barrier = Arc::new(Barrier::new(2));

        // Saver: clock is 20 days after creation → draft is live.
        let s_save = Arc::clone(&s);
        let id_save = id.clone();
        let b_save = Arc::clone(&barrier);
        let saver = std::thread::spawn(move || {
            set_now(BASE + 20 * 24 * 3600); // live from saver's perspective
            b_save.wait();
            s_save.save(&id_save, OWNER, b"refreshed".to_vec(), pkg())
        });

        // Sweeper: clock is 31 days after creation → draft is expired from its view.
        let s_sweep = Arc::clone(&s);
        let b_sweep = Arc::clone(&barrier);
        let sweeper = std::thread::spawn(move || {
            set_now(BASE + RETENTION + 24 * 3600); // past expiry from sweeper's perspective
            b_sweep.wait();
            s_sweep.sweep_expired()
        });

        let save_res = saver.join().unwrap();
        let sweep_res = sweeper.join().unwrap();

        assert!(sweep_res.is_ok(), "sweep must not error: {sweep_res:?}");

        match save_res {
            Ok(_) => {
                // Saver held the mutex first: draft now has saved_at = BASE + 20 days.
                // Sweep must have seen the refreshed saved_at under the lock and skipped it.
                let draft = s.read(&id).expect("draft must be readable after saver wins");
                assert_eq!(draft.pdf.as_slice(), b"refreshed", "draft content must match the save");
                // Clean up so the next iteration starts fresh.
                s.delete(&id).unwrap();
            }
            Err(DraftError::NotFound) => {
                // Sweep held the mutex first and removed the draft.
                let path = d.0.join("drafts").join(format!("{id}.bin"));
                assert!(!path.exists(), "draft file must be absent after sweep wins");
                assert_eq!(s.read(&id), Err(DraftError::NotFound), "read must be NotFound after sweep wins");
            }
            Err(other) => panic!("save must be Ok or NotFound; got {other:?}"),
        }
    }
}

/// Leftover temp key and temp draft files are removed at open; existing data intact.
#[test]
fn leftover_temps_removed_at_open_existing_data_intact() {
    let d = Dir::new();
    // First open: creates key and drafts dir.
    {
        let s = open(&d);
        s.create(OWNER, OWNER, PDF.to_vec(), pkg()).unwrap();
        // Plant leftover temp files simulating a crashed previous open.
        std::fs::write(d.0.join(".tmp-key-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"), b"garbage").unwrap();
        std::fs::write(d.0.join("drafts").join(".tmp-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"), b"garbage").unwrap();
    } // drop releases lock

    // Second open: must remove the leftovers and preserve the draft.
    let s2 = DraftStore::open_with_clock(&d.0, now).unwrap();
    // Leftovers gone.
    assert!(!d.0.join(".tmp-key-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").exists(), "temp key leftover must be cleaned");
    assert!(!d.0.join("drafts").join(".tmp-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").exists(), "temp draft leftover must be cleaned");
    // Existing drafts still readable.
    let listed = s2.list(&[OWNER]).unwrap();
    assert_eq!(listed.len(), 1, "existing draft must survive cleanup");
    assert_eq!(s2.read(&listed[0].id).unwrap().pdf.as_slice(), PDF);
}

/// Records already on a firm's server must stay readable. Key bytes 0..=31, nonce bytes 0..=11; made with Python `cryptography`.
#[cfg(unix)]
#[test]
fn opens_a_stored_record_with_a_stored_key() {
    use std::os::unix::fs::PermissionsExt as _;
    let d = Dir::new();
    std::fs::create_dir(&d.0).unwrap();
    std::fs::set_permissions(&d.0, std::fs::Permissions::from_mode(0o700)).unwrap();
    let key = d.0.join("draft.key");
    std::fs::write(&key, (0u8..32).collect::<Vec<_>>()).unwrap();
    std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
    let mut record = vec![1u8];
    record.extend(0u8..12);
    record.extend([
        0x34, 0x7b, 0xb8, 0x6f, 0xad, 0x80, 0xb6, 0x72, 0xee, 0x61, 0xe5, 0xee, 0xd2, 0x86, 0x0a, 0x09, 0x5b, 0x77, 0x69, 0x20, 0xd9, 0x13, 0xaa,
        0x0c, 0x98, 0xbb, 0x48, 0xa4, 0x74, 0xb2, 0x99, 0xc2,
    ]);
    let store = DraftStore::open(&d.0).unwrap();
    assert_eq!(store.decrypt_record(&record, b"0123456789abcdef0123456789abcdef").unwrap(), b"synthetic record");
}
