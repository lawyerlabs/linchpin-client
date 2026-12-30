//! Firm templates. A template is a signed package of one firm, in two sealed files: the package
//! as it was imported, and a record that says who imported and published it. The package is
//! written first and never changes.
//!
//! The record holds the keys that were trusted at import, so a later change of the keys does not
//! stop a published template.

use std::collections::BTreeSet;

use chrono::{DateTime, Duration, Utc};
use linchpin_draft_contract::Values;
use linchpin_draft_contract::firm::{MAX_DOCX_BYTES, MAX_MANIFEST_BYTES, Manifest, TrustedKey};
use linchpin_draft_document::firm::{FillError, FilledDocument, Package, Section};
use linchpin_sealed_store as sealed;
use serde::{Deserialize, Serialize};

use super::{SEALED_OVERHEAD, Store, check_revision, record_ids};
use crate::audit::{AuditAction, AuditKind};
use crate::docx::{check_docx, check_links};
use crate::error::Error;
use crate::ids::Id;
use crate::records::{ContentValues, ListOutcome, linked_sources, values_bytes};

/// The template slug of a document that staff made from a firm template is this and the ID.
pub const FIRM_PREFIX: &str = "firm-";
const MAX_TEMPLATES: usize = 200;
const MAX_RECORD_BYTES: usize = 16 * 1024;
/// The three files and their lengths.
const MAX_PACKAGE_BYTES: usize = MAX_DOCX_BYTES + MAX_MANIFEST_BYTES + 8 * 1024;

#[derive(Serialize, Deserialize)]
struct Key {
    id: String,
    key: [u8; 32],
}

#[derive(Serialize, Deserialize)]
struct Record {
    id: Id,
    name: String,
    keys: Vec<Key>,
    imported_by: Id,
    imported_at: DateTime<Utc>,
    published_by: Option<Id>,
    published_at: Option<DateTime<Utc>>,
    #[serde(default)]
    version: Option<u32>,
    #[serde(default)]
    replaces: Option<Id>,
    #[serde(default)]
    withdrawn_at: Option<DateTime<Utc>>,
    #[serde(default)]
    deleted_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    assistant_revision: Option<(u64, bool)>,
}

/// The files of a package, as LawyerLabs sent them.
pub struct PackageFiles {
    pub manifest: Vec<u8>,
    pub signature: Vec<u8>,
    pub docx: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct TemplateSummary {
    pub id: Id,
    pub name: String,
    pub imported_at: DateTime<Utc>,
    /// None while it waits for a publisher.
    pub published_at: Option<DateTime<Utc>>,
    pub version: Option<u32>,
    pub withdrawn_at: Option<DateTime<Utc>>,
    pub can_replace: bool,
}

impl Record {
    fn version(&self) -> Option<u32> {
        self.published_at.map(|_| self.version.unwrap_or(1))
    }

    fn offered(&self) -> bool {
        self.published_at.is_some() && self.withdrawn_at.is_none() && self.deleted_at.is_none()
    }

    fn summary(&self, can_replace: bool) -> TemplateSummary {
        TemplateSummary {
            id: self.id,
            name: self.name.clone(),
            imported_at: self.imported_at,
            published_at: self.published_at,
            version: self.version(),
            withdrawn_at: self.withdrawn_at,
            can_replace,
        }
    }
}

impl Store {
    pub fn import_template(&mut self, person: &Id, files: &PackageFiles, keys: &[TrustedKey]) -> Result<Id, Error> {
        self.import_template_at(person, Id::new()?, None, files, keys)
    }

    /// A retry after receipt cleanup can recover the same local result.
    pub(crate) fn assistant_receipt(&self, person: &Id, id: &Id, revision: (u64, bool)) -> Result<bool, Error> {
        match self.read_record(id) {
            Ok(record) if record.deleted_at.is_none() && record.imported_by == *person && record.assistant_revision == Some(revision) => Ok(true),
            Ok(_) => Err(Error::Conflict),
            Err(Error::NotFound) => Ok(false),
            Err(error) => Err(error),
        }
    }

