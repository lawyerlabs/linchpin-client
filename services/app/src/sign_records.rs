//! Encrypted filed-record store.
//! Records live under `<state_dir>/records/<id>/`.
//! Files: `meta.bin`, `signed.bin`, `certificate.bin`, `audit-log.bin`.
//! Format: `version(1) ‖ nonce(12) ‖ AES-256-GCM(plaintext)`,
//! associated data: `"<id>/<filename>"`.
//! `meta.bin` is written last. A record without a readable `meta.bin` does not exist.
//! No automatic expiry. Delete removes the directory and writes an audit line.

use crate::firm_sign::ArtifactKind;
use crate::sign_drafts::{DraftError, DraftStore};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

pub const MAX_ARTIFACT: usize = 16 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum RecordError {
    NotFound,
    Corrupt,
    TooLarge,
    Io(String),
}

impl From<DraftError> for RecordError {
    fn from(e: DraftError) -> Self {
        match e {
            DraftError::NotFound => Self::NotFound,
            DraftError::Corrupt => Self::Corrupt,
            DraftError::RecordTooLarge => Self::TooLarge,
            DraftError::InvalidId => Self::NotFound,
            _ => Self::Io(e.to_string()),
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
pub struct RecordMeta {
    pub id: String,
    pub owner_id: String,
    pub sender_id: String,
    pub title: String,
    pub signing_order: String,
    pub completed_at: Option<String>,
    pub filed_at: String,
    pub signers: Vec<SignerMeta>,
    pub artifact_sha256: HashMap<String, String>,
}

impl RecordMeta {
    /// The latest signing time, only when the record has the time of every signer.
    /// Records filed by an older version have none.
    pub fn last_signed_at(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        let times = self.signers.iter().map(|s| chrono::DateTime::parse_from_rfc3339(s.signed_at.as_deref()?).ok());
        times.collect::<Option<Vec<_>>>()?.into_iter().max().map(|t| t.with_timezone(&chrono::Utc))
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
pub struct SignerMeta {
    pub name: String,
    pub email: String,
    pub signed_at: Option<String>,
}

pub struct RecordStore {
    records_dir: PathBuf,
    drafts: Arc<DraftStore>,
}

impl RecordStore {
    pub fn new(records_dir: PathBuf, drafts: Arc<DraftStore>) -> Self {
        Self { records_dir, drafts }
    }

    fn dir(&self, id: &str) -> Result<PathBuf, RecordError> {
        if !crate::firm_sign::valid_hex32(id) {
            return Err(RecordError::NotFound);
        }
        Ok(self.records_dir.join(id))
    }

    fn aad(id: &str, filename: &str) -> Vec<u8> {
        format!("{id}/{filename}").into_bytes()
    }

    fn write_encrypted(&self, id: &str, filename: &str, plain: &[u8]) -> Result<(), RecordError> {
        if plain.len() > MAX_ARTIFACT {
            return Err(RecordError::TooLarge);
        }
        let dir = self.dir(id)?;
        std::fs::create_dir_all(&dir).map_err(|e| RecordError::Io(e.to_string()))?;
        let blob = self.drafts.encrypt_record(plain, &Self::aad(id, filename))?;
        linchpin_sealed_store::atomic_write(&dir, &dir.join(filename), &blob).map_err(DraftError::from)?;
        Ok(())
    }

    fn read_encrypted(&self, id: &str, filename: &str) -> Result<Vec<u8>, RecordError> {
        let dir = self.dir(id)?;
        let blob = match std::fs::read(dir.join(filename)) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(RecordError::NotFound),
            Err(e) => return Err(RecordError::Io(e.to_string())),
        };
        if blob.len() > MAX_ARTIFACT + 1024 {
            return Err(RecordError::TooLarge);
        }
        let plain = self.drafts.decrypt_record(&blob, &Self::aad(id, filename))?;
        if plain.len() > MAX_ARTIFACT {
            return Err(RecordError::TooLarge);
        }
        Ok(plain)
    }

    pub fn exists(&self, id: &str) -> bool {
        self.read_meta(id).ok().flatten().is_some()
    }

    pub fn read_meta(&self, id: &str) -> Result<Option<RecordMeta>, RecordError> {
        match self.read_encrypted(id, "meta.bin") {
            Ok(plain) => {
                let meta: RecordMeta = serde_json::from_slice(&plain).map_err(|_| RecordError::Corrupt)?;
                if meta.id != id {
                    return Err(RecordError::Corrupt);
                }
                Ok(Some(meta))
            }
            Err(RecordError::NotFound) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Persist every directory entry on the path from the existing state directory to the files.
    pub fn sync_directory_entries(&self, id: &str) -> Result<(), RecordError> {
        let dir = self.dir(id)?;
        for path in dir.ancestors().take(3) {
            linchpin_sealed_store::sync_dir(path).map_err(DraftError::from)?;
        }
        Ok(())
    }

    pub fn write_artifact(&self, id: &str, kind: ArtifactKind, bytes: &[u8]) -> Result<(), RecordError> {
        self.write_encrypted(id, kind.filename(), bytes)
    }

    pub fn write_meta(&self, id: &str, meta: &RecordMeta) -> Result<(), RecordError> {
        let plain = serde_json::to_vec(meta).map_err(|e| RecordError::Io(e.to_string()))?;
        self.write_encrypted(id, "meta.bin", &plain)
    }

    pub fn read_artifact(&self, id: &str, kind: ArtifactKind) -> Result<Vec<u8>, RecordError> {
        if !self.exists(id) {
            return Err(RecordError::NotFound);
        }
        self.read_encrypted(id, kind.filename())
    }

    pub fn delete(&self, id: &str, actor: &str) -> Result<(), RecordError> {
        let Some(meta) = self.read_meta(id)? else { return Err(RecordError::NotFound) };
        let dir = self.dir(id)?;
        std::fs::remove_dir_all(&dir).map_err(|e| RecordError::Io(e.to_string()))?;
        self.append_audit(&format!("delete record={id} owner={} actor={actor}\n", meta.owner_id))
    }

    pub fn list(&self) -> Result<Vec<RecordMeta>, RecordError> {
        let mut out = Vec::new();
        let entries = match std::fs::read_dir(&self.records_dir) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
            Err(e) => return Err(RecordError::Io(e.to_string())),
        };
        for entry in entries {
            let entry = entry.map_err(|e| RecordError::Io(e.to_string()))?;
            if !entry.path().is_dir() {
                continue;
            }
            if let Some(id) = entry.file_name().to_str()
                && let Ok(Some(meta)) = self.read_meta(id)
            {
                out.push(meta);
            }
        }
        Ok(out)
    }

    fn append_audit(&self, line: &str) -> Result<(), RecordError> {
        use std::io::Write as _;
        std::fs::create_dir_all(&self.records_dir).map_err(|e| RecordError::Io(e.to_string()))?;
        let path = self.records_dir.join("audit.log");
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path).map_err(|e| RecordError::Io(e.to_string()))?;
        f.write_all(line.as_bytes()).map_err(|e| RecordError::Io(e.to_string()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn store() -> (Arc<DraftStore>, RecordStore) {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("linchpin-records-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let drafts = Arc::new(DraftStore::open(&dir).unwrap());
        (Arc::clone(&drafts), RecordStore::new(drafts.records_dir(), drafts))
    }

    fn meta(id: &str) -> RecordMeta {
        RecordMeta {
            id: id.into(),
            owner_id: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
            sender_id: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
            title: "Agreement".into(),
            signing_order: "sequential".into(),
            completed_at: Some("2026-12-20T15:04:05Z".into()),
            filed_at: "2026-12-20T15:05:05Z".into(),
            signers: vec![SignerMeta { name: "Signer One".into(), email: "one@example.test".into(), signed_at: Some("2026-12-20T15:04:05Z".into()) }],
            artifact_sha256: HashMap::new(),
        }
    }

    #[test]
    fn record_without_meta_does_not_exist() {
        let (_d, records) = store();
        let id = "00000000000000000000000000000001";
        records.write_artifact(id, ArtifactKind::Signed, b"signed-pdf").unwrap();
        assert!(!records.exists(id));
        assert_eq!(records.read_artifact(id, ArtifactKind::Signed), Err(RecordError::NotFound));
        records.write_meta(id, &meta(id)).unwrap();
        assert!(records.exists(id));
        assert_eq!(records.read_artifact(id, ArtifactKind::Signed).unwrap(), b"signed-pdf");
    }

    #[test]
    fn list_skips_incomplete_records_and_delete_writes_audit() {
        let (_d, records) = store();
        let complete = "00000000000000000000000000000002";
        let partial = "00000000000000000000000000000003";
        records.write_meta(complete, &meta(complete)).unwrap();
        records.write_artifact(partial, ArtifactKind::Signed, b"signed-pdf").unwrap();
        let listed: Vec<String> = records.list().unwrap().into_iter().map(|m| m.id).collect();
        assert_eq!(listed, vec![complete.to_string()]);
        records.delete(complete, "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb").unwrap();
        assert!(!records.exists(complete));
        let audit = std::fs::read_to_string(records_dir_of(&records)).unwrap();
        assert!(audit.contains(complete));
        assert!(audit.contains("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"));
    }

    fn records_dir_of(records: &RecordStore) -> PathBuf {
        records.records_dir.join("audit.log")
    }
}
