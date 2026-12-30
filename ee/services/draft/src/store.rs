//! The store. Synchronous, no Auth types. Write order for every save:
//! (1) seal the new content file and write it atomically, (2) seal and
//! atomically replace the meta record pointing at it. A crash between the
//! steps leaves only an orphan content file; the old meta stays readable. A
//! meta is never written before its content exists. A save that failed for
//! certain removes its own content file.
//! Open refuses a state that has a key but lacks a directory. It then cleans
//! orphans, but only if it can read every record. A restore can mix records and
//! contents of different times, so no orphan of a draft that has a record is
//! deleted. If a draft has content but no record, the audit log must show that it
//! was purged or that its create failed: an empty or partly copied `drafts/` is
//! not a reason to delete text.
//! An old valid record put back by someone with disk access is not detected.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use linchpin_draft_contract::{Contract, Document, Release, Resolved, Values};
use linchpin_draft_document::{self as document, Input};
use linchpin_sealed_store::{self as sealed, Cipher, StateLock};
use sha2::{Digest, Sha256};

use crate::apply_child::{ApplyInput, ApplyJob};
use crate::audit::{self, AuditAction, AuditEvent, AuditKind, AuditResult, AuditWriter};
use crate::docx::{check_docx, check_links};
use crate::error::Error;
use crate::ids::Id;
use crate::records::{
    Caption, ContentRef, ContentValues, DraftContent, DraftMeta, DraftSummary, LinkedProceeding, ListOutcome, MAX_META_BYTES, MAX_VALUES_BYTES,
    ProceedingContent, ProceedingLink, ProceedingMeta, ProceedingSummary, Source, ValuesFrom, VersionContent, VersionRef, linked_sources, meta_bytes,
    values_bytes,
};

pub const MAX_VERSIONS: usize = 20;
pub const RETENTION_DAYS: i64 = 30;
const PURGE_INTERVAL_DAYS: i64 = 7;
/// A larger step back shows that the clock was wrong. A smaller one is a normal correction.
const CLOCK_STEP_BACK_MINUTES: i64 = 5;
/// Firm templates. Not in [`STATE_DIRS`]: a state from before firm templates has no such directory.
const TEMPLATE_DIRS: [&str; 2] = ["templates", "templates/audit"];
const STATE_KEY_TAG: u8 = 2;
const STATE_DIRS: [&str; 5] = ["drafts", "contents", "proceedings", "audit", "state"];

mod templates;

pub use templates::{FIRM_PREFIX, PackageFiles, TemplateSummary};

struct Built {
    version: u32,
    layout: std::collections::BTreeMap<String, u32>,
    docx: Vec<u8>,
    missing: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveKind {
    Manual,
    Autosave,
}

pub struct Store {
    dir: PathBuf,
    cipher: Cipher,
    contract: Contract,
    release: Release,
    now: Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>,
    _lock: StateLock,
    audit: AuditWriter,
    template_audit: AuditWriter,
    #[cfg(feature = "test-faults")]
    fail_step: std::sync::Mutex<Option<&'static str>>,
}

impl Store {
    pub fn open(dir: &Path) -> Result<Self, Error> {
        Self::open_with_clock(dir, Arc::new(Utc::now))
    }

    pub fn open_with_clock(dir: &Path, now: Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>) -> Result<Self, Error> {
        // Check before taking the lock to leave incomplete snapshots untouched.
        Self::check_state(dir)?;
        sealed::ensure_private_dir(dir).map_err(|_| Error::Unavailable)?;
        let lock = sealed::acquire_state_lock(dir).map_err(|_| Error::Unavailable)?;
        Self::check_state(dir)?;
        for sub in STATE_DIRS.into_iter().chain(TEMPLATE_DIRS) {
            sealed::ensure_private_dir(&dir.join(sub)).map_err(|_| Error::Unavailable)?;
        }
        let key = sealed::load_or_upgrade_tagged_key(&dir.join("key"), dir, STATE_KEY_TAG).map_err(|_| Error::Unavailable)?;
        let mut store = Self {
            dir: dir.to_path_buf(),
            cipher: Cipher::new(&key),
            contract: Contract::load().map_err(|_| Error::Unavailable)?,
            release: embedded_release()?,
            now,
            _lock: lock,
            audit: AuditWriter::new(dir.join("audit"), Cipher::new(&key)),
            template_audit: AuditWriter::new(dir.join("templates/audit"), Cipher::new(&key)),
            #[cfg(feature = "test-faults")]
            fail_step: std::sync::Mutex::new(None),
        };
        match store.clean_orphans() {
            Ok(()) | Err(Error::Damaged) => {}
            Err(e) => return Err(e),
        }
        // A purge error must not lock the firm out of its drafts. The next pass tries again.
        if store.purge_expired().is_err() {
            eprintln!("draft: purge failed");
        }
        Ok(store)
    }

    fn check_state(dir: &Path) -> Result<(), Error> {
        // The first start creates every directory before the key.
        if dir.join("key").try_exists().map_err(|_| Error::Unavailable)? {
            if !STATE_DIRS.iter().all(|sub| dir.join(sub).is_dir()) {
                return Err(Error::StateIncomplete);
            }
        } else if any_state_file(dir)? {
            return Err(Error::KeyMissing);
        }
        Ok(())
    }

    #[cfg(feature = "test-faults")]
    pub fn set_fault(&self, step: Option<&'static str>) {
        if let Ok(mut fault) = self.fail_step.lock() {
            *fault = step;
        }
        let audit_step = match step {
            Some("audit_started") => Some("started"),
            Some("audit_committing") => Some("committing"),
            Some("audit_final") => Some("final"),
            other => other,
        };
        let _ = self.audit.set_fault(audit_step);
    }

    #[cfg(feature = "test-faults")]
    fn fault(&self, step: &str) -> bool {
        self.fail_step.lock().map(|f| *f == Some(step)).unwrap_or(false)
    }

    fn now(&self) -> DateTime<Utc> {
        (self.now)()
    }
    fn drafts_dir(&self) -> PathBuf {
        self.dir.join("drafts")
    }
    fn contents_dir(&self) -> PathBuf {
        self.dir.join("contents")
    }
    fn proceedings_dir(&self) -> PathBuf {
        self.dir.join("proceedings")
    }
    fn state_dir(&self) -> PathBuf {
        self.dir.join("state")
    }
    fn meta_path(&self, id: &Id) -> PathBuf {
        self.drafts_dir().join(format!("{id}.meta"))
    }
    fn proc_path(&self, id: &Id) -> PathBuf {
        self.proceedings_dir().join(format!("{id}.meta"))
    }
    fn aad_draft(id: &Id) -> Vec<u8> {
        format!("draft:{id}").into_bytes()
    }
    fn aad_proc(id: &Id) -> Vec<u8> {
        format!("proceeding:{id}").into_bytes()
    }
    fn aad_content(id: &Id, revision: u64) -> Vec<u8> {
        format!("content:{id}:{revision}").into_bytes()
    }