    pub(crate) fn import_template_at(
        &mut self,
        person: &Id,
        id: Id,
        assistant_revision: Option<(u64, bool)>,
        files: &PackageFiles,
        keys: &[TrustedKey],
    ) -> Result<Id, Error> {
        if let Some(revision) = assistant_revision
            && self.assistant_receipt(person, &id, revision)?
        {
            return Ok(id);
        }
        self.audited(person, AuditAction::Create, AuditKind::Template, &id, true, |_| {
            if keys.is_empty() {
                return Err(Error::refused("no_trusted_key"));
            }
            let package = Package::open(&files.manifest, &files.signature, &files.docx, keys).map_err(package_refused)?;
            check_docx(&files.docx)?;
            // What a Word download does, so a file that it cannot open stops here.
            linchpin_draft_document::without_prompts(&files.docx).map_err(|e| Error::refused_at(e.code, e.at))?;
            let occupied = self.prune_templates(None)?;
            if occupied >= MAX_TEMPLATES {
                return Err(Error::refused("too_many_templates"));
            }
            self.write_sealed(&self.package_path(&id), &pack(files)?, &aad_package(&id))?;
            let record = Record {
                id,
                name: package.manifest().name.clone(),
                keys: keys.iter().map(|k| Key { id: k.id.clone(), key: k.key }).collect(),
                imported_by: *person,
                imported_at: self.now(),
                published_by: None,
                published_at: None,
                version: None,
                replaces: None,
                withdrawn_at: None,
                deleted_at: None,
                assistant_revision,
            };
            self.write_record(&record)?;
            Ok(id)
        })
    }

    /// Checks the signature again, with the keys that are trusted now.
    pub fn publish_template(&mut self, person: &Id, id: &Id, replaces: Option<Id>, keys: &[TrustedKey]) -> Result<(), Error> {
        let mut record = self.read_record(id)?;
        if record.deleted_at.is_some() {
            return Err(Error::NotFound);
        }
        if record.published_at.is_some() {
            return Err(Error::Conflict);
        }
        let version = match replaces {
            Some(previous) => {
                let parent = self.read_record(&previous)?;
                if parent.deleted_at.is_some() {
                    return Err(Error::NotFound);
                }
                let version = parent.version().ok_or(Error::Conflict)?;
                if self.replacement_parents()?.contains(&previous) {
                    return Err(Error::Conflict);
                }
                version.checked_add(1).ok_or(Error::Conflict)?
            }
            None => 1,
        };
        self.audited_at(person, AuditAction::Publish, AuditKind::Template, id, (Some(version.into()), None), true, |_| {
            if keys.is_empty() {
                return Err(Error::refused("no_trusted_key"));
            }
            let files = self.read_package(id)?;
            // The immutable package passed the document checks at import.
            Manifest::read(&files.manifest, &files.signature, &files.docx, keys).map_err(package_refused)?;
            record.published_by = Some(*person);
            record.published_at = Some(self.now());
            record.version = Some(version);
            record.replaces = replaces;
            self.write_record(&record)
        })
    }

    /// Lifecycle changes keep the sealed record and package for existing documents.
    pub fn remove_template(&mut self, person: &Id, id: &Id, delete: bool) -> Result<(), Error> {
        let mut record = self.read_record(id)?;
        let action = if delete { AuditAction::Delete } else { AuditAction::Withdraw };
        self.audited_at(person, action, AuditKind::Template, id, (record.version().map(u64::from), None), true, |_| {
            if record.deleted_at.is_some() {
                return if delete { Ok(()) } else { Err(Error::NotFound) };
            }
            if delete {
                if record.offered() {
                    return Err(Error::Conflict);
                }
                let now = self.now();
                if record.assistant_revision.is_some() {
                    self.trusted_since(now)?;
                }
                record.deleted_at = Some(now);
            } else {
                if record.published_at.is_none() {
                    return Err(Error::Conflict);
                }
                if record.withdrawn_at.is_some() {
                    return Ok(());
                }
                record.withdrawn_at = Some(self.now());
            }
            self.write_record(&record)
        })?;
        if delete && self.prune_templates(None).is_err() {
            // The row is durably deleted. The scheduled purge can retry reclamation.
            eprintln!("draft: template purge failed");
        }
        Ok(())
    }

