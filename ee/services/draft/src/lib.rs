//! Draft service storage: encrypted, versioned drafts and proceedings.
//! Synchronous, no Auth types. Write order for every save: (1) seal the new
//! DOCX blob and write it atomically, (2) seal and atomically replace the
//! meta record pointing at it. A crash between the steps leaves only an
//! orphan blob, cleaned on open; the old meta stays readable. A meta is
//! never written before its blob exists.

mod audit;
mod docx;

pub use audit::{AuditAction, AuditEvent, AuditKind, AuditResult};
pub use docx::{MAX_DOCX_BYTES, MAX_ENTRIES, MAX_EXPANDED_BYTES, check_docx};

use std::collections::BTreeSet;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use linchpin_draft_contract::{Contract, Document, Release, Resolved, Values};
use linchpin_draft_document::{Input, build};
use linchpin_sealed_store::{self as sealed, Cipher, StateLock};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const MAX_VERSIONS: usize = 20;
pub const RETENTION_DAYS: i64 = 30;

const EMBEDDED: &[(&str, &[u8])] = &[
    ("templates/on-court-affidavit.v2.json", include_bytes!("../../../../linchpin/contracts/draft/release/templates/on-court-affidavit.v2.json")),
    (
        "templates/on-court-notice-of-application.v2.json",
        include_bytes!("../../../../linchpin/contracts/draft/release/templates/on-court-notice-of-application.v2.json"),
    ),
    (
        "templates/on-court-notice-of-motion.v2.json",
        include_bytes!("../../../../linchpin/contracts/draft/release/templates/on-court-notice-of-motion.v2.json"),
    ),
    (
        "templates/on-court-statement-of-claim.v2.json",
        include_bytes!("../../../../linchpin/contracts/draft/release/templates/on-court-statement-of-claim.v2.json"),
    ),
    (
        "templates/on-court-statement-of-defence.v1.json",
        include_bytes!("../../../../linchpin/contracts/draft/release/templates/on-court-statement-of-defence.v1.json"),
    ),
];

