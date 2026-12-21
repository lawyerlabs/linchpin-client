//! Filed-record store behaviour.

use linchpin_app::firm_sign::ArtifactKind;
use linchpin_app::sign_drafts::DraftStore;
use linchpin_app::sign_records::{RecordError, RecordMeta, RecordStore, SignerMeta};
use std::collections::HashMap;
use std::sync::Arc;

const ID: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f90";
const OWNER: &str = "b1b2c3d4e5f60718293a4b5c6d7e8f91";

fn clock() -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::from_timestamp(1_700_000_000, 0).unwrap()
}

struct Dir(std::path::PathBuf);
impl Dir {
    fn new() -> Self {
        let mut raw = [0u8; 8];
        getrandom::fill(&mut raw).unwrap();
        let name: String = raw.iter().map(|b| format!("{b:02x}")).collect();
        // Do not pre-create; DraftStore::open creates it at 0700.
        Self(std::env::temp_dir().join(format!("linchpin-app-records-{name}")))
    }
    fn path(&self) -> &std::path::Path {
        &self.0
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn store(dir: &Dir) -> Arc<RecordStore> {
    let drafts = Arc::new(DraftStore::open_with_clock(dir.path(), clock).unwrap());
    Arc::new(RecordStore::new(drafts.records_dir(), drafts))
}

fn meta() -> RecordMeta {
    RecordMeta {
        id: ID.to_owned(),
        owner_id: OWNER.to_owned(),
        sender_id: OWNER.to_owned(),
        title: "Synthetic agreement".to_owned(),
        signing_order: "parallel".to_owned(),
        completed_at: Some("2026-12-20T15:04:05Z".to_owned()),
        filed_at: "2026-12-20T15:05:05Z".to_owned(),
        signers: vec![SignerMeta { name: "Synthetic Signer".to_owned(), email: "signer@example.invalid".to_owned(), signed_at: None }],
        artifact_sha256: HashMap::new(),
    }
}

#[test]
fn write_and_read_meta() {
    let dir = Dir::new();
    let store = store(&dir);
    store.write_meta(ID, &meta()).unwrap();
    assert!(store.exists(ID));
    assert_eq!(store.read_meta(ID).unwrap().as_ref(), Some(&meta()));
}

#[test]
fn write_and_read_artifact() {
    let dir = Dir::new();
    let store = store(&dir);
    store.write_meta(ID, &meta()).unwrap();
    store.write_artifact(ID, ArtifactKind::Signed, b"%PDF-1.7 synthetic").unwrap();
    assert_eq!(store.read_artifact(ID, ArtifactKind::Signed).unwrap(), b"%PDF-1.7 synthetic");
}

#[test]
fn missing_meta_means_not_found() {
    let dir = Dir::new();
    let store = store(&dir);
    store.write_artifact(ID, ArtifactKind::Signed, b"%PDF-1.7 synthetic").unwrap();
    assert!(!store.exists(ID));
    assert_eq!(store.read_meta(ID).unwrap(), None);
    assert!(matches!(store.read_artifact(ID, ArtifactKind::Signed), Err(RecordError::NotFound)));
}

#[test]
fn delete_removes_directory() {
    let dir = Dir::new();
    let store = store(&dir);
    store.write_meta(ID, &meta()).unwrap();
    store.delete(ID, OWNER).unwrap();
    assert!(!store.exists(ID));
    assert!(!dir.path().join("records").join(ID).exists());
}

#[test]
fn decrypt_with_wrong_aad_fails() {
    let dir = Dir::new();
    let drafts = Arc::new(DraftStore::open_with_clock(dir.path(), clock).unwrap());
    let store = RecordStore::new(drafts.records_dir(), Arc::clone(&drafts));
    store.write_meta(ID, &meta()).unwrap();
    let blob = std::fs::read(dir.path().join("records").join(ID).join("meta.bin")).unwrap();
    // Wrong AAD (artifact filename instead of meta.bin) must not decrypt.
    assert!(matches!(drafts.decrypt_record(&blob, format!("{ID}/signed.bin").as_bytes()), Err(linchpin_app::sign_drafts::DraftError::Corrupt)));
    assert!(drafts.decrypt_record(&blob, format!("{ID}/meta.bin").as_bytes()).is_ok());
}