    /// Keep packages reachable from any draft, including recoverable drafts. Keep the
    /// minimum tombstones needed for visible predecessors and pending Assistant receipts.
    pub(super) fn prune_templates(&self, trusted_since: Option<DateTime<Utc>>) -> Result<usize, Error> {
        let dir = self.templates_dir();
        super::check_record_names(&dir)?;
        let ids = record_ids(&dir)?;
        let records = ids.iter().map(|id| self.read_record(id)).collect::<Result<Vec<_>, _>>()?;
        let visible: BTreeSet<_> = records.iter().filter(|record| record.deleted_at.is_none()).map(|record| record.id).collect();
        let deleted_published: BTreeSet<_> =
            records.iter().filter(|record| record.deleted_at.is_some() && record.version().is_some()).map(|record| record.id).collect();
        let mut referenced = BTreeSet::new();
        if !deleted_published.is_empty() {
            let draft_dir = self.drafts_dir();
            super::check_record_names(&draft_dir)?;
            for id in record_ids(&draft_dir)? {
                let meta = self.read_meta(&id)?;
                if let Some(template) = meta.template_slug.strip_prefix(FIRM_PREFIX) {
                    let template = Id::parse(template).map_err(|_| Error::Damaged)?;
                    if deleted_published.contains(&template) {
                        referenced.insert(template);
                    }
                }
            }
        }

        let mut changed = false;
        let now = self.now();
        for record in records {
            let Some(deleted_at) = record.deleted_at else { continue };
            if referenced.contains(&record.id) {
                continue;
            }
            changed |= remove_if_present(&self.package_path(&record.id))?;
            let lineage = record.replaces.is_some_and(|parent| visible.contains(&parent));
            // An unconfirmed receipt can be retried until the hosted conversion expires.
            let receipt = record.assistant_revision.is_some() && !trusted_since.is_some_and(|since| now - deleted_at.max(since) >= Duration::days(1));
            if !lineage && !receipt {
                changed |= remove_if_present(&self.record_path(&record.id))?;
            }
        }
        // A failed import can leave a package behind before writing its record.
        for entry in std::fs::read_dir(&dir).map_err(|_| Error::Unavailable)? {
            let entry = entry.map_err(|_| Error::Unavailable)?;
            if let Some(id) = entry.file_name().to_str().and_then(|name| name.strip_suffix(".package")).and_then(|id| Id::parse(id).ok())
                && ids.binary_search(&id).is_err()
            {
                changed |= remove_if_present(&entry.path())?;
            }
        }
        if changed {
            sealed::sync_dir(&dir).map_err(|_| Error::Unavailable)?;
        }
        Ok(visible.len())
    }

    fn replacement_parents(&self) -> Result<BTreeSet<Id>, Error> {
        let mut parents = BTreeSet::new();
        for id in record_ids(&self.templates_dir())? {
            parents.extend(self.read_record(&id)?.replaces);
        }
        Ok(parents)
    }

    /// Publishers can also see pending and withdrawn versions.
    pub fn list_templates(&self, person: &Id, publisher: bool) -> Result<ListOutcome<TemplateSummary>, Error> {
        self.audited(person, AuditAction::List, AuditKind::Template, person, false, |_| {
            let mut out = ListOutcome { entries: Vec::new(), damaged: Vec::new(), unavailable: Vec::new() };
            let mut records = Vec::new();
            let mut parents = BTreeSet::new();
            for id in record_ids(&self.templates_dir())? {
                match self.read_record(&id) {
                    Ok(record) => {
                        parents.extend(record.replaces);
                        if record.deleted_at.is_none() && (publisher || record.offered()) {
                            records.push(record);
                        }
                    }
                    Err(Error::Damaged) => out.damaged.push(id),
                    Err(_) => out.unavailable.push(id),
                }
            }
            let can_replace = publisher && out.damaged.is_empty() && out.unavailable.is_empty();
            out.entries = records
                .into_iter()
                .map(|record| record.summary(can_replace && record.version().is_some() && !parents.contains(&record.id)))
                .collect();
            out.entries.sort_by(|a, b| a.name.cmp(&b.name).then(a.imported_at.cmp(&b.imported_at)));
            Ok(out)
        })
    }