    /// All operations pass through this boundary: durable intent precedes a
    /// mutation; reads cannot release content without a durable outcome.
    fn audited<T>(
        &self,
        person: &Id,
        action: AuditAction,
        kind: AuditKind,
        record: &Id,
        write: bool,
        operation: impl FnOnce(&AuditEvent) -> Result<T, Error>,
    ) -> Result<T, Error> {
        self.audited_at(person, action, kind, record, (None, None), write, operation)
    }

    #[allow(clippy::too_many_arguments)]
    fn audited_at<T>(
        &self,
        person: &Id,
        action: AuditAction,
        kind: AuditKind,
        record: &Id,
        (revision, proceeding): (Option<u64>, Option<Id>),
        write: bool,
        operation: impl FnOnce(&AuditEvent) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let event = |result| AuditEvent { person: *person, at: self.now(), action, kind, record_id: *record, result, revision, proceeding };
        let log = if kind == AuditKind::Template { &self.template_audit } else { &self.audit };
        let started = event(AuditResult::Started);
        if write {
            log.append(&started)?;
        }
        let result = operation(&started);
        let outcome = result.as_ref().map(|_| AuditResult::Ok).unwrap_or_else(audit::audit_result);
        let appended = log.append(&event(outcome));
        if !write {
            appended?;
        }
        // A final append failure cannot turn a durable save into a failed save;
        // its durable Started event is the evidence of an interrupted outcome.
        result
    }

    // ---- low-level records ----
    fn write_content(&self, id: &Id, revision: u64, name: Id, values: &ContentValues, docx: &[u8], manual: bool) -> Result<ContentRef, Error> {
        let json = values_bytes(values)?;
        let mut payload = Vec::with_capacity(4 + json.len() + docx.len());
        payload.extend_from_slice(&(json.len() as u32).to_be_bytes());
        payload.extend_from_slice(&json);
        payload.extend_from_slice(docx);
        if payload.len() > crate::docx::MAX_DOCX_BYTES + MAX_VALUES_BYTES + 4 {
            return Err(Error::refused("content_too_large"));
        }
        #[cfg(feature = "test-faults")]
        if self.fault("content") {
            return Err(Error::Unavailable);
        }
        let mut file = format!("{id}-{revision}-{name}.content");
        // Never write over a file. Another name only means that a failed save cannot be proven.
        if !matches!(self.contents_dir().join(&file).try_exists(), Ok(false)) {
            file = format!("{id}-{revision}-{}.content", Id::new()?);
        }
        let sealed_bytes = self.cipher.seal(&payload, &Self::aad_content(id, revision)).map_err(|_| Error::Unavailable)?;
        sealed::atomic_write(&self.contents_dir(), &self.contents_dir().join(&file), &sealed_bytes).map_err(|_| Error::Unavailable)?;
        Ok(ContentRef { file, sha256: hex(&Sha256::digest(docx)), manual })
    }

    fn read_content(&self, id: &Id, revision: u64, content: &ContentRef) -> Result<(ContentValues, Vec<u8>), Error> {
        if !valid_content_ref(id, revision, content) {
            return Err(Error::Damaged);
        }
        let bytes = sealed::read_capped(&self.contents_dir().join(&content.file), crate::docx::MAX_DOCX_BYTES + MAX_VALUES_BYTES + 4096).map_err(
            |e| match e {
                sealed::StoreError::NotFound => Error::Damaged,
                sealed::StoreError::TooLarge => Error::Damaged,
                _ => Error::Unavailable,
            },
        )?;
        let plain = self.cipher.open(&bytes, &Self::aad_content(id, revision)).map_err(|_| Error::Damaged)?;
        if plain.len() < 4 {
            return Err(Error::Damaged);
        }
        let len = u32::from_be_bytes([plain[0], plain[1], plain[2], plain[3]]) as usize;
        if len > MAX_VALUES_BYTES || plain.len() < 4 + len {
            return Err(Error::Damaged);
        }
        let values: ContentValues = serde_json::from_slice(&plain[4..4 + len]).map_err(|_| Error::Damaged)?;
        let docx = plain[4 + len..].to_vec();
        if docx.len() > crate::docx::MAX_DOCX_BYTES || hex(&Sha256::digest(&docx)) != content.sha256 {
            return Err(Error::Damaged);
        }
        Ok((values, docx))
    }

    fn write_meta(&self, meta: &DraftMeta) -> Result<(), Error> {
        let json = meta_bytes(meta)?;
        let sealed_bytes = self.cipher.seal(&json, &Self::aad_draft(&meta.id)).map_err(|_| Error::Unavailable)?;
        #[cfg(feature = "test-faults")]
        if self.fault("meta") {
            return Err(Error::Unavailable);
        }
        #[cfg(feature = "test-faults")]
        if self.fault("meta_damaged") {
            let _ = std::fs::write(self.meta_path(&meta.id), b"damaged by the failed write");
            return Err(Error::Unavailable);
        }
        let result = sealed::atomic_write(&self.drafts_dir(), &self.meta_path(&meta.id), &sealed_bytes);
        #[cfg(feature = "test-faults")]
        if (self.fault("meta_unconfirmed") || self.fault("meta_unsynced")) && result.is_ok() {
            return Err(Error::Unavailable); // simulate: rename landed, sync failed
        }
        result.map_err(|_| Error::Unavailable)
    }

    fn read_meta(&self, id: &Id) -> Result<DraftMeta, Error> {
        let bytes = sealed::read_capped(&self.meta_path(id), MAX_META_BYTES + SEALED_OVERHEAD).map_err(|e| match e {
            sealed::StoreError::NotFound => Error::NotFound,
            sealed::StoreError::TooLarge => Error::Damaged,
            _ => Error::Unavailable,
        })?;
        let plain = self.cipher.open(&bytes, &Self::aad_draft(id)).map_err(|_| Error::Damaged)?;
        if plain.len() > MAX_META_BYTES {
            return Err(Error::Damaged);
        }
        let meta: DraftMeta = serde_json::from_slice(&plain).map_err(|_| Error::Damaged)?;
        if meta.id != *id
            || meta.versions.len() > MAX_VERSIONS
            || !valid_content_ref(id, meta.revision, &meta.current)
            || meta.versions.iter().any(|v| !valid_content_ref(id, v.revision, &v.content))
        {
            return Err(Error::Damaged);
        }
        Ok(meta)
    }

    fn write_proc(&self, meta: &ProceedingMeta) -> Result<(), Error> {
        let json = serde_json::to_vec(meta).map_err(|_| Error::Unavailable)?;
        check_proceeding_values(&meta.values)?;
        if json.len() > MAX_PROCEEDING_BYTES {
            return Err(Error::refused("meta_too_large"));
        }
        let sealed_bytes = self.cipher.seal(&json, &Self::aad_proc(&meta.id)).map_err(|_| Error::Unavailable)?;
        #[cfg(feature = "test-faults")]
        if self.fault("meta") {
            return Err(Error::Unavailable);
        }
        let result = sealed::atomic_write(&self.proceedings_dir(), &self.proc_path(&meta.id), &sealed_bytes);
        #[cfg(feature = "test-faults")]
        if self.fault("meta_unsynced") && result.is_ok() {
            return Err(Error::Unavailable); // simulate: rename landed, sync failed
        }
        result.map_err(|_| Error::Unavailable)
    }

