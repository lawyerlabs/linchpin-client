//! #118 local preparation. Synthetic PDF bytes and temp paths only; no network, no service.

use crate::preparation::place_valid;
use linchpin_sign::preparation::{DraftLock, Error, FieldKind, Pdf, Preparation, local_draft_path_in};
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) fn synthetic_pdf(tag: &str) -> Pdf {
    let bytes = format!("%PDF-1.4\n% synthetic {tag}\n%%EOF\n").into_bytes();
    match Pdf::from_bytes(format!("{tag}.pdf"), bytes) {
        Ok(pdf) => pdf,
        Err(e) => panic!("synthetic PDF rejected: {e}"),
    }
}

pub(crate) fn temp_file(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("linchpin-sign-118-{}-{name}", std::process::id()))
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = temp_file(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create test directory");
    dir
}

fn sidecar(draft: &Path) -> PathBuf {
    let mut path = draft.as_os_str().to_os_string();
    path.push(".lock");
    PathBuf::from(path)
}

#[test]
fn draft_path_is_stable_distinct_and_separate_from_source() {
    let dir = temp_file("draft-paths");
    let root = dir.join("drafts");
    fs::create_dir_all(&dir).expect("create test directory");
    let first = dir.join("first.pdf");
    let second = dir.join("second.pdf");
    fs::write(&first, b"%PDF-1.4\nfirst").expect("write first PDF");
    fs::write(&second, b"%PDF-1.4\nsecond").expect("write second PDF");
    let digest = [7; 32];

    let a = local_draft_path_in(&root, &first, digest).expect("draft path");
    let same = local_draft_path_in(&root, &first, digest).expect("same draft path");
    let b = local_draft_path_in(&root, &second, digest).expect("second draft path");
    assert_eq!(a, same);
    assert_ne!(a, b);
    assert!(a.starts_with(&root));
    assert_ne!(a.parent(), first.parent());
    assert!(root.is_dir());

    #[cfg(unix)]
    {
        let prep = Preparation::new(synthetic_pdf("permissions"));
        prep.save(&a).expect("save draft");
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&a).expect("draft metadata").permissions().mode() & 0o077, 0);
    }

    fs::remove_dir_all(dir).expect("clean test directory");
}

#[test]
fn refuses_empty_and_non_pdf_bytes() {
    assert_eq!(Pdf::from_bytes("a.pdf".into(), Vec::new()), Err(Error::EmptyPdf));
    assert_eq!(Pdf::from_bytes("a.pdf".into(), b"hello".to_vec()), Err(Error::NotPdf));
}

#[test]
fn review_requires_every_field_assigned_and_clears_on_edit() {
    let mut prep = Preparation::new(synthetic_pdf("flow"));
    assert_eq!(prep.review().map(|_| ()), Err(Error::NoFields));

    let alice = prep.add_recipient("Alice").expect("recipient added");
    let field = prep.add_field(1, FieldKind::Signature).expect("field added");
    assert_eq!(prep.review().map(|_| ()), Err(Error::UnassignedField(field)));

    assert!(prep.assign(field, alice).is_ok());
    place_valid(&mut prep, field);
    assert!(prep.review().is_ok());
    assert!(prep.review_snapshot().is_some());

    // Any edit after review invalidates it: the fresh review must be required.
    prep.set_message("please sign".to_owned());
    assert!(prep.review_snapshot().is_none());
    assert!(prep.review().is_ok());
}

#[test]
fn unknown_recipient_and_field_are_rejected() {
    let mut prep = Preparation::new(synthetic_pdf("ids"));
    let field = prep.add_field(1, FieldKind::Date).expect("field added");
    assert_eq!(prep.assign(field, 99), Err(Error::UnknownRecipient(99)));
    let who = prep.add_recipient("Bob").expect("recipient added");
    assert_eq!(prep.assign(99, who), Err(Error::UnknownField(99)));
}

#[test]
fn save_reopen_and_discard_round_trip_locally() {
    let path = temp_file("draft.json");
    let mut prep = Preparation::new(synthetic_pdf("persist"));
    let who = prep.add_recipient("Carol").expect("recipient added");
    let field = prep.add_field(2, FieldKind::Initials).expect("field added");
    assert!(prep.assign(field, who).is_ok());
    prep.set_destination("matter-1".to_owned());
    assert!(prep.save(&path).is_ok());

    let reopened = Preparation::reopen(synthetic_pdf("persist"), &path);
    let reopened = match reopened {
        Ok(p) => p,
        Err(e) => panic!("reopen failed: {e}"),
    };
    assert_eq!(reopened.recipients().len(), 1);
    assert_eq!(reopened.fields().len(), 1);
    assert_eq!(reopened.destination(), "matter-1");
    // A reopened draft has no review until the user reviews again.
    assert!(reopened.review_snapshot().is_none());

    // A different PDF must not reopen this draft.
    assert_eq!(Preparation::reopen(synthetic_pdf("other"), &path).map(|_| ()), Err(Error::DigestMismatch));

    assert!(Preparation::discard(&path).is_ok());
    assert!(!path.exists());
}