    /// The template with its manifest and Word file, for a person who reads it.
    pub fn read_template(&self, person: &Id, id: &Id, publisher: bool) -> Result<(TemplateSummary, PackageFiles), Error> {
        let record = self.read_record(id)?;
        self.audited_at(person, AuditAction::Read, AuditKind::Template, id, (record.version().map(u64::from), None), false, |_| {
            if record.deleted_at.is_some() || (!publisher && !record.offered()) {
                return Err(Error::NotFound);
            }
            let can_replace = publisher && record.version().is_some() && self.replacement_parents().is_ok_and(|parents| !parents.contains(id));
            Ok((record.summary(can_replace), self.read_package(id)?))
        })
    }

    /// The text of a template that the person can read. Call [`Store::read_template`] first.
    pub(crate) fn template_outline(&self, id: &Id) -> Result<Vec<Section>, Error> {
        self.package(id, &self.read_record(id)?)?.outline().map_err(package_refused)
    }

    pub(super) fn template_name(&self, slug: &str) -> Option<String> {
        let id = Id::parse(slug.strip_prefix(FIRM_PREFIX)?).ok()?;
        self.read_record(&id).ok().map(|record| record.name)
    }

    /// An available version for document creation.
    pub(super) fn offered_package(&self, id: &str) -> Result<(u32, Package), Error> {
        let id = Id::parse(id)?;
        let record = self.read_record(&id)?;
        if !record.offered() {
            return Err(Error::NotFound);
        }
        Ok((record.version().ok_or(Error::Damaged)?, self.package(&id, &record)?))
    }

    fn recorded_template(&self, id: &str, version: u32) -> Result<(Id, Record), Error> {
        let id = Id::parse(id)?;
        let record = self.read_record(&id)?;
        if record.version() != Some(version) {
            return Err(Error::Damaged);
        }
        Ok((id, record))
    }

    pub(super) fn recorded_package(&self, id: &str, version: u32) -> Result<Package, Error> {
        let (id, record) = self.recorded_template(id, version)?;
        self.package(&id, &record)
    }

    /// Field metadata for an already-authorized document, including withdrawn and deleted versions.
    pub(crate) fn document_template(&self, slug: &str, version: u32) -> Result<Option<serde_json::Value>, Error> {
        let Some(id) = slug.strip_prefix(FIRM_PREFIX) else { return Ok(None) };
        let (id, record) = self.recorded_template(id, version)?;
        let files = self.read_package(&id)?;
        let manifest: serde_json::Value = serde_json::from_slice(&files.manifest).map_err(|_| Error::Damaged)?;
        Ok(Some(serde_json::json!({"id": id, "name": record.name, "version": version, "groups": manifest["groups"]})))
    }

    fn package(&self, id: &Id, record: &Record) -> Result<Package, Error> {
        let keys: Vec<TrustedKey> = record.keys.iter().map(|k| TrustedKey { id: k.id.clone(), key: k.key }).collect();
        let files = self.read_package(id)?;
        Package::open(&files.manifest, &files.signature, &files.docx, &keys).map_err(|_| Error::Damaged)
    }

    /// True if this document was made from a firm template.
    pub fn from_firm_template(&self, id: &Id) -> Result<bool, Error> {
        Ok(self.read_meta(id)?.template_slug.starts_with(FIRM_PREFIX))
    }

    /// Apply for a document of a firm template: fills the places of the file that staff edited.
    /// Gives the new revision, and the fields that have no place any more.
    /// Without `replace_edited`, nothing changes if a fill would replace text that staff typed in a field.
    pub fn apply_firm(&mut self, person: &Id, id: &Id, expected: u64, details: Values, replace_edited: bool) -> Result<(u64, Vec<String>), Error> {
        self.audited(person, AuditAction::Apply, AuditKind::Draft, id, true, |started| {
            let meta = self.read_meta(id)?;
            check_revision(&meta, expected)?;
            let template = meta.template_slug.strip_prefix(FIRM_PREFIX).ok_or_else(|| Error::refused("template"))?;
            let package = self.recorded_package(template, meta.template_version)?;
            let (saved, docx) = self.read_content(id, meta.revision, &meta.current)?;
            let FilledDocument { docx, absent, edited, .. } = package.refill(&docx, &saved.details, &details).map_err(fill_refused)?;
            if !replace_edited && !edited.is_empty() {
                return Err(Error::refused_at("edited_fields", edited.join(",")));
            }
            let sources = linked_sources(Vec::new(), saved.sources, &check_links(&docx)?)?;
            let values = ContentValues { details, sources, ..ContentValues::default() };
            values_bytes(&values)?;
            let revision = self.replace_content(started, meta, (values, None), &docx, true, true)?;
            Ok((revision, absent))
        })
    }