    fn read_proc(&self, id: &Id) -> Result<ProceedingMeta, Error> {
        let bytes = sealed::read_capped(&self.proc_path(id), MAX_PROCEEDING_BYTES + SEALED_OVERHEAD).map_err(|e| match e {
            sealed::StoreError::NotFound => Error::NotFound,
            sealed::StoreError::TooLarge => Error::Damaged,
            _ => Error::Unavailable,
        })?;
        let plain = self.cipher.open(&bytes, &Self::aad_proc(id)).map_err(|_| Error::Damaged)?;
        if plain.len() > MAX_PROCEEDING_BYTES {
            return Err(Error::Damaged);
        }
        let meta: ProceedingMeta = serde_json::from_slice(&plain).map_err(|_| Error::Damaged)?;
        if meta.id != *id || check_proceeding_values(&meta.values).is_err() {
            return Err(Error::Damaged);
        }
        Ok(meta)
    }

    /// Commit a new meta after its content file exists. On meta-write
    /// failure, re-read: if the new revision is already on disk, retry the
    /// directory sync; success means saved, failure means Unconfirmed and
    /// both content files stay.
    fn commit_meta(&self, meta: &DraftMeta, expect_revision: u64) -> Result<(), Error> {
        match self.write_meta(meta) {
            Ok(()) => Ok(()),
            Err(e) => {
                if let Ok(on_disk) = self.read_meta(&meta.id)
                    && on_disk.revision == expect_revision
                    && serde_json::to_vec(&on_disk).ok() == serde_json::to_vec(meta).ok()
                {
                    #[cfg(feature = "test-faults")]
                    if self.fault("meta_unsynced") {
                        return Err(Error::Unconfirmed(meta.id));
                    }
                    if sealed::sync_dir(&self.drafts_dir()).is_ok() {
                        return Ok(());
                    }
                    return Err(Error::Unconfirmed(meta.id));
                }
                Err(e)
            }
        }
    }

    fn delete_content_file(&self, file: &str) {
        // Never delete a content file unless the meta on disk that lacks it is known
        // durable: after commit_meta Ok, or if a failed one left the previous meta.
        #[cfg(feature = "test-faults")]
        if self.fault("retire") {
            return;
        }
        let _ = std::fs::remove_file(self.contents_dir().join(file));
    }

    /// The link of a draft to a proceeding that exists. One that is deleted, or that cannot be
    /// read, gives none. A recovered proceeding gets its drafts back.
    fn linked(&self, meta: &DraftMeta) -> Option<LinkedProceeding> {
        let link = meta.proceeding?;
        let proceeding = self.read_proc(&link.id).ok().filter(|p| p.deleted_at.is_none())?;
        Some(LinkedProceeding { link, current: proceeding.revision })
    }

    /// A proceeding of this owner that a draft can use.
    fn live_proceeding(&self, id: &Id, owner: &Id) -> Result<ProceedingMeta, Error> {
        let proceeding = self.read_proc(id)?;
        if proceeding.owner != *owner || proceeding.deleted_at.is_some() { Err(Error::NotFound) } else { Ok(proceeding) }
    }

    fn summary(&self, meta: &DraftMeta) -> DraftSummary {
        DraftSummary {
            id: meta.id,
            owner: meta.owner,
            last_person: meta.last_person,
            created: meta.created,
            updated: meta.updated,
            revision: meta.revision,
            template_slug: meta.template_slug.clone(),
            template_version: meta.template_version,
            template_name: self.template_name(&meta.template_slug),
            version_count: meta.versions.len(),
            versions: meta.versions.iter().map(|v| v.revision).collect(),
            saved: meta.versions.iter().map(|v| v.saved).collect(),
            caption: meta.caption.clone(),
            incomplete: meta.incomplete,
            missing: meta.missing,
            proceeding: self.linked(meta),
            deleted_at: meta.deleted_at,
        }
    }

    pub fn create_proceeding(&mut self, owner: &Id, person: &Id, values: Values) -> Result<Id, Error> {
        let id = Id::new()?;
        self.audited(person, AuditAction::Create, AuditKind::Proceeding, &id, true, |_| {
            check_proceeding_values(&values)?;
            self.contract.check_proceeding(&values).map_err(|_| Error::refused("values"))?;
            let now = self.now();
            let meta = ProceedingMeta { id, owner: *owner, last_person: *person, created: now, updated: now, revision: 1, values, deleted_at: None };
            self.commit_proc(&meta)?;
            Ok(id)
        })
    }

    pub fn read_proceeding(&self, person: &Id, id: &Id) -> Result<ProceedingContent, Error> {
        self.audited(person, AuditAction::Read, AuditKind::Proceeding, id, false, |_| {
            let meta = self.read_proc(id)?;
            if meta.deleted_at.is_some() {
                return Err(Error::NotFound);
            }
            Ok(ProceedingContent { summary: proceeding_summary(&meta), values: meta.values })
        })
    }

    pub fn save_proceeding(&mut self, person: &Id, id: &Id, expected: u64, values: Values) -> Result<u64, Error> {
        self.audited(person, AuditAction::Save, AuditKind::Proceeding, id, true, |_| {
            let mut meta = self.read_proc(id)?;
            if meta.deleted_at.is_some() {
                return Err(Error::NotFound);
            }
            if meta.revision != expected {
                return Err(Error::Conflict);
            }
            check_proceeding_values(&values)?;
            self.contract.check_proceeding(&values).map_err(|_| Error::refused("values"))?;
            meta.revision = next_revision(meta.revision)?;
            meta.values = values;
            meta.last_person = *person;
            meta.updated = self.now().max(meta.updated);
            self.commit_proc(&meta)?;
            Ok(meta.revision)
        })
    }

    fn commit_proc(&self, meta: &ProceedingMeta) -> Result<(), Error> {
        if let Err(error) = self.write_proc(meta) {
            if let Ok(disk) = self.read_proc(&meta.id)
                && serde_json::to_vec(&disk).ok() == serde_json::to_vec(meta).ok()
            {
                #[cfg(feature = "test-faults")]
                if self.fault("meta_unsynced") {
                    return Err(Error::Unconfirmed(meta.id));
                }
                return sealed::sync_dir(&self.proceedings_dir()).map_err(|_| Error::Unconfirmed(meta.id));
            }
            return Err(error);
        }
        Ok(())
    }

