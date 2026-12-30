//! Firm templates. A template is a signed package of one firm, in two sealed files: the package
//! as it was imported, and a record that says who imported and published it. The package is
//! written first and never changes.
//!
//! The record holds the keys that were trusted at import, so a later change of the keys does not
//! stop a published template.

use chrono::{DateTime, Utc};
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
}

impl Record {
    fn summary(&self) -> TemplateSummary {
        TemplateSummary { id: self.id, name: self.name.clone(), imported_at: self.imported_at, published_at: self.published_at }
    }
}

impl Store {
    pub fn import_template(&mut self, person: &Id, files: &PackageFiles, keys: &[TrustedKey]) -> Result<Id, Error> {
        self.import_template_at(person, Id::new()?, None, files, keys)
    }

    /// A retry after receipt cleanup can recover the same local result.
    pub(crate) fn assistant_receipt(&self, person: &Id, id: &Id, revision: (u64, bool)) -> Result<bool, Error> {
        match self.read_record(id) {
            Ok(record) if record.imported_by == *person && record.assistant_revision == Some(revision) => Ok(true),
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
            if record_ids(&self.templates_dir())?.len() >= MAX_TEMPLATES {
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
                assistant_revision,
            };
            self.write_record(&record)?;
            Ok(id)
        })
    }

    /// Checks the signature again, with the keys that are trusted now.
    pub fn publish_template(&mut self, person: &Id, id: &Id, keys: &[TrustedKey]) -> Result<(), Error> {
        self.audited(person, AuditAction::Publish, AuditKind::Template, id, true, |_| {
            let mut record = self.read_record(id)?;
            if record.published_at.is_some() {
                return Err(Error::Conflict);
            }
            if keys.is_empty() {
                return Err(Error::refused("no_trusted_key"));
            }
            let files = self.read_package(id)?;
            // The immutable package passed the document checks at import.
            Manifest::read(&files.manifest, &files.signature, &files.docx, keys).map_err(package_refused)?;
            record.published_by = Some(*person);
            record.published_at = Some(self.now());
            self.write_record(&record)
        })
    }

    /// `waiting`: also the templates that are not published.
    pub fn list_templates(&self, person: &Id, waiting: bool) -> Result<ListOutcome<TemplateSummary>, Error> {
        self.audited(person, AuditAction::List, AuditKind::Template, person, false, |_| {
            let mut out = ListOutcome { entries: Vec::new(), damaged: Vec::new(), unavailable: Vec::new() };
            for id in record_ids(&self.templates_dir())? {
                match self.read_record(&id) {
                    Ok(record) if waiting || record.published_at.is_some() => out.entries.push(record.summary()),
                    Ok(_) => {}
                    Err(Error::Damaged) => out.damaged.push(id),
                    Err(_) => out.unavailable.push(id),
                }
            }
            out.entries.sort_by(|a, b| a.name.cmp(&b.name).then(a.imported_at.cmp(&b.imported_at)));
            Ok(out)
        })
    }

    /// The template with its manifest and Word file, for a person who reads it.
    pub fn read_template(&self, person: &Id, id: &Id, waiting: bool) -> Result<(TemplateSummary, PackageFiles), Error> {
        self.audited(person, AuditAction::Read, AuditKind::Template, id, false, |_| {
            let record = self.read_record(id)?;
            if !waiting && record.published_at.is_none() {
                return Err(Error::NotFound);
            }
            Ok((record.summary(), self.read_package(id)?))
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

    /// The checked package of a template slug of a document. Only a published one.
    pub(super) fn published_package(&self, id: &str) -> Result<Package, Error> {
        let id = Id::parse(id)?;
        let record = self.read_record(&id)?;
        if record.published_at.is_none() {
            return Err(Error::NotFound);
        }
        self.package(&id, &record)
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
            let package = self.published_package(template)?;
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
