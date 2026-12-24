//! Synthetic boundary cases for metadata framing and documented disk-access limits.
use super::*;
use linchpin_draft_service::records::{DraftMeta, MAX_META_BYTES, meta_bytes};
use linchpin_sealed_store::{self as sealed, Cipher};

fn cipher(state: &Path) -> Cipher {
    let key: [u8; 32] = std::fs::read(state.join("key")).unwrap().try_into().unwrap();
    Cipher::new(&key)
}

fn meta_path(state: &Path, id: &Id) -> PathBuf {
    state.join("drafts").join(format!("{id}.meta"))
}

fn read_meta(state: &Path, id: &Id) -> DraftMeta {
    let bytes = std::fs::read(meta_path(state, id)).unwrap();
    let plain = cipher(state).open(&bytes, format!("draft:{id}").as_bytes()).unwrap();
    serde_json::from_slice(&plain).unwrap()
}

fn put_meta(state: &Path, meta: &DraftMeta) -> Vec<u8> {
    let plain = serde_json::to_vec(meta).unwrap();
    let record = cipher(state).seal(&plain, format!("draft:{}", meta.id).as_bytes()).unwrap();
    sealed::atomic_write(&state.join("drafts"), &meta_path(state, &meta.id), &record).unwrap();
    record
}

#[test]
fn metadata_cap_includes_plaintext_boundary_but_excludes_sealed_framing() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    let time = chrono::DateTime::parse_from_rfc3339("2026-12-24T00:00:00Z").unwrap().with_timezone(&Utc);
    let mut store = Store::open_with_clock(&state, Arc::new(move || time)).unwrap();
    let proceeding = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proceeding, &slug);
    let original = store.read_draft(&pid(PERSON), &id).unwrap();
    store.save_draft(&pid(PERSON), &id, 1, SaveKind::Manual, original.docx.clone()).unwrap();
    let mut meta = read_meta(&state, &id);
    let mut deleted = meta.clone();
    deleted.deleted_at = Some(time);
    let growth = serde_json::to_vec(&deleted).unwrap().len() - serde_json::to_vec(&meta).unwrap().len();
    meta.template_slug.clear();
    let base = serde_json::to_vec(&meta).unwrap().len();
    meta.template_slug = "x".repeat(MAX_META_BYTES - growth - base);
    let plain = meta_bytes(&meta).unwrap();
    assert_eq!(plain.len() + growth, MAX_META_BYTES);
    let sealed = put_meta(&state, &meta);
    assert_eq!(sealed.len() - plain.len(), 29);
    assert!(sealed.len() > MAX_META_BYTES, "read cap must allow the AEAD framing");
    assert_eq!(store.read_draft(&pid(PERSON), &id).unwrap().docx, original.docx);
    assert_eq!(store.read_version(&pid(PERSON), &id, 1).unwrap().docx, original.docx);
    assert!(matches!(
        store.apply_draft(&pid(PERSON), &id, 2, original.proceeding, original.details, original.kept),
        Err(Error::Refused { code: "template_version", .. })
    ));
    store.delete_draft(&pid(PERSON), &id).unwrap();
    let mut at_cap = read_meta(&state, &id);
    assert_eq!(meta_bytes(&at_cap).unwrap().len(), MAX_META_BYTES);
    at_cap.template_slug.push('x');
    assert!(matches!(meta_bytes(&at_cap), Err(Error::Refused { code: "meta_too_large", .. })));
    store.recover_draft(&pid(PERSON), &id).unwrap();
    assert_eq!(store.read_draft(&pid(PERSON), &id).unwrap().docx, original.docx);
    assert!(store.read_version(&pid(PERSON), &id, 1).is_ok());
    // Simulate an oversized authenticated record, bypassing the writer's refusal.
    put_meta(&state, &at_cap);
    assert!(matches!(store.read_draft(&pid(PERSON), &id), Err(Error::Damaged)));
    assert!(matches!(store.read_version(&pid(PERSON), &id, 1), Err(Error::Damaged)));
}

#[test]
fn replay_of_an_old_valid_record_is_the_documented_disk_access_limit() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    let mut store = make_store(tmp.path());
    let proceeding = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proceeding, &slug);
    let original = store.read_draft(&pid(PERSON), &id).unwrap().docx;
    let old_meta = std::fs::read(meta_path(&state, &id)).unwrap();
    let replacement = docx_with_text("synthetic newer revision");
    store.save_draft(&pid(PERSON), &id, 1, SaveKind::Manual, replacement.clone()).unwrap();
    let new_meta = std::fs::read(meta_path(&state, &id)).unwrap();
    assert_eq!(store.read_draft(&pid(PERSON), &id).unwrap().summary.revision, 2);
    std::fs::write(meta_path(&state, &id), old_meta).unwrap();
    let replayed = store.read_draft(&pid(PERSON), &id).unwrap();
    assert_eq!(replayed.summary.revision, 1);
    assert_eq!(replayed.docx, original);
    std::fs::write(meta_path(&state, &id), new_meta).unwrap();
    assert_eq!(store.read_draft(&pid(PERSON), &id).unwrap().docx, replacement);
}

#[test]
fn proceeding_directory_permission_error_stops_cleanup_until_repaired() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    let mut store = make_store(tmp.path());
    let proceeding = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proceeding, &slug);
    let original = store.read_draft(&pid(PERSON), &id).unwrap().docx;
    drop(store);
    let orphan = state.join("contents").join(format!("{id}-1-{}.content", pid(PERSON2)));
    let leftover = state.join("contents/.tmp-synthetic");
    std::fs::write(&orphan, b"synthetic orphan").unwrap();
    std::fs::write(&leftover, b"synthetic interrupted write").unwrap();
    let dir = state.join("proceedings");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o000)).unwrap();
    assert!(matches!(Store::open(&state), Err(Error::Unavailable)));
    assert!(orphan.exists());
    assert!(leftover.exists());
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let store = Store::open(&state).unwrap();
    assert!(orphan.exists(), "a draft with a record keeps every file");
    assert!(!leftover.exists());
    assert_eq!(store.read_draft(&pid(PERSON), &id).unwrap().docx, original);
    assert_eq!(store.read_proceeding(&pid(PERSON), &proceeding).unwrap().values, proceeding_fixture());
}