    pub fn list_proceedings(&self, person: &Id, owner: &Id) -> Result<ListOutcome<ProceedingSummary>, Error> {
        self.audited(person, AuditAction::List, AuditKind::Proceeding, owner, false, |_| {
            let mut out = ListOutcome { entries: Vec::new(), damaged: Vec::new(), unavailable: Vec::new() };
            for id in record_ids(&self.proceedings_dir())? {
                match self.read_proc(&id) {
                    Ok(meta) if meta.owner == *owner => out.entries.push(proceeding_summary(&meta)),
                    Ok(_) => {}
                    Err(Error::Damaged) => out.damaged.push(id),
                    Err(_) => out.unavailable.push(id),
                }
            }
            out.entries.sort_by_key(|e| e.id);
            Ok(out)
        })
    }

    pub fn delete_proceeding(&mut self, person: &Id, id: &Id) -> Result<(), Error> {
        self.change_proceeding_deleted(person, id, true)
    }

    pub fn recover_proceeding(&mut self, person: &Id, id: &Id) -> Result<(), Error> {
        self.change_proceeding_deleted(person, id, false)
    }

    fn change_proceeding_deleted(&self, person: &Id, id: &Id, deleted: bool) -> Result<(), Error> {
        let action = if deleted { AuditAction::Delete } else { AuditAction::Recover };
        self.audited(person, action, AuditKind::Proceeding, id, true, |_| {
            let mut meta = self.read_proc(id)?;
            if meta.deleted_at.is_some() == deleted {
                return Err(Error::NotFound);
            }
            let now = self.now();
            if deleted {
                self.trusted_since(now)?;
            }
            meta.updated = now.max(meta.updated);
            meta.deleted_at = deleted.then_some(now);
            meta.last_person = *person;
            self.commit_proc(&meta)
        })
    }

    /// A new draft with a copy of the values of its proceeding, or without a proceeding.
    pub fn create_draft(
        &mut self,
        owner: &Id,
        person: &Id,
        proceeding_id: Option<&Id>,
        template_slug: &str,
        details: Values,
        kept: BTreeSet<String>,
    ) -> Result<Id, Error> {
        let id = Id::new()?;
        self.audited_at(person, AuditAction::Create, AuditKind::Draft, &id, (None, proceeding_id.copied()), true, |_| {
            let proceeding = proceeding_id.map(|id| self.live_proceeding(id, owner)).transpose()?;
            let link = proceeding.as_ref().map(|p| ProceedingLink { id: p.id, revision: p.revision });
            let values = ContentValues { proceeding: proceeding.map(|p| p.values).unwrap_or_default(), details, kept, sources: Vec::new() };
            values_bytes(&values)?;
            let built = self.build_document(template_slug, link.is_some(), &values)?;
            let docx = built.docx;
            check_docx(&docx)?;
            let now = self.now();
            let content = self.write_content(&id, 1, Id::new()?, &values, &docx, true)?;
            #[cfg(feature = "test-faults")]
            if self.fault("after_content") {
                return Err(Error::Unavailable);
            }
            let meta = DraftMeta {
                id,
                owner: *owner,
                last_person: *person,
                created: now,
                updated: now,
                revision: 1,
                template_slug: template_slug.to_owned(),
                template_version: built.version,
                layout: built.layout,
                current: content,
                versions: Vec::new(),
                caption: Caption::of(&values.proceeding),
                incomplete: built.missing != 0,
                missing: Some(built.missing),
                proceeding: link,
                deleted_at: None,
                unfinished: BTreeSet::new(),
            };
            self.commit_meta(&meta, 1)?;
            Ok(id)
        })
    }

    /// The file of a new document, from a released court template or a published firm template.
    fn build_document(&self, slug: &str, linked: bool, values: &ContentValues) -> Result<Built, Error> {
        if let Some(template) = slug.strip_prefix(FIRM_PREFIX) {
            // A firm template has its own fields only. It takes nothing from a proceeding.
            if linked || !values.kept.is_empty() {
                return Err(Error::refused("template"));
            }
            let (version, package) = self.offered_package(template)?;
            let filled = package.fill(&values.details).map_err(templates::fill_refused)?;
            return Ok(Built { version, layout: Default::default(), docx: filled.docx, missing: filled.missing.len() });
        }
        let doc = self.release.offered().find(|d| d.template.slug == slug).ok_or_else(|| Error::refused("template"))?;
        let resolved = resolve(&self.contract, doc, values)?;
        let docx = document::build(&Input { contract: &self.contract, document: doc, values: &resolved }).map_err(document_refused)?;
        Ok(Built { version: doc.template.version, layout: doc.layout.clone(), docx, missing: resolved.missing.len() })
    }

    pub fn read_draft(&self, person: &Id, id: &Id) -> Result<DraftContent, Error> {
        self.audited(person, AuditAction::Read, AuditKind::Draft, id, false, |_| {
            let meta = self.read_meta(id)?;
            if meta.deleted_at.is_some() {
                return Err(Error::NotFound);
            }
            let (values, docx) = self.read_content(id, meta.revision, &meta.current)?;
            Ok(DraftContent {
                summary: self.summary(&meta),
                proceeding: values.proceeding,
                details: values.details,
                kept: values.kept,
                sources: values.sources,
                docx,
            })
        })
    }

    pub fn list_drafts(&self, person: &Id, owner: &Id) -> Result<ListOutcome<DraftSummary>, Error> {
        self.audited(person, AuditAction::List, AuditKind::Draft, owner, false, |_| {
            let mut out = ListOutcome { entries: Vec::new(), damaged: Vec::new(), unavailable: Vec::new() };
            for id in record_ids(&self.drafts_dir())? {
                match self.read_meta(&id) {
                    Ok(meta) if meta.owner == *owner => out.entries.push(self.summary(&meta)),
                    Ok(_) => {}
                    Err(Error::Damaged) => out.damaged.push(id),
                    Err(_) => out.unavailable.push(id),
                }
            }
            out.entries.sort_by_key(|e| e.id);
            Ok(out)
        })
    }

    /// Editor saves change only the DOCX, including when its locks were edited.
    pub fn save_draft(&mut self, person: &Id, id: &Id, expected: u64, kind: SaveKind, docx: Vec<u8>) -> Result<u64, Error> {
        self.save_cited(person, id, expected, kind, docx, Vec::new()).map(|(revision, _)| revision)
    }

    /// A save with the sources of the citations that staff inserted. It gives the sources of the
    /// saved text.
    pub fn save_cited(
        &mut self,
        person: &Id,
        id: &Id,
        expected: u64,
        kind: SaveKind,
        docx: Vec<u8>,
        sources: Vec<Source>,
    ) -> Result<(u64, Vec<Source>), Error> {
        self.audited(person, AuditAction::Save, AuditKind::Draft, id, true, |started| {
            let links = check_links(&docx)?;
            let meta = self.read_meta(id)?;
            check_revision(&meta, expected)?;
            let (mut values, _) = self.read_content(id, meta.revision, &meta.current)?;
            values.sources = linked_sources(sources, values.sources, &links)?;
            let sources = values.sources.clone();
            let link = meta.proceeding;
            Ok((self.replace_content(started, meta, (values, link), &docx, kind == SaveKind::Manual, false)?, sources))
        })
    }