#[test]
fn autosaved_unreviewed_draft_resumes_after_reopen() {
    let path = temp_file("autosave.json");
    let _ = fs::remove_file(&path);
    let mut prep = Preparation::new(synthetic_pdf("auto")).with_autosave(path.clone());
    let who = prep.add_recipient("Erin").expect("recipient added");
    let field = prep.add_field(3, FieldKind::Date).expect("field added");
    assert!(prep.assign(field, who).is_ok());
    prep.set_message("draft only".to_owned());
    // No save() and no review(): the edits alone must be on disk.
    assert!(prep.autosave_error().is_none());

    let reopened = match Preparation::reopen(synthetic_pdf("auto"), &path) {
        Ok(p) => p,
        Err(e) => panic!("reopen failed: {e}"),
    };
    assert_eq!(reopened.recipients().len(), 1);
    assert_eq!(reopened.fields().len(), 1);
    assert_eq!(reopened.fields()[0].recipient, Some(who));
    assert_eq!(reopened.message(), "draft only");
    assert!(reopened.review_snapshot().is_none());
    assert!(Preparation::discard(&path).is_ok());
}

#[test]
fn malformed_saved_draft_is_rejected_on_reopen() {
    let path = temp_file("malformed.json");
    let mut prep = Preparation::new(synthetic_pdf("bad"));
    let who = prep.add_recipient("Fay").expect("recipient added");
    let field = prep.add_field(1, FieldKind::Signature).expect("field added");
    assert!(prep.assign(field, who).is_ok());
    assert!(prep.save(&path).is_ok());
    let original: serde_json::Value = match fs::read(&path).map(|b| serde_json::from_slice(&b)) {
        Ok(Ok(v)) => v,
        _ => panic!("saved draft is not JSON"),
    };

    let cases: [(&str, fn(&mut serde_json::Value)); 4] = [
        ("unknown recipient", |v| v["fields"][0]["recipient"] = serde_json::json!(999)),
        ("page zero", |v| v["fields"][0]["page"] = serde_json::json!(0)),
        ("id at u32::MAX", |v| v["recipients"][0]["id"] = serde_json::json!(u32::MAX)),
        ("duplicate id", |v| v["fields"][0]["id"] = serde_json::json!(1)),
    ];
    for (label, edit) in cases {
        let mut value = original.clone();
        edit(&mut value);
        fs::write(&path, serde_json::to_vec(&value).expect("json")).expect("write malformed draft");
        assert!(matches!(Preparation::reopen(synthetic_pdf("bad"), &path), Err(Error::Format(_))), "{label} must be rejected");
    }
    assert!(Preparation::discard(&path).is_ok());
}

#[test]
fn distinct_id_is_issued_after_reopen() {
    let path = temp_file("ids.json");
    let mut prep = Preparation::new(synthetic_pdf("ids-reopen"));
    let who = prep.add_recipient("Gus").expect("recipient added");
    let field = prep.add_field(1, FieldKind::Initials).expect("field added");
    assert!(prep.assign(field, who).is_ok());
    assert!(prep.save(&path).is_ok());

    let mut reopened = match Preparation::reopen(synthetic_pdf("ids-reopen"), &path) {
        Ok(p) => p,
        Err(e) => panic!("reopen failed: {e}"),
    };
    let new_field = reopened.add_field(2, FieldKind::Date).expect("field added");
    assert!(new_field > field && new_field != who, "new id {new_field} collides with saved ids");
    assert!(Preparation::discard(&path).is_ok());
}

#[test]
fn review_snapshot_keeps_pdf_identity() {
    let pdf = synthetic_pdf("identity");
    let (name, size, digest) = (pdf.name().to_owned(), pdf.size(), pdf.digest());
    let mut prep = Preparation::new(pdf);
    let who = prep.add_recipient("Hana").expect("recipient added");
    let field = prep.add_field(1, FieldKind::Signature).expect("field added");
    assert!(prep.assign(field, who).is_ok());
    place_valid(&mut prep, field);
    assert!(prep.review().is_ok());
    let review = prep.review_snapshot().expect("review present");
    assert_eq!(review.name, name);
    assert_eq!(review.size, size);
    assert_eq!(review.digest, digest);
}

