//! On-disk records. The meta record holds only ids, people, times,
//! template, layout, revision and content references with digests. One
//! sealed content file holds the field values, `kept` and the DOCX of one
//! revision, bound by AAD to draft id and revision.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use chrono::{DateTime, Utc};
use linchpin_draft_contract::Values;
use serde::{Deserialize, Serialize};

use crate::ids::Id;

/// Serialized raw values (proceeding + details + kept), checked before a
/// write and with the same constant on read.
pub const MAX_VALUES_BYTES: usize = 1024 * 1024;
/// Serialized meta record, checked before a write and with the same
/// constant on read.
pub const MAX_META_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ContentRef {
    pub file: String,
    pub sha256: String,
    /// Whether this content was a manual save (create, manual save, Apply).
    pub manual: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VersionRef {
    pub revision: u64,
    pub content: ContentRef,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct DraftMeta {
    pub id: Id,
    pub owner: Id,
    pub last_person: Id,
    pub created: DateTime<Utc>,
    pub updated: DateTime<Utc>,
    pub revision: u64,
    pub template_slug: String,
    pub template_version: u32,
    pub layout: BTreeMap<String, u32>,
    pub current: ContentRef,
    pub versions: Vec<VersionRef>,
    pub deleted_at: Option<DateTime<Utc>>,
    /// Digest of the content files newer than `revision` at the delete: saves that never finished.
    /// Any other newer file shows that this record is old.
    #[serde(default)]
    pub unfinished: Option<String>,
}

impl fmt::Debug for DraftMeta {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DraftMeta")
            .field("id", &self.id)
            .field("revision", &self.revision)
            .field("deleted_at", &self.deleted_at)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ProceedingMeta {
    pub id: Id,
    pub owner: Id,
    pub last_person: Id,
    pub created: DateTime<Utc>,
    pub updated: DateTime<Utc>,
    pub revision: u64,
    pub values: Values,
    pub deleted_at: Option<DateTime<Utc>>,
}

impl fmt::Debug for ProceedingMeta {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProceedingMeta").field("id", &self.id).field("revision", &self.revision).finish_non_exhaustive()
    }
}

/// The values part of a content file; the DOCX follows after a u32 length.
#[derive(Clone, Serialize, Deserialize)]
pub struct ContentValues {
    pub proceeding: Values,
    pub details: Values,
    pub kept: BTreeSet<String>,
}

impl fmt::Debug for ContentValues {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ContentValues").finish_non_exhaustive()
    }
}

/// Public summaries: no values, no bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraftSummary {
    pub id: Id,
    pub owner: Id,
    pub last_person: Id,
    pub created: DateTime<Utc>,
    pub updated: DateTime<Utc>,
    pub revision: u64,
    pub template_slug: String,
    pub template_version: u32,
    pub version_count: usize,
    pub deleted_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProceedingSummary {
    pub id: Id,
    pub owner: Id,
    pub last_person: Id,
    pub created: DateTime<Utc>,
    pub updated: DateTime<Utc>,
    pub revision: u64,
    pub deleted_at: Option<DateTime<Utc>>,
}

#[derive(Clone)]
pub struct DraftContent {
    pub summary: DraftSummary,
    pub proceeding: Values,
    pub details: Values,
    pub kept: BTreeSet<String>,
    pub docx: Vec<u8>,
}

impl fmt::Debug for DraftContent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DraftContent").field("summary", &self.summary).finish_non_exhaustive()
    }
}

#[derive(Clone)]
pub struct VersionContent {
    pub revision: u64,
    pub proceeding: Values,
    pub details: Values,
    pub kept: BTreeSet<String>,
    pub docx: Vec<u8>,
}

impl fmt::Debug for VersionContent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VersionContent").field("revision", &self.revision).finish_non_exhaustive()
    }
}

#[derive(Clone)]
pub struct ProceedingContent {
    pub summary: ProceedingSummary,
    pub values: Values,
}

impl fmt::Debug for ProceedingContent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProceedingContent").field("summary", &self.summary).finish_non_exhaustive()
    }
}

#[derive(Clone, Debug)]
pub struct ListOutcome<T> {
    pub entries: Vec<T>,
    /// IDs whose records are damaged; other entries are still returned.
    pub damaged: Vec<Id>,
    /// IDs whose records could not be read for a non-damage reason.
    pub unavailable: Vec<Id>,
}

pub fn values_bytes(values: &ContentValues) -> Result<Vec<u8>, crate::Error> {
    let json = serde_json::to_vec(values).map_err(|_| crate::Error::Unavailable)?;
    if json.len() > MAX_VALUES_BYTES {
        return Err(crate::Error::refused("values_too_large"));
    }
    Ok(json)
}

pub fn meta_bytes<T: Serialize>(meta: &T) -> Result<Vec<u8>, crate::Error> {
    let json = serde_json::to_vec(meta).map_err(|_| crate::Error::Unavailable)?;
    if json.len() > MAX_META_BYTES {
        return Err(crate::Error::refused("meta_too_large"));
    }
    Ok(json)
}