    /// The kept versions, newest first, and when each was saved. The caller has access to the draft.
    pub fn draft_versions(&self, id: &Id) -> Result<(Vec<u64>, Vec<Option<DateTime<Utc>>>), Error> {
        Ok(self.read_meta(id)?.versions.iter().map(|v| (v.revision, v.saved)).unzip())
    }

    /// The saved content that an export takes: the revision that the person sees, or a kept `version`.
    fn exported(&self, id: &Id, revision: u64, version: bool) -> Result<ContentRef, Error> {
        let meta = self.read_meta(id)?;
        if !version {
            check_revision(&meta, revision)?;
            return Ok(meta.current);
        }
        if meta.deleted_at.is_some() {
            return Err(Error::NotFound);
        }
        meta.versions.into_iter().find(|v| v.revision == revision).map(|v| v.content).ok_or(Error::NotFound)
    }

    /// The saved file for an export. [`Store::export_draft`] must record the result before the file
    /// leaves.
    pub fn export_file(&self, id: &Id, revision: u64, version: bool) -> Result<Vec<u8>, Error> {
        Ok(self.read_content(id, revision, &self.exported(id, revision, version)?)?.1)
    }

    /// Records an export of this revision and its result, and gives back the file.
    pub fn export_draft(
        &self,
        person: &Id,
        id: &Id,
        (revision, version): (u64, bool),
        action: AuditAction,
        file: Result<Vec<u8>, Error>,
    ) -> Result<Vec<u8>, Error> {
        self.audited_at(person, action, AuditKind::Draft, id, (Some(revision), None), false, |_| {
            self.exported(id, revision, version)?;
            file
        })
    }

    /// Saves the text of a tab that lost a conflict as a new draft of the same owner. `base` is the
    /// revision that the tab opened. Only Apply and Restore change the values, and both keep the
    /// revision before them, so the first kept revision from `base` on has the values of the text.
    pub fn copy_draft(&mut self, person: &Id, source: &Id, base: u64, docx: Vec<u8>, sources: Vec<Source>) -> Result<Id, Error> {
        let id = Id::new()?;
        self.audited(person, AuditAction::Create, AuditKind::Draft, &id, true, |_| {
            let links = check_links(&docx)?;
            let from = self.read_meta(source)?;
            if from.deleted_at.is_some() || base == 0 || base > from.revision {
                return Err(Error::NotFound);
            }
            let kept = from.versions.iter().filter(|v| v.revision >= base).min_by_key(|v| v.revision);
            let (revision, content, link) = kept.map_or((from.revision, &from.current, from.proceeding), |v| (v.revision, &v.content, v.proceeding));
            let (mut values, _) = self.read_content(source, revision, content)?;
            values.sources = linked_sources(sources, values.sources, &links)?;
            let now = self.now();
            let content = self.write_content(&id, 1, Id::new()?, &values, &docx, true)?;
            let missing = self.missing(&from.template_slug, from.template_version, &values);
            let meta = DraftMeta {
                id,
                last_person: *person,
                created: now,
                updated: now,
                revision: 1,
                current: content,
                versions: Vec::new(),
                caption: Caption::of(&values.proceeding),
                incomplete: missing != Some(0),
                missing,
                proceeding: link,
                deleted_at: None,
                unfinished: BTreeSet::new(),
                ..from
            };
            self.commit_meta(&meta, 1)?;
            Ok(id)
        })
    }

    pub fn read_version(&self, person: &Id, id: &Id, revision: u64) -> Result<VersionContent, Error> {
        self.audited(person, AuditAction::VersionRead, AuditKind::Draft, id, false, |_| {
            let meta = self.read_meta(id)?;
            if meta.deleted_at.is_some() {
                return Err(Error::NotFound);
            }
            let version = meta.versions.iter().find(|v| v.revision == revision).ok_or(Error::NotFound)?;
            let (values, docx) = self.read_content(id, version.revision, &version.content)?;
            Ok(VersionContent { revision, proceeding: values.proceeding, details: values.details, kept: values.kept, sources: values.sources, docx })
        })
    }

    /// Copies an old version (values, kept blocks and DOCX) into a new manual revision.
    pub fn restore_version(&mut self, person: &Id, id: &Id, expected: u64, revision: u64) -> Result<u64, Error> {
        self.audited(person, AuditAction::Restore, AuditKind::Draft, id, true, |started| {
            let meta = self.read_meta(id)?;
            check_revision(&meta, expected)?;
            let version = meta.versions.iter().find(|v| v.revision == revision).ok_or(Error::NotFound)?;
            let (values, docx) = self.read_content(id, version.revision, &version.content)?;
            // The link goes with the values, so the page can say that they are older than the proceeding.
            let link = version.proceeding;
            self.replace_content(started, meta, (values, link), &docx, true, true)
        })
    }

    /// First step of Apply: reads the inputs and records Started. [`crate::ApplyRunner::apply`] is
    /// the way to run a whole Apply; a caller that takes the steps alone must pass every job to
    /// [`Store::apply_finish`], because that records the final result.
    pub fn apply_prepare(&self, person: &Id, id: &Id, expected: u64, values: ContentValues, from: ValuesFrom) -> Result<ApplyJob, Error> {
        let started = AuditEvent {
            person: *person,
            at: self.now(),
            action: AuditAction::Apply,
            kind: AuditKind::Draft,
            record_id: *id,
            result: AuditResult::Started,
            revision: None,
            proceeding: from.link().map(|link| link.id),
        };
        self.audit.append(&started)?;
        let job = self.read_apply_job(&started, expected, values, from);
        if let Err(e) = &job {
            let _ = self.audit.append(&AuditEvent { at: self.now(), result: audit::audit_result(e), ..started });
        }
        job
    }

    fn read_apply_job(&self, started: &AuditEvent, expected: u64, mut values: ContentValues, from: ValuesFrom) -> Result<ApplyJob, Error> {
        let id = &started.record_id;
        let meta = self.read_meta(id)?;
        check_revision(&meta, expected)?;
        let (saved, docx) = self.read_content(id, meta.revision, &meta.current)?;
        match from {
            ValuesFrom::Request => {}
            ValuesFrom::Draft => values.proceeding.clone_from(&saved.proceeding),
            ValuesFrom::Proceeding(link) => values.proceeding = self.proceeding_at(&link, &meta.owner)?.values,
        }
        values_bytes(&values)?;
        let input = ApplyInput { template_slug: meta.template_slug, template_version: meta.template_version, layout: meta.layout, saved, values };
        Ok(ApplyJob { started: started.clone(), expected, link: from.link(), input, docx })
    }

    /// The proceeding, if this is its present revision.
    fn proceeding_at(&self, link: &ProceedingLink, owner: &Id) -> Result<ProceedingMeta, Error> {
        let proceeding = self.live_proceeding(&link.id, owner)?;
        if proceeding.revision == link.revision { Ok(proceeding) } else { Err(Error::Conflict) }
    }