#[test]
fn retry_autosave_recovers_after_failure_and_clears_error() {
    let path = temp_file("retry.json");
    let _ = fs::remove_dir_all(&path);
    // A directory at the draft path makes the autosave fail.
    fs::create_dir_all(&path).expect("create blocking directory");
    let mut prep = Preparation::new(synthetic_pdf("retry")).with_autosave(path.clone());
    prep.set_message("unsaved".to_owned());
    assert!(prep.autosave_error().is_some());
    assert!(prep.retry_autosave().is_err());
    assert!(prep.autosave_error().is_some());

    fs::remove_dir_all(&path).expect("remove blocking directory");
    assert!(prep.retry_autosave().is_ok());
    assert!(prep.autosave_error().is_none());
    let reopened = Preparation::reopen(synthetic_pdf("retry"), &path).expect("reopen after retry");
    assert_eq!(reopened.message(), "unsaved");
    assert!(Preparation::discard(&path).is_ok());
}

#[test]
fn retry_autosave_without_path_is_a_format_error() {
    let mut prep = Preparation::new(synthetic_pdf("no-path"));
    assert!(matches!(prep.retry_autosave(), Err(Error::Format(_))));
    assert!(prep.autosave_error().is_none());
}

#[test]
fn every_allowed_operation_runs_without_a_service() {
    // #118 has no service client, so these operations cannot reach one. This test runs the full
    // local flow and checks it succeeds with no service configured.
    let path = temp_file("zero.json");
    let mut prep = Preparation::new(synthetic_pdf("zero"));
    let who = prep.add_recipient("Dana").expect("recipient added");
    let field = prep.add_field(1, FieldKind::Signature).expect("field added");
    assert!(prep.assign(field, who).is_ok());
    place_valid(&mut prep, field);
    assert!(prep.review().is_ok());
    assert!(prep.save(&path).is_ok());
    assert!(Preparation::reopen(synthetic_pdf("zero"), &path).is_ok());
    assert!(Preparation::discard(&path).is_ok());
}

#[test]
fn locked_error_uses_the_spaced_product_name() {
    let message = Error::Locked.to_string();
    assert!(message.contains("Linchpin Sign"), "{message}");
    assert!(!message.contains("LinchpinSign"), "{message}");
}

#[test]
fn second_lock_is_blocked_while_the_first_lives_and_released_on_drop() {
    let dir = temp_dir("lock-lifecycle");
    let draft = dir.join("draft.json");
    let first = DraftLock::acquire(&draft).expect("first lock");
    assert_eq!(DraftLock::acquire(&draft).map(|_| ()), Err(Error::Locked));
    drop(first);
    assert!(DraftLock::acquire(&draft).is_ok());
    fs::remove_dir_all(dir).expect("clean test directory");
}

#[test]
fn unlocked_sidecar_residue_does_not_block() {
    let dir = temp_dir("lock-residue");
    let draft = dir.join("draft.json");
    fs::write(sidecar(&draft), b"crash residue").expect("write sidecar");
    let lock = DraftLock::acquire(&draft).expect("residue must not block");
    drop(lock);
    assert!(sidecar(&draft).exists());
    fs::remove_dir_all(dir).expect("clean test directory");
}

#[test]
fn acquire_neither_deletes_nor_rewrites_the_sidecar() {
    let dir = temp_dir("lock-sidecar");
    let draft = dir.join("draft.json");
    let original = b"existing sidecar bytes";
    fs::write(sidecar(&draft), original).expect("write sidecar");
    let lock = DraftLock::acquire(&draft).expect("lock");
    assert_eq!(fs::read(sidecar(&draft)).expect("read sidecar"), original);
    drop(lock);
    assert!(sidecar(&draft).exists());
    assert_eq!(fs::read(sidecar(&draft)).expect("read sidecar after drop"), original);
    fs::remove_dir_all(dir).expect("clean test directory");
}

#[test]
fn discard_removes_the_draft_but_keeps_ownership() {
    let dir = temp_dir("lock-discard");
    let draft = dir.join("draft.json");
    let mut prep = Preparation::new(synthetic_pdf("owned-discard"));
    prep.add_recipient("Ivy").expect("recipient added");
    prep.save(&draft).expect("save draft");
    let lock = DraftLock::acquire(&draft).expect("lock");
    Preparation::discard(&draft).expect("discard draft");
    assert!(!draft.exists());
    assert_eq!(DraftLock::acquire(&draft).map(|_| ()), Err(Error::Locked));
    drop(lock);
    assert!(DraftLock::acquire(&draft).is_ok());
    fs::remove_dir_all(dir).expect("clean test directory");
}

mod geometry;
mod preparation;
mod ui;

mod theme;

#[cfg(not(target_arch = "wasm32"))]
mod fixtures;
#[cfg(not(target_arch = "wasm32"))]
mod preview;

#[cfg(not(target_arch = "wasm32"))]
mod package;

#[cfg(not(target_arch = "wasm32"))]
mod review;

#[cfg(not(target_arch = "wasm32"))]
mod submission;