fn embedded_release() -> Result<Release, Error> {
    let list = include_bytes!("../../../../linchpin/contracts/draft/release/release.json");
    let contract = Contract::load().map_err(|_| Error::Unavailable)?;
    Release::read(&contract, list, |p| EMBEDDED.iter().find(|(k, _)| *k == p).map(|(_, b)| b.to_vec())).map_err(|_| Error::Unavailable)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Conflict,
    NotFound,
    Refused(&'static str),
    Damaged,
    Unavailable,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Conflict => f.write_str("revision conflict"),
            Self::NotFound => f.write_str("not found"),
            Self::Refused(code) => write!(f, "refused: {code}"),
            Self::Damaged => f.write_str("record damaged"),
            Self::Unavailable => f.write_str("store unavailable"),
        }
    }
}
impl std::error::Error for Error {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveKind {
    Manual,
    Autosave,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct BlobRef {
    file: String,
    sha256: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct VersionRef {
    revision: u64,
    blob: BlobRef,
    proceeding: Values,
    details: Values,
    kept: BTreeSet<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct DraftMeta {
    id: String,
    owner: String,
    last_person: String,
    created: DateTime<Utc>,
    updated: DateTime<Utc>,
    revision: u64,
    template_slug: String,
    template_version: u32,
    layout: std::collections::BTreeMap<String, u32>,
    proceeding: Values,
    details: Values,
    kept: BTreeSet<String>,
    current: BlobRef,
    versions: Vec<VersionRef>,
    deleted_at: Option<DateTime<Utc>>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct ProceedingMeta {
    id: String,
    owner: String,
    last_person: String,
    created: DateTime<Utc>,
    updated: DateTime<Utc>,
    revision: u64,
    values: Values,
    deleted_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug)]
pub struct DraftSummary {
    pub id: String,
    pub owner: String,
    pub last_person: String,
    pub created: DateTime<Utc>,
    pub updated: DateTime<Utc>,
    pub revision: u64,
    pub template_slug: String,
    pub template_version: u32,
    pub version_count: usize,
    pub deleted: bool,
}
#[derive(Clone, Debug)]
pub struct ProceedingSummary {
    pub id: String,
    pub owner: String,
    pub revision: u64,
    pub updated: DateTime<Utc>,
    pub deleted: bool,
}
#[derive(Clone, Debug)]
pub struct DraftContent {
    pub summary: DraftSummary,
    pub proceeding: Values,
    pub details: Values,
    pub kept: BTreeSet<String>,
    pub docx: Vec<u8>,
}
#[derive(Clone, Debug)]
pub struct ListOutcome<T> {
    pub entries: Vec<T>,
    /// IDs whose records are damaged; other entries are still returned.
    pub damaged: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct VersionContent {
    pub revision: u64,
    pub proceeding: Values,
    pub details: Values,
    pub kept: BTreeSet<String>,
    pub docx: Vec<u8>,
}

/// One save's payload: field values plus the DOCX bytes of one revision.
#[derive(Clone, Debug)]
pub struct DraftSave {
    pub kind: SaveKind,
    pub proceeding: Values,
    pub details: Values,
    pub kept: BTreeSet<String>,
    pub docx: Vec<u8>,
}

pub struct Store {
    dir: PathBuf,
    cipher: Cipher,
    contract: Contract,
    release: Release,
    now: Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>,
    _lock: StateLock,
    fail_step: Option<&'static str>,
}

impl Store {
    pub fn open(dir: &Path) -> Result<Self, Error> {
        Self::open_with_clock(dir, Arc::new(Utc::now))
    }
    pub fn open_with_clock(dir: &Path, now: Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>) -> Result<Self, Error> {
        sealed::ensure_private_dir(dir).map_err(|_| Error::Unavailable)?;
        let lock = sealed::acquire_state_lock(dir).map_err(|_| Error::Unavailable)?;
        let key = sealed::load_or_create_key(&dir.join("key"), dir).map_err(|_| Error::Unavailable)?;
        let mut store = Self {
            dir: dir.to_path_buf(),
            cipher: Cipher::new(&key),
            contract: Contract::load().map_err(|_| Error::Unavailable)?,
            release: embedded_release()?,
            now,
            _lock: lock,
            fail_step: None,
        };
        for sub in ["drafts", "blobs", "proceedings", "audit"] {
            sealed::ensure_private_dir(&store.dir.join(sub)).map_err(|_| Error::Unavailable)?;
        }
        store.purge_expired()?;
        store.clean_orphans();
        Ok(store)
    }
    /// Test-only fault injection: fail the named write step ("blob" or "meta").
    pub fn set_fault(&mut self, step: Option<&'static str>) {
        self.fail_step = step;
    }
    fn now(&self) -> DateTime<Utc> {
        (self.now)()
    }
    fn drafts_dir(&self) -> PathBuf {
        self.dir.join("drafts")
    }
    fn blobs_dir(&self) -> PathBuf {
        self.dir.join("blobs")
    }
    fn proceedings_dir(&self) -> PathBuf {
        self.dir.join("proceedings")
    }
    fn audit_dir(&self) -> PathBuf {
        self.dir.join("audit")
    }
    fn meta_path(&self, id: &str) -> PathBuf {
        self.drafts_dir().join(format!("{id}.meta"))
    }
    fn proc_path(&self, id: &str) -> PathBuf {
        self.proceedings_dir().join(format!("{id}.meta"))
    }
    fn aad_draft(&self, id: &str) -> Vec<u8> {
        format!("draft:{id}").into_bytes()
    }
    fn aad_proc(&self, id: &str) -> Vec<u8> {
        format!("proceeding:{id}").into_bytes()
    }
    fn audit(&self, person: &str, action: AuditAction, kind: AuditKind, id: &str, result: AuditResult) {
        let event = AuditEvent { person: person.to_owned(), at: self.now(), action, kind, record_id: id.to_owned(), result };
        let Ok(json) = serde_json::to_vec(&event) else { return };
        let Ok(sealed_bytes) = self.cipher.seal(&json, b"audit") else { return };
        let seq = self
            .audit_dir()
            .read_dir()
            .map(|rd| rd.filter_map(|e| e.ok()).filter(|e| e.file_name().to_string_lossy().ends_with(".audit")).count())
            .unwrap_or(0);
        let _ = sealed::atomic_write(&self.audit_dir(), &self.audit_dir().join(format!("{seq:020}.audit")), &sealed_bytes);
    }
    fn audit_events(&self) -> Vec<AuditEvent> {
        let mut out = Vec::new();
        let Ok(rd) = self.audit_dir().read_dir() else { return out };
        let mut paths: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "audit")).collect();
        paths.sort();
        for p in paths {
            if let Ok(bytes) = sealed::read_capped(&p, 64 * 1024)
                && let Ok(open) = self.cipher.open(&bytes, b"audit")
                && let Ok(ev) = serde_json::from_slice::<AuditEvent>(&open)
            {
                out.push(ev);
            }
        }
        out
    }
    pub fn audit_log(&self) -> Vec<AuditEvent> {
        self.audit_events()
    }
    fn write_blob(&self, id: &str, revision: u64, docx: &[u8]) -> Result<BlobRef, Error> {
        if self.fail_step == Some("blob") {
            return Err(Error::Unavailable);
        }
        let file = format!("{id}-{revision}-{}.bin", sealed::new_id().map_err(|_| Error::Unavailable)?);
        let sealed_bytes = self.cipher.seal(docx, format!("blob:{id}:{revision}").as_bytes()).map_err(|_| Error::Unavailable)?;
        sealed::atomic_write(&self.blobs_dir(), &self.blobs_dir().join(&file), &sealed_bytes).map_err(|_| Error::Unavailable)?;
        Ok(BlobRef { file, sha256: hex(&Sha256::digest(docx)) })
    }
    fn read_blob(&self, id: &str, revision: u64, blob: &BlobRef) -> Result<Vec<u8>, Error> {
        let bytes = sealed::read_capped(&self.blobs_dir().join(&blob.file), MAX_DOCX_BYTES + 4096).map_err(|e| match e {
            sealed::StoreError::NotFound => Error::Damaged,
            sealed::StoreError::TooLarge => Error::Damaged,
            _ => Error::Unavailable,
        })?;
        let plain = self.cipher.open(&bytes, format!("blob:{id}:{revision}").as_bytes()).map_err(|_| Error::Damaged)?;
        if hex(&Sha256::digest(&plain)) != blob.sha256 || plain.len() > MAX_DOCX_BYTES {
            return Err(Error::Damaged);
        }
        Ok((*plain).clone())
    }
    fn write_meta(&self, meta: &DraftMeta) -> Result<(), Error> {
        if self.fail_step == Some("meta") {
            return Err(Error::Unavailable);
        }
        let json = serde_json::to_vec(meta).map_err(|_| Error::Unavailable)?;
        let sealed_bytes = self.cipher.seal(&json, &self.aad_draft(&meta.id)).map_err(|_| Error::Unavailable)?;
        sealed::atomic_write(&self.drafts_dir(), &self.meta_path(&meta.id), &sealed_bytes).map_err(|_| Error::Unavailable)
    }
    fn read_meta(&self, id: &str) -> Result<DraftMeta, Error> {
        sealed::check_id(id).map_err(|_| Error::NotFound)?;
        let bytes = sealed::read_capped(&self.meta_path(id), 16 * 1024 * 1024).map_err(|e| match e {
            sealed::StoreError::NotFound => Error::NotFound,
            sealed::StoreError::TooLarge => Error::Damaged,
            _ => Error::Unavailable,
        })?;
        let plain = self.cipher.open(&bytes, &self.aad_draft(id)).map_err(|_| Error::Damaged)?;
        serde_json::from_slice(&plain).map_err(|_| Error::Damaged)
    }
    fn write_proc(&self, meta: &ProceedingMeta) -> Result<(), Error> {
        let json = serde_json::to_vec(meta).map_err(|_| Error::Unavailable)?;
        let sealed_bytes = self.cipher.seal(&json, &self.aad_proc(&meta.id)).map_err(|_| Error::Unavailable)?;
        sealed::atomic_write(&self.proceedings_dir(), &self.proc_path(&meta.id), &sealed_bytes).map_err(|_| Error::Unavailable)
    }
    fn read_proc(&self, id: &str) -> Result<ProceedingMeta, Error> {
        sealed::check_id(id).map_err(|_| Error::NotFound)?;
        let bytes = sealed::read_capped(&self.proc_path(id), 16 * 1024 * 1024).map_err(|e| match e {
            sealed::StoreError::NotFound => Error::NotFound,
            sealed::StoreError::TooLarge => Error::Damaged,
            _ => Error::Unavailable,
        })?;
        let plain = self.cipher.open(&bytes, &self.aad_proc(id)).map_err(|_| Error::Damaged)?;
        serde_json::from_slice(&plain).map_err(|_| Error::Damaged)
    }
    fn document_for(&self, meta: &DraftMeta) -> Result<&Document, Error> {
        self.release.document(&meta.template_slug, meta.template_version).ok_or(Error::Damaged)
    }
    fn resolve(&self, doc: &Document, proceeding: &Values, details: &Values, kept: &BTreeSet<String>) -> Result<Resolved, Error> {
        self.contract.resolve(&doc.template, proceeding, details, kept).map_err(|_| Error::Refused("values"))
    }
    fn summary(meta: &DraftMeta) -> DraftSummary {
        DraftSummary {
            id: meta.id.clone(),
            owner: meta.owner.clone(),
            last_person: meta.last_person.clone(),
            created: meta.created,
            updated: meta.updated,
            revision: meta.revision,
            template_slug: meta.template_slug.clone(),
            template_version: meta.template_version,
            version_count: meta.versions.len(),
            deleted: meta.deleted_at.is_some(),
        }
    }

    // ---- proceedings ----
    pub fn create_proceeding(&mut self, owner: &str, person: &str, values: Values) -> Result<String, Error> {
        self.contract.check_proceeding(&values).map_err(|_| Error::Refused("values"))?;
        let id = sealed::new_id().map_err(|_| Error::Unavailable)?;
        let now = self.now();
        let meta = ProceedingMeta {
            id: id.clone(),
            owner: owner.to_owned(),
            last_person: person.to_owned(),
            created: now,
            updated: now,
            revision: 1,
            values,
            deleted_at: None,
        };
        self.write_proc(&meta)?;
        self.audit(person, AuditAction::Create, AuditKind::Proceeding, &id, AuditResult::Ok);
        Ok(id)
    }
    pub fn read_proceeding(&self, person: &str, id: &str) -> Result<(ProceedingSummary, Values), Error> {
        match self.read_proc(id) {
            Ok(m) => {
                if m.deleted_at.is_some() {
                    self.audit(person, AuditAction::Read, AuditKind::Proceeding, id, AuditResult::NotFound);
                    return Err(Error::NotFound);
                }
                self.audit(person, AuditAction::Read, AuditKind::Proceeding, id, AuditResult::Ok);
                Ok((ProceedingSummary { id: m.id, owner: m.owner, revision: m.revision, updated: m.updated, deleted: false }, m.values))
            }
            Err(e) => {
                self.audit(person, AuditAction::Read, AuditKind::Proceeding, id, audit_result(&e));
                Err(e)
            }
        }
    }
    pub fn save_proceeding(&mut self, person: &str, id: &str, expected: u64, values: Values) -> Result<u64, Error> {
        let mut m = match self.read_proc(id) {
            Ok(m) => m,
            Err(e) => {
                self.audit(person, AuditAction::Save, AuditKind::Proceeding, id, audit_result(&e));
                return Err(e);
            }
        };
        if m.deleted_at.is_some() {
            return Err(Error::NotFound);
        }
        if m.revision != expected {
            self.audit(person, AuditAction::Save, AuditKind::Proceeding, id, AuditResult::Conflict);
            return Err(Error::Conflict);
        }
        self.contract.check_proceeding(&values).map_err(|_| Error::Refused("values"))?;
        m.revision += 1;
        m.values = values;
        m.last_person = person.to_owned();
        m.updated = self.now();
        self.write_proc(&m)?;
        self.audit(person, AuditAction::Save, AuditKind::Proceeding, id, AuditResult::Ok);
        Ok(m.revision)
    }
    pub fn list_proceedings(&self, person: &str, owner: &str) -> ListOutcome<ProceedingSummary> {
        let mut out = ListOutcome { entries: Vec::new(), damaged: Vec::new() };
        let Ok(rd) = self.proceedings_dir().read_dir() else { return out };
        for e in rd.filter_map(|e| e.ok()) {
            let name = e.file_name().to_string_lossy().to_string();
            let Some(id) = name.strip_suffix(".meta") else { continue };
            match self.read_proc(id) {
                Ok(m) if m.owner == owner && m.deleted_at.is_none() => {
                    out.entries.push(ProceedingSummary { id: m.id, owner: m.owner, revision: m.revision, updated: m.updated, deleted: false })
                }
                Ok(_) => {}
                Err(Error::Damaged) => out.damaged.push(id.to_owned()),
                Err(_) => {}
            }
        }
        out.entries.sort_by(|a, b| a.id.cmp(&b.id));
        self.audit(person, AuditAction::List, AuditKind::Proceeding, owner, AuditResult::Ok);
        out
    }
    pub fn delete_proceeding(&mut self, person: &str, id: &str) -> Result<(), Error> {
        let mut m = self.read_proc(id).inspect_err(|e| self.audit(person, AuditAction::Delete, AuditKind::Proceeding, id, audit_result(e)))?;
        if m.deleted_at.is_some() {
            return Err(Error::NotFound);
        }
        m.deleted_at = Some(self.now());
        m.last_person = person.to_owned();
        self.write_proc(&m)?;
        self.audit(person, AuditAction::Delete, AuditKind::Proceeding, id, AuditResult::Ok);
        Ok(())
    }
    pub fn recover_proceeding(&mut self, person: &str, id: &str) -> Result<(), Error> {
        let mut m = self.read_proc(id)?;
        if m.deleted_at.is_none() {
            return Err(Error::NotFound);
        }
        if self.now() - m.deleted_at.unwrap() > Duration::days(RETENTION_DAYS) {
            return Err(Error::NotFound);
        }
        m.deleted_at = None;
        m.last_person = person.to_owned();
        m.updated = self.now();
        self.write_proc(&m)?;
        self.audit(person, AuditAction::Recover, AuditKind::Proceeding, id, AuditResult::Ok);
        Ok(())
    }

    // ---- drafts ----
    pub fn create_draft(
        &mut self,
        owner: &str,
        person: &str,
        proceeding_id: &str,
        template_slug: &str,
        details: Values,
        kept: BTreeSet<String>,
    ) -> Result<String, Error> {
        let (_, proceeding) = self.read_proceeding(person, proceeding_id)?;
        let doc = self.release.documents.iter().find(|d| d.template.slug == template_slug && d.offered).ok_or(Error::Refused("template"))?;
        let resolved = self.resolve(doc, &proceeding, &details, &kept)?;
        let docx = build(&Input { contract: &self.contract, document: doc, values: &resolved }).map_err(|r| Error::Refused(r.code))?;
        check_docx(&docx).map_err(|r| Error::Refused(r.0))?;
        let id = sealed::new_id().map_err(|_| Error::Unavailable)?;
        let now = self.now();
        let blob = self.write_blob(&id, 1, &docx)?;
        let meta = DraftMeta {
            id: id.clone(),
            owner: owner.to_owned(),
            last_person: person.to_owned(),
            created: now,
            updated: now,
            revision: 1,
            template_slug: doc.template.slug.clone(),
            template_version: doc.template.version,
            layout: doc.layout.clone(),
            proceeding,
            details,
            kept,
            current: blob,
            versions: Vec::new(),
            deleted_at: None,
        };
        self.write_meta(&meta)?;
        self.audit(person, AuditAction::Create, AuditKind::Draft, &id, AuditResult::Ok);
        Ok(id)
    }
    pub fn read_draft(&self, person: &str, id: &str) -> Result<DraftContent, Error> {
        let m = match self.read_meta(id) {
            Ok(m) => m,
            Err(e) => {
                self.audit(person, AuditAction::Read, AuditKind::Draft, id, audit_result(&e));
                return Err(e);
            }
        };
        if m.deleted_at.is_some() {
            return Err(Error::NotFound);
        }
        let docx = self.read_blob(id, m.revision, &m.current)?;
        self.audit(person, AuditAction::Read, AuditKind::Draft, id, AuditResult::Ok);
        Ok(DraftContent { summary: Self::summary(&m), proceeding: m.proceeding, details: m.details, kept: m.kept, docx })
    }
    pub fn list_drafts(&self, person: &str, owner: &str) -> ListOutcome<DraftSummary> {
        let mut out = ListOutcome { entries: Vec::new(), damaged: Vec::new() };
        let Ok(rd) = self.drafts_dir().read_dir() else { return out };
        for e in rd.filter_map(|e| e.ok()) {
            let name = e.file_name().to_string_lossy().to_string();
            let Some(id) = name.strip_suffix(".meta") else { continue };
            match self.read_meta(id) {
                Ok(m) if m.owner == owner && m.deleted_at.is_none() => out.entries.push(Self::summary(&m)),
                Ok(_) => {}
                Err(Error::Damaged) => out.damaged.push(id.to_owned()),
                Err(_) => {}
            }
        }
        out.entries.sort_by(|a, b| a.id.cmp(&b.id));
        self.audit(person, AuditAction::List, AuditKind::Draft, owner, AuditResult::Ok);
        out
    }
    pub fn save_draft(&mut self, person: &str, id: &str, expected: u64, save: DraftSave) -> Result<u64, Error> {
        let DraftSave { kind, proceeding, details, kept, docx } = save;
        let mut m = match self.read_meta(id) {
            Ok(m) => m,
            Err(e) => {
                self.audit(person, AuditAction::Save, AuditKind::Draft, id, audit_result(&e));
                return Err(e);
            }
        };
        if m.deleted_at.is_some() {
            return Err(Error::NotFound);
        }
        if m.revision != expected {
            self.audit(person, AuditAction::Save, AuditKind::Draft, id, AuditResult::Conflict);
            return Err(Error::Conflict);
        }
        check_docx(&docx).map_err(|r| Error::Refused(r.0))?;
        let doc = self.document_for(&m)?;
        self.resolve(doc, &proceeding, &details, &kept)?;
        let new_revision = if kind == SaveKind::Manual { m.revision + 1 } else { m.revision };
        let blob = self.write_blob(id, new_revision, &docx)?;
        if kind == SaveKind::Manual {
            m.versions.insert(
                0,
                VersionRef {
                    revision: m.revision,
                    blob: std::mem::replace(&mut m.current, blob),
                    proceeding: std::mem::replace(&mut m.proceeding, proceeding),
                    details: std::mem::replace(&mut m.details, details),
                    kept: std::mem::replace(&mut m.kept, kept),
                },
            );
            m.versions.truncate(MAX_VERSIONS);
            m.revision = new_revision;
        } else {
            m.current = blob;
            m.proceeding = proceeding;
            m.details = details;
            m.kept = kept;
        }
        m.last_person = person.to_owned();
        m.updated = self.now();
        self.write_meta(&m)?;
        self.audit(person, AuditAction::Save, AuditKind::Draft, id, AuditResult::Ok);
        Ok(m.revision)
    }
    pub fn read_version(&self, person: &str, id: &str, revision: u64) -> Result<VersionContent, Error> {
        let m = self.read_meta(id)?;
        let v = m.versions.iter().find(|v| v.revision == revision).ok_or(Error::NotFound)?;
        let docx = self.read_blob(id, v.revision, &v.blob)?;
        self.audit(person, AuditAction::VersionRead, AuditKind::Draft, id, AuditResult::Ok);
        Ok(VersionContent { revision: v.revision, proceeding: v.proceeding.clone(), details: v.details.clone(), kept: v.kept.clone(), docx })
    }
    pub fn apply_draft(
        &mut self,
        person: &str,
        id: &str,
        expected: u64,
        proceeding: Values,
        details: Values,
        kept: BTreeSet<String>,
    ) -> Result<u64, Error> {
        let m = self.read_meta(id)?;
        if m.deleted_at.is_some() {
            return Err(Error::NotFound);
        }
        if m.revision != expected {
            self.audit(person, AuditAction::Apply, AuditKind::Draft, id, AuditResult::Conflict);
            return Err(Error::Conflict);
        }
        let doc = self.document_for(&m)?;
        let saved_resolved = self.resolve(doc, &m.proceeding, &m.details, &m.kept)?;
        let new_resolved = self.resolve(doc, &proceeding, &details, &kept)?;
        let current = self.read_blob(id, m.revision, &m.current)?;
        let rebuilt =
            linchpin_draft_document::apply(&current, &Input { contract: &self.contract, document: doc, values: &saved_resolved }, &new_resolved)
                .map_err(|r| Error::Refused(r.code))?;
        check_docx(&rebuilt).map_err(|r| Error::Refused(r.0))?;
        // Reuse save path: manual save with the rebuilt bytes.
        self.save_draft(person, id, expected, DraftSave { kind: SaveKind::Manual, proceeding, details, kept, docx: rebuilt })
    }
    pub fn delete_draft(&mut self, person: &str, id: &str) -> Result<(), Error> {
        let mut m = self.read_meta(id).inspect_err(|e| self.audit(person, AuditAction::Delete, AuditKind::Draft, id, audit_result(e)))?;
        if m.deleted_at.is_some() {
            return Err(Error::NotFound);
        }
        m.deleted_at = Some(self.now());
        m.last_person = person.to_owned();
        self.write_meta(&m)?;
        self.audit(person, AuditAction::Delete, AuditKind::Draft, id, AuditResult::Ok);
        Ok(())
    }
    pub fn recover_draft(&mut self, person: &str, id: &str) -> Result<(), Error> {
        let mut m = self.read_meta(id)?;
        let Some(deleted) = m.deleted_at else { return Err(Error::NotFound) };
        if self.now() - deleted > Duration::days(RETENTION_DAYS) {
            return Err(Error::NotFound);
        }
        m.deleted_at = None;
        m.last_person = person.to_owned();
        m.updated = self.now();
        self.write_meta(&m)?;
        self.audit(person, AuditAction::Recover, AuditKind::Draft, id, AuditResult::Ok);
        Ok(())
    }
    pub fn purge_expired(&mut self) -> Result<(), Error> {
        let now = self.now();
        let mut remove: Vec<(PathBuf, Vec<String>)> = Vec::new();
        if let Ok(rd) = self.drafts_dir().read_dir() {
            for e in rd.filter_map(|e| e.ok()) {
                let name = e.file_name().to_string_lossy().to_string();
                let Some(id) = name.strip_suffix(".meta") else { continue };
                if let Ok(m) = self.read_meta(id)
                    && let Some(d) = m.deleted_at
                    && now - d > Duration::days(RETENTION_DAYS)
                {
                    let mut blobs: Vec<String> = m.versions.iter().map(|v| v.blob.file.clone()).collect();
                    blobs.push(m.current.file.clone());
                    remove.push((self.meta_path(id), blobs));
                }
            }
        }
        if let Ok(rd) = self.proceedings_dir().read_dir() {
            for e in rd.filter_map(|e| e.ok()) {
                let name = e.file_name().to_string_lossy().to_string();
                let Some(id) = name.strip_suffix(".meta") else { continue };
                if let Ok(m) = self.read_proc(id)
                    && let Some(d) = m.deleted_at
                    && now - d > Duration::days(RETENTION_DAYS)
                {
                    remove.push((self.proc_path(id), Vec::new()));
                }
            }
        }
        for (meta, blobs) in remove {
            let _ = std::fs::remove_file(&meta);
            for b in blobs {
                let _ = std::fs::remove_file(self.blobs_dir().join(b));
            }
        }
        Ok(())
    }
    fn clean_orphans(&mut self) {
        let mut referenced = BTreeSet::new();
        let mut damaged = false;
        if let Ok(rd) = self.drafts_dir().read_dir() {
            for e in rd.filter_map(|e| e.ok()) {
                let name = e.file_name().to_string_lossy().to_string();
                let Some(id) = name.strip_suffix(".meta") else { continue };
                match self.read_meta(id) {
                    Ok(m) => {
                        referenced.insert(m.current.file.clone());
                        referenced.extend(m.versions.iter().map(|v| v.blob.file.clone()));
                    }
                    Err(Error::Damaged) => damaged = true,
                    Err(_) => {}
                }
            }
        }
        if damaged {
            return; // never orphan-clean while a meta is unreadable
        }
        if let Ok(rd) = self.blobs_dir().read_dir() {
            for e in rd.filter_map(|e| e.ok()) {
                if !referenced.contains(&e.file_name().to_string_lossy().to_string()) {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }
    pub fn release(&self) -> &Release {
        &self.release
    }
}

fn audit_result(e: &Error) -> AuditResult {
    match e {
        Error::Conflict => AuditResult::Conflict,
        Error::NotFound => AuditResult::NotFound,
        Error::Refused(_) => AuditResult::Refused,
        Error::Damaged => AuditResult::Damaged,
        Error::Unavailable => AuditResult::Unavailable,
    }
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