    /// Staff saw a change of the proceeding and keep the values of the draft. This writes no
    /// content, so the revision of the draft stays.
    pub fn keep_values(&mut self, person: &Id, id: &Id, expected: u64, proceeding: &ProceedingLink) -> Result<(), Error> {
        self.audited_at(person, AuditAction::Save, AuditKind::Draft, id, (None, Some(proceeding.id)), true, |_| {
            let mut meta = self.read_meta(id)?;
            check_revision(&meta, expected)?;
            if meta.proceeding.is_none_or(|link| link.id != proceeding.id) {
                return Err(Error::Conflict);
            }
            self.proceeding_at(proceeding, &meta.owner)?;
            meta.proceeding = Some(*proceeding);
            meta.last_person = *person;
            meta.updated = self.now().max(meta.updated);
            self.commit_meta(&meta, expected)
        })
    }

    /// Last step of Apply: commits the rebuilt document if the draft is still the one that
    /// [`Store::apply_prepare`] read, and records the final result. The job keeps the Started
    /// event, because the name of the content file comes from it (see `failed_saves`).
    pub fn apply_finish(&mut self, job: ApplyJob, rebuilt: Result<Vec<u8>, Error>) -> Result<u64, Error> {
        let ApplyJob { started, expected, link, input, .. } = job;
        let result = rebuilt.and_then(|docx| {
            let mut values = input.values;
            values.sources = linked_sources(Vec::new(), input.saved.sources, &check_links(&docx)?)?;
            let meta = self.read_meta(&started.record_id)?;
            check_revision(&meta, expected)?;
            let link = link.or(meta.proceeding);
            self.replace_content(&started, meta, (values, link), &docx, true, true)
        });
        let outcome = result.as_ref().map(|_| AuditResult::Ok).unwrap_or_else(audit::audit_result);
        // As in `audited`: a final append failure does not turn a durable save into a failed one.
        let _ = self.audit.append(&AuditEvent { at: self.now(), result: outcome, ..started });
        result
    }

    /// How many required values are missing. None: the document cannot be checked, so it is not complete.
    fn missing(&self, slug: &str, version: u32, values: &ContentValues) -> Option<usize> {
        if let Some(template) = slug.strip_prefix(FIRM_PREFIX) {
            let package = self.recorded_package(template, version).ok()?;
            return package.manifest().text(&values.details).ok().map(|filled| filled.missing.len());
        }
        let resolved = self.release.document(slug, version).and_then(|doc| resolve(&self.contract, doc, values).ok())?;
        Some(resolved.missing.len())
    }

    fn replace_content(
        &self,
        started: &AuditEvent,
        mut meta: DraftMeta,
        (values, link): (ContentValues, Option<ProceedingLink>),
        docx: &[u8],
        manual: bool,
        keep_autosave: bool,
    ) -> Result<u64, Error> {
        let revision = next_revision(meta.revision)?;
        let content = self.write_content(&meta.id, revision, attempt_name(started)?, &values, docx, manual)?;
        #[cfg(feature = "test-faults")]
        if self.fault("after_content") {
            return Err(Error::Unavailable);
        }
        let old = std::mem::replace(&mut meta.current, content);
        let old_link = std::mem::replace(&mut meta.proceeding, link);
        let mut retire = Vec::new();
        if old.manual || keep_autosave {
            meta.versions.insert(0, VersionRef { revision: meta.revision, saved: Some(meta.updated), proceeding: old_link, content: old });
            while meta.versions.len() > MAX_VERSIONS {
                if let Some(version) = meta.versions.pop() {
                    retire.push(version.content.file);
                }
            }
        } else {
            retire.push(old.file);
        }
        let previous = std::mem::replace(&mut meta.revision, revision);
        meta.last_person = started.person;
        meta.caption = Caption::of(&values.proceeding);
        meta.missing = self.missing(&meta.template_slug, meta.template_version, &values);
        meta.incomplete = meta.missing != Some(0);
        meta.updated = self.now().max(meta.updated);
        // Enforce all caps before metadata writes; old references remain durable
        // until commit_meta succeeds, including an ambiguous directory sync.
        // The log shows that this content can be in a record, before it is.
        let committed =
            self.audit.append(&AuditEvent { result: AuditResult::Committing, ..started.clone() }).and_then(|()| self.commit_meta(&meta, revision));
        if let Err(error) = committed {
            if !matches!(error, Error::Unconfirmed(_)) && self.read_meta(&meta.id).is_ok_and(|disk| disk.revision == previous) {
                self.delete_content_file(&meta.current.file);
            }
            return Err(error);
        }
        for file in retire {
            self.delete_content_file(&file);
        }
        Ok(revision)
    }

    pub fn delete_draft(&mut self, person: &Id, id: &Id) -> Result<(), Error> {
        self.change_draft_deleted(person, id, true)
    }

    pub fn recover_draft(&mut self, person: &Id, id: &Id) -> Result<(), Error> {
        self.change_draft_deleted(person, id, false)
    }

    fn change_draft_deleted(&self, person: &Id, id: &Id, deleted: bool) -> Result<(), Error> {
        let action = if deleted { AuditAction::Delete } else { AuditAction::Recover };
        self.audited(person, action, AuditKind::Draft, id, true, |_| {
            let mut meta = self.read_meta(id)?;
            if meta.deleted_at.is_some() == deleted {
                return Err(Error::NotFound);
            }
            let now = self.now();
            if deleted {
                self.trusted_since(now)?;
            }
            meta.updated = now.max(meta.updated);
            meta.deleted_at = deleted.then_some(now);
            meta.last_person = *person;
            meta.unfinished = if deleted { self.failed_saves(&meta)? } else { BTreeSet::new() };
            if meta_bytes(&meta).is_err() {
                meta.unfinished.clear(); // too many names for the record: then it is not purged
            }
            self.commit_meta(&meta, meta.revision)
        })
    }

    /// The owner for the Auth check, also of a deleted record. This is no access: it reads
    /// no content and writes no audit event.
    pub fn owner_of(&self, kind: AuditKind, id: &Id) -> Result<Id, Error> {
        match kind {
            AuditKind::Draft => self.read_meta(id).map(|meta| meta.owner),
            AuditKind::Proceeding => self.read_proc(id).map(|meta| meta.owner),
            // A template belongs to the firm, not to one person.
            AuditKind::Template => Err(Error::NotFound),
        }
    }

    /// The content files of this draft with a higher revision than its record.
    fn newer_files(&self, meta: &DraftMeta) -> Result<BTreeSet<String>, Error> {
        let files = content_files(&self.contents_dir())?.into_iter().map(|(name, _)| name);
        Ok(files.filter(|name| content_owner(name).is_some_and(|(id, rev)| id == meta.id && rev > meta.revision)).collect())
    }