    fn templates_dir(&self) -> std::path::PathBuf {
        self.dir.join("templates")
    }
    fn package_path(&self, id: &Id) -> std::path::PathBuf {
        self.templates_dir().join(format!("{id}.package"))
    }
    fn record_path(&self, id: &Id) -> std::path::PathBuf {
        self.templates_dir().join(format!("{id}.meta"))
    }

    fn write_sealed(&self, path: &std::path::Path, plain: &[u8], aad: &[u8]) -> Result<(), Error> {
        let sealed_bytes = self.cipher.seal(plain, aad).map_err(|_| Error::Unavailable)?;
        sealed::atomic_write(&self.templates_dir(), path, &sealed_bytes).map_err(|_| Error::Unavailable)
    }

    fn read_sealed(&self, path: &std::path::Path, limit: usize, aad: &[u8]) -> Result<Vec<u8>, Error> {
        let bytes = sealed::read_capped(path, limit + SEALED_OVERHEAD).map_err(|e| match e {
            sealed::StoreError::NotFound => Error::NotFound,
            sealed::StoreError::TooLarge => Error::Damaged,
            _ => Error::Unavailable,
        })?;
        self.cipher.open(&bytes, aad).map(|plain| plain.to_vec()).map_err(|_| Error::Damaged)
    }

    fn write_record(&self, record: &Record) -> Result<(), Error> {
        let json = serde_json::to_vec(record).map_err(|_| Error::Unavailable)?;
        if json.len() > MAX_RECORD_BYTES {
            return Err(Error::refused("meta_too_large"));
        }
        self.write_sealed(&self.record_path(&record.id), &json, &aad_record(&record.id))
    }

    fn read_record(&self, id: &Id) -> Result<Record, Error> {
        let plain = self.read_sealed(&self.record_path(id), MAX_RECORD_BYTES, &aad_record(id))?;
        let record: Record = serde_json::from_slice(&plain).map_err(|_| Error::Damaged)?;
        if record.id == *id { Ok(record) } else { Err(Error::Damaged) }
    }

    fn read_package(&self, id: &Id) -> Result<PackageFiles, Error> {
        // A record without its package is damage, not an unknown ID.
        let plain = self.read_sealed(&self.package_path(id), MAX_PACKAGE_BYTES, &aad_package(id)).map_err(|e| match e {
            Error::NotFound => Error::Damaged,
            e => e,
        })?;
        unpack(&plain).ok_or(Error::Damaged)
    }
}

fn remove_if_present(path: &std::path::Path) -> Result<bool, Error> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(Error::Unavailable),
    }
}

fn aad_record(id: &Id) -> Vec<u8> {
    format!("template:{id}").into_bytes()
}
fn aad_package(id: &Id) -> Vec<u8> {
    format!("template-package:{id}").into_bytes()
}

/// The manifest and the signature, each after its length, and then the Word file.
fn pack(files: &PackageFiles) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    for part in [&files.manifest, &files.signature] {
        out.extend_from_slice(&u32::try_from(part.len()).map_err(|_| Error::refused("too_large"))?.to_be_bytes());
        out.extend_from_slice(part);
    }
    out.extend_from_slice(&files.docx);
    Ok(out)
}

fn unpack(mut plain: &[u8]) -> Option<PackageFiles> {
    let mut part = || {
        let (length, rest) = plain.split_first_chunk::<4>()?;
        let (part, rest) = rest.split_at_checked(u32::from_be_bytes(*length) as usize)?;
        plain = rest;
        Some(part.to_vec())
    };
    let (manifest, signature) = (part()?, part()?);
    Some(PackageFiles { manifest, signature, docx: plain.to_vec() })
}

fn package_refused(refused: linchpin_draft_contract::Refused) -> Error {
    Error::refused_at(refused.code, refused.at)
}

pub(super) fn fill_refused(error: FillError) -> Error {
    match error {
        FillError::Values(_) => Error::refused("values"),
        FillError::Document(refused) => package_refused(refused),
    }
}
