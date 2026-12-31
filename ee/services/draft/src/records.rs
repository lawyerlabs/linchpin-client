//! On-disk records. The meta record holds only ids, people, times,
//! the caption, template, layout, revision and content references with digests. One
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
/// The limits for the sources of one draft. A request with this many always fits in
/// [`MAX_SOURCES_BYTES`], also when JSON escapes characters.
pub const MAX_SOURCES: usize = 100;
const MAX_AUTHORITY_NAME: usize = 200;
const MAX_SOURCE_URL: usize = 2048;
pub const MAX_SOURCES_BYTES: usize = 512 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ContentRef {
    pub file: String,
    pub sha256: String,
    /// Whether this content was a manual save (create, manual save, Apply).
    pub manual: bool,
}

/// The proceeding (the pages say "case") that a document belongs to, and the revision of it that
/// staff applied or decided not to apply. A later revision is a change that nobody decided on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProceedingLink {
    pub id: Id,
    pub revision: u64,
}

/// Where Apply gets the values of the proceeding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValuesFrom {
    /// The request has them. The link stays.
    Request,
    /// The draft has them. Only its own details change.
    Draft,
    /// This proceeding has them, and the draft belongs to it after the commit. The revision must be
    /// the present one: staff decide on the values that they saw.
    Proceeding(ProceedingLink),
}

impl ValuesFrom {
    pub(crate) fn link(self) -> Option<ProceedingLink> {
        if let Self::Proceeding(link) = self { Some(link) } else { None }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VersionRef {
    pub revision: u64,
    /// When this revision was saved.
    #[serde(default)]
    pub saved: Option<DateTime<Utc>>,
    /// The link that the values of this revision came with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proceeding: Option<ProceedingLink>,
    pub content: ContentRef,
}

/// What a person needs to tell two records apart in a list. It holds client names, so it is only
/// in sealed records and in replies to an admitted person, and `Debug` does not show it.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Caption {
    pub title: String,
    pub court_file_number: String,
}

impl Caption {
    const NAME_CHARS: usize = 100;

    pub fn of(proceeding: &Values) -> Self {
        let side = |key: &str| {
            let names: Vec<&str> = proceeding
                .get(key)
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str())
                .filter(|n| !n.trim().is_empty())
                .collect();
            let first: String = names.first()?.trim().chars().take(Self::NAME_CHARS).collect();
            Some(if names.len() > 1 { format!("{first} et al.") } else { first })
        };
        let title = match (side("first_parties"), side("second_parties")) {
            (Some(first), Some(second)) => format!("{first} v. {second}"),
            (first, second) => first.or(second).unwrap_or_default(),
        };
        let number = proceeding.get("court_file_number").and_then(|v| v.as_str()).unwrap_or_default();
        Self { title, court_file_number: number.trim().chars().take(Self::NAME_CHARS).collect() }
    }
}

impl fmt::Debug for Caption {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Caption")
    }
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
    #[serde(default)]
    pub caption: Caption,
    /// A required value is missing.
    #[serde(default)]
    pub incomplete: bool,
    /// How many required values are missing. None: from before this count, or it cannot be checked.
    #[serde(default)]
    pub missing: Option<usize>,
    /// Documents from before this link have none.
    #[serde(default)]
    pub proceeding: Option<ProceedingLink>,
    pub deleted_at: Option<DateTime<Utc>>,
    /// The content files newer than `revision` at the delete, if all are proven failed saves.
    /// Any other newer file shows that this record can be old.
    #[serde(default)]
    pub unfinished: BTreeSet<String>,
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
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct ContentValues {
    pub proceeding: Values,
    pub details: Values,
    pub kept: BTreeSet<String>,
    /// Content from before citations has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<Source>,
}

/// Where a citation in the text came from, and when. The link in the document has the same address.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub name: String,
    pub url: String,
    pub fetched_at: DateTime<Utc>,
}

impl Source {
    fn valid(&self) -> bool {
        let line = |text: &str, max: usize| !text.trim().is_empty() && text.len() <= max && !text.chars().any(char::is_control);
        line(&self.name, MAX_AUTHORITY_NAME) && line(&self.url, MAX_SOURCE_URL) && self.url.starts_with("https://")
    }
}

impl fmt::Debug for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Source").finish_non_exhaustive()
    }
}

/// The new sources and the saved ones, without those whose link is not in the document. So Undo
/// also removes the source.
pub(crate) fn linked_sources(new: Vec<Source>, saved: Vec<Source>, links: &BTreeSet<String>) -> Result<Vec<Source>, crate::Error> {
    if !new.iter().all(Source::valid) {
        return Err(crate::Error::refused("source"));
    }
    let mut out: Vec<Source> = Vec::new();
    for source in new.into_iter().chain(saved) {
        if links.contains(&source.url) && !out.iter().any(|known| known.url == source.url) {
            out.push(source);
        }
    }
    if out.len() > MAX_SOURCES { Err(crate::Error::refused("too_many_sources")) } else { Ok(out) }
}

impl fmt::Debug for ContentValues {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ContentValues").finish_non_exhaustive()
    }
}

/// Public summaries: no bytes, and no values except the caption.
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
    /// The name of a firm template. A released template has its name in the release.
    pub template_name: Option<String>,
    pub version_count: usize,
    /// The earlier revisions that can be read or restored, newest first.
    pub versions: Vec<u64>,
    /// When each of `versions` was saved, in the same order.
    pub saved: Vec<Option<DateTime<Utc>>>,
    pub caption: Caption,
    pub incomplete: bool,
    pub missing: Option<usize>,
    /// None also when the proceeding is deleted.
    pub proceeding: Option<LinkedProceeding>,
    pub deleted_at: Option<DateTime<Utc>>,
}

/// The link of a document, and the present revision of its proceeding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinkedProceeding {
    pub link: ProceedingLink,
    pub current: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProceedingSummary {
    pub id: Id,
    pub owner: Id,
    pub caption: Caption,
    /// The answer of `proceeding_type`. It decides which documents can use the proceeding.
    pub proceeding_type: Option<String>,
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
    pub sources: Vec<Source>,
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
    pub sources: Vec<Source>,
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