    /// The newer files, if the audit log proves for each of them that its save stopped before
    /// it could write a record. Else none: then a newer file can be the text of a real save.
    fn failed_saves(&self, meta: &DraftMeta) -> Result<BTreeSet<String>, Error> {
        let newer = self.newer_files(meta)?;
        if newer.is_empty() {
            return Ok(newer);
        }
        let Some(log) = self.audit.read_all().ok().filter(|log| log.damaged.is_empty()) else { return Ok(BTreeSet::new()) };
        let (mut started, mut committing) = (BTreeSet::new(), BTreeSet::new());
        for event in log.events.into_iter().filter(|e| e.kind == AuditKind::Draft && e.record_id == meta.id) {
            match event.result {
                AuditResult::Started => started.insert(attempt_name(&event)?),
                AuditResult::Committing => committing.insert(attempt_name(&AuditEvent { result: AuditResult::Started, ..event })?),
                _ => false,
            };
        }
        let failed = |file: &String| content_name(file).is_some_and(|(_, _, name)| started.contains(&name) && !committing.contains(&name));
        Ok(if newer.iter().all(failed) { newer } else { BTreeSet::new() })
    }

    pub fn purge_expired(&mut self) -> Result<(), Error> {
        self.audited(&Id::SYSTEM, AuditAction::Purge, AuditKind::Draft, &Id::SYSTEM, true, |_| self.purge_pass())
    }

    /// Since when the clock is known to be right. A delete also calls this: a wrong clock that is
    /// put right before the next pass would else leave no trace but a wrong delete time.
    fn trusted_since(&self, now: DateTime<Utc>) -> Result<DateTime<Utc>, Error> {
        let path = self.state_dir().join("purge");
        let previous = match audit::read_purge_state(&self.cipher, &path) {
            Ok(state) => state,
            Err(Error::Damaged) => None,
            Err(e) => return Err(e),
        };
        // After a jump, or with no known last pass, nothing shows that the clock is right.
        let state = previous
            .filter(|state| {
                now - state.last >= -Duration::minutes(CLOCK_STEP_BACK_MINUTES) && now - state.last <= Duration::days(PURGE_INTERVAL_DAYS)
            })
            .map_or(audit::PurgeState { last: now, trusted_since: now }, |state| audit::PurgeState { last: now.max(state.last), ..state });
        audit::write_purge_state(&self.cipher, &path, &state)?;
        Ok(state.trusted_since)
    }

    fn purge_pass(&self) -> Result<(), Error> {
        let now = self.now();
        let trusted_since = self.trusted_since(now)?;
        // A delete can have a wrong time if the clock was wrong then, so only trusted days count.
        let expired = |deleted_at: Option<DateTime<Utc>>| deleted_at.is_some_and(|d| now - d.max(trusted_since) >= Duration::days(RETENTION_DAYS));
        for id in record_ids(&self.drafts_dir())? {
            // An unreadable record is kept, and does not stop the others.
            let Ok(meta) = self.read_meta(&id) else { continue };
            if !expired(meta.deleted_at) {
                continue;
            }
            // Content that was saved after this record: the record is old, so its delete is in doubt.
            if self.newer_files(&meta)?.is_subset(&meta.unfinished) {
                self.audited(&Id::SYSTEM, AuditAction::Purge, AuditKind::Draft, &id, true, |_| self.purge_record(&id, &self.meta_path(&id), true))?;
            }
        }
        for id in record_ids(&self.proceedings_dir())? {
            // An unreadable record is kept, and does not stop the others.
            let Ok(meta) = self.read_proc(&id) else { continue };
            if expired(meta.deleted_at) {
                self.audited(&Id::SYSTEM, AuditAction::Purge, AuditKind::Proceeding, &id, true, |_| {
                    self.purge_record(&id, &self.proc_path(&id), false)
                })?;
            }
        }
        self.prune_templates(Some(trusted_since)).map(drop)
    }

    fn purge_record(&self, id: &Id, path: &Path, draft: bool) -> Result<(), Error> {
        let parent = path.parent().ok_or(Error::Unavailable)?;
        std::fs::remove_file(path).map_err(|_| Error::Unavailable)?;
        #[cfg(feature = "test-faults")]
        if self.fault("purge_meta_sync") {
            return Err(Error::Unavailable);
        }
        sealed::sync_dir(parent).map_err(|_| Error::Unavailable)?;
        if draft {
            for (name, path) in content_files(&self.contents_dir())? {
                if name.starts_with(&format!("{id}-")) {
                    #[cfg(feature = "test-faults")]
                    if self.fault("purge_content") {
                        return Err(Error::Unavailable);
                    }
                    std::fs::remove_file(path).map_err(|_| Error::Unavailable)?;
                }
            }
            sealed::sync_dir(&self.contents_dir()).map_err(|_| Error::Unavailable)?;
        }
        Ok(())
    }

    fn clean_orphans(&self) -> Result<(), Error> {
        // Read every record and directory entry before deleting anything.
        // One unreadable record prevents ALL cleanup, including temp files. Damaged
        // tells open to continue: that record gives its own error when it is read.
        let mut files = content_files(&self.contents_dir())?;
        let mut recorded = BTreeSet::new();
        check_record_names(&self.drafts_dir())?;
        check_record_names(&self.proceedings_dir())?;
        for id in record_ids(&self.drafts_dir())? {
            self.read_meta(&id).map_err(|_| Error::Damaged)?;
            recorded.insert(id);
        }
        for id in record_ids(&self.proceedings_dir())? {
            self.read_proc(&id).map_err(|_| Error::Damaged)?;
        }
        // A record can be older than the contents, so it never shows that a file is not needed.
        files.retain(|(name, _)| content_owner(name).is_some_and(|(id, _)| !recorded.contains(&id)));
        if !files.is_empty() {
            let gone = self.drafts_known_gone()?;
            files.retain(|(name, _)| content_owner(name).is_some_and(|(id, _)| gone.contains(&id)));
        }
        // Confirm the metadata that lacks an orphan is durable even after a
        // previous process returned Unconfirmed or failed during purge.
        for dir in [self.drafts_dir(), self.proceedings_dir()] {
            sealed::sync_dir(&dir).map_err(|_| Error::Unavailable)?;
        }
        let templates = self.dir.join("templates");
        for dir in [&self.dir, &self.drafts_dir(), &self.contents_dir(), &self.proceedings_dir(), &self.audit_dir(), &self.state_dir(), &templates] {
            // Preflight all directory entries before remove_leftovers can delete.
            for entry in std::fs::read_dir(dir).map_err(|_| Error::Unavailable)? {
                entry.map_err(|_| Error::Unavailable)?;
            }
        }
        for dir in [&self.dir, &self.drafts_dir(), &self.contents_dir(), &self.proceedings_dir(), &self.audit_dir(), &self.state_dir(), &templates] {
            sealed::remove_leftovers(dir, ".tmp-").map_err(|_| Error::Unavailable)?;
        }
        for (_, path) in files {
            std::fs::remove_file(path).map_err(|_| Error::Unavailable)?;
        }
        sealed::sync_dir(&self.contents_dir()).map_err(|_| Error::Unavailable)
    }

    /// Drafts whose last audited state is a purge, or a create with a final failure.
    fn drafts_known_gone(&self) -> Result<BTreeSet<Id>, Error> {
        let log = self.audit.read_all()?;
        let mut gone = BTreeSet::new();
        // A lost event could be the one that shows that the draft exists.
        if !log.damaged.is_empty() {
            return Ok(gone);
        }
        for event in log.events.iter().filter(|e| e.kind == AuditKind::Draft) {
            match (event.action, event.result) {
                (AuditAction::Purge, _) | (AuditAction::Create, AuditResult::Refused | AuditResult::NotFound | AuditResult::Unavailable) => {
                    gone.insert(event.record_id);
                }
                // Started alone can be a create or a save whose final event was not written.
                (_, AuditResult::Started | AuditResult::Committing | AuditResult::Ok | AuditResult::Unconfirmed) => {
                    gone.remove(&event.record_id);
                }
                _ => {}
            }
        }
        Ok(gone)
    }

    fn audit_dir(&self) -> PathBuf {
        self.dir.join("audit")
    }
    pub fn release(&self) -> &Release {
        &self.release
    }
    pub fn audit_log(&self) -> Result<audit::AuditLog, Error> {
        self.audit.read_all()
    }
}

// AEAD framing is version(1) + nonce(12) + tag(16), outside plaintext caps.
const SEALED_OVERHEAD: usize = 29;
const MAX_PROCEEDING_BYTES: usize = MAX_VALUES_BYTES + MAX_META_BYTES;

fn check_proceeding_values(values: &Values) -> Result<(), Error> {
    let json = serde_json::to_vec(values).map_err(|_| Error::Unavailable)?;
    if json.len() > MAX_VALUES_BYTES {
        return Err(Error::refused("values_too_large"));
    }
    Ok(())
}
fn check_revision(meta: &DraftMeta, expected: u64) -> Result<(), Error> {
    if meta.deleted_at.is_some() {
        return Err(Error::NotFound);
    }
    if meta.revision != expected {
        return Err(Error::Conflict);
    }
    Ok(())
}
fn next_revision(revision: u64) -> Result<u64, Error> {
    revision.checked_add(1).ok_or(Error::Damaged)
}
/// Recorded layout wins over the current release entry. A template or
/// layout version the release lacks is a distinct Refused code.
pub(crate) fn recorded_document(contract: &Contract, release: &Release, input: &ApplyInput) -> Result<Document, Error> {
    let Some(entry) = release.document(&input.template_slug, input.template_version) else {
        return Err(Error::refused("template_version"));
    };
    for (part, version) in &input.layout {
        if contract.part(part).is_none_or(|p| p.version(*version).is_none()) {
            return Err(Error::refused("layout_version"));
        }
    }
    if !input.layout.keys().eq(entry.layout.keys()) {
        return Err(Error::refused("layout_version"));
    }
    Ok(Document { template: entry.template.clone(), layout: input.layout.clone(), offered: entry.offered, approval: entry.approval.clone() })
}
pub(crate) fn resolve(contract: &Contract, doc: &Document, values: &ContentValues) -> Result<Resolved, Error> {
    contract.resolve(&doc.template, &values.proceeding, &values.details, &values.kept).map_err(|_| Error::refused("values"))
}
pub(crate) fn document_refused(r: document::Refused) -> Error {
    Error::refused_at(r.code, r.at)
}
fn proceeding_summary(meta: &ProceedingMeta) -> ProceedingSummary {
    ProceedingSummary {
        caption: Caption::of(&meta.values),
        proceeding_type: meta.values.get("proceeding_type").and_then(|v| v.as_str()).map(str::to_owned),
        id: meta.id,
        owner: meta.owner,
        last_person: meta.last_person,
        created: meta.created,
        updated: meta.updated,
        revision: meta.revision,
        deleted_at: meta.deleted_at,
    }
}
fn any_state_file(dir: &Path) -> Result<bool, Error> {
    for sub in STATE_DIRS.into_iter().chain(TEMPLATE_DIRS) {
        let entries = match std::fs::read_dir(dir.join(sub)) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err(Error::Unavailable),
        };
        for entry in entries {
            let entry = entry.map_err(|_| Error::Unavailable)?;
            if entry.file_type().map_err(|_| Error::Unavailable)?.is_file() {
                return Ok(true);
            }
        }
    }
    Ok(false)
}
fn record_ids(dir: &Path) -> Result<Vec<Id>, Error> {
    let mut ids = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|_| Error::Unavailable)? {
        let entry = entry.map_err(|_| Error::Unavailable)?;
        if let Some(name) = entry.file_name().to_str().and_then(|n| n.strip_suffix(".meta"))
            && let Ok(id) = Id::parse(name)
        {
            ids.push(id);
        }
    }
    ids.sort();
    Ok(ids)
}
/// A record under a name that is not an id cannot be read, so what it refers to is unknown.
fn check_record_names(dir: &Path) -> Result<(), Error> {
    for entry in std::fs::read_dir(dir).map_err(|_| Error::Unavailable)? {
        let path = entry.map_err(|_| Error::Unavailable)?.path();
        let named = path.file_stem().and_then(|n| n.to_str()).is_some_and(|n| Id::parse(n).is_ok());
        if path.extension().is_some_and(|e| e == "meta") && !named {
            return Err(Error::Damaged);
        }
    }
    Ok(())
}
/// The name of the content file of one attempt to save. The time in its Started event makes it unique.
fn attempt_name(started: &AuditEvent) -> Result<Id, Error> {
    let json = serde_json::to_vec(started).map_err(|_| Error::Unavailable)?;
    Id::parse(&hex(&Sha256::digest(json)[..16]))
}
/// The draft, the revision and the attempt in the name of a content file. None for any other name.
fn content_name(file: &str) -> Option<(Id, u64, Id)> {
    let mut parts = file.strip_suffix(".content")?.split('-');
    let (Some(id), Some(rev), Some(name), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else { return None };
    let revision = rev.parse::<u64>().ok().filter(|v| *v > 0 && v.to_string() == rev)?;
    Some((Id::parse(id).ok()?, revision, Id::parse(name).ok()?))
}
fn content_owner(file: &str) -> Option<(Id, u64)> {
    content_name(file).map(|(id, revision, _)| (id, revision))
}
fn valid_content_ref(id: &Id, revision: u64, content: &ContentRef) -> bool {
    content_owner(&content.file) == Some((*id, revision))
}
fn content_files(dir: &Path) -> Result<Vec<(String, PathBuf)>, Error> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|_| Error::Unavailable)? {
        let entry = entry.map_err(|_| Error::Unavailable)?;
        if let Some(name) = entry.file_name().to_str()
            && content_owner(name).is_some()
        {
            files.push((name.to_owned(), entry.path()));
        }
    }
    Ok(files)
}
pub(crate) fn embedded_release() -> Result<Release, Error> {
    Contract::load().and_then(|contract| Release::embedded(&contract)).map_err(|_| Error::Unavailable)
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
