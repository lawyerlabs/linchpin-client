//! Matter graph: entities, relations and dated events, each backed by
//! cited source text. Plan: `docs/plans/ontology-graph.md`.
//!
//! Rules this crate enforces at construction, not by convention:
//! - **No mention, no fact.** Every entity, relation and event needs at
//!   least one [`Mention`] that cites a known [`Source`].
//! - **Dictated types.** Only `Core` and `Approved` types enter the graph.
//!   Facts of a `Proposed` type are held for review, never used.
//! - **No guessed dates.** A relative date resolves only from an anchor
//!   event with a known day; otherwise the event is held as `NoAnchor`.
//!
//! Human review before use is the caller's (firm) policy. This crate makes
//! no network calls.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use chrono::{DateTime, Days, FixedOffset, NaiveDate};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub mod attachment;
pub mod email;
pub mod resolve;
pub mod structured;
pub mod timeline;

/// Version of the `graph.json` layout. Bump on any breaking change.
pub const GRAPH_VERSION: u32 = 2;

/// Stable content-derived ID: the same inputs give the same ID on rebuild.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Id(pub String);

impl Id {
    fn derive(prefix: &str, parts: &[&str]) -> Self {
        let mut hash = Sha256::new();
        for part in parts {
            hash.update(part.as_bytes());
            hash.update([0]);
        }
        let digest = hash.finalize();
        let hex: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
        Id(format!("{prefix}_{hex}"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    Email,
    Attachment,
    Calendar,
    Contact,
    Sheet,
}

/// One input item. `content_hash` is the caller's hash of the raw bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub id: Id,
    pub kind: SourceKind,
    pub path: String,
    pub content_hash: String,
    /// Email `Message-ID`, when the source is an email.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    /// Source this one belongs to (an attachment's email).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<Id>,
    /// Email `In-Reply-To`, when the source is a reply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_reply_to: Option<String>,
    /// Email `References`, oldest first, when present.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<String>,
}

impl Source {
    pub fn new(kind: SourceKind, path: &str, content_hash: &str) -> Self {
        Source {
            id: Id::derive("src", &[content_hash]),
            kind,
            path: path.to_owned(),
            content_hash: content_hash.to_owned(),
            message_id: None,
            parent: None,
            in_reply_to: None,
            references: Vec::new(),
        }
    }

    /// A source inside another (an attachment in an email). The ID includes
    /// the parent, so the same file attached to two emails gives two sources.
    pub fn child(kind: SourceKind, path: &str, content_hash: &str, parent: &Id) -> Self {
        Source { id: Id::derive("src", &[content_hash, &parent.0]), parent: Some(parent.clone()), ..Source::new(kind, path, content_hash) }
    }

    /// A source at a MIME part position inside a parent (an attachment at
    /// a parsed part path in an email). The ID includes the position, so
    /// two occurrences of the same file in one email stay distinct.
    pub fn child_at(kind: SourceKind, path: &str, content_hash: &str, parent: &Id, part: &[usize]) -> Self {
        let position: String = part.iter().map(ToString::to_string).collect::<Vec<_>>().join(".");
        Source { id: Id::derive("src", &[content_hash, &parent.0, &position]), parent: Some(parent.clone()), ..Source::new(kind, path, content_hash) }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Bbox {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Where inside a source the text sits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "at", rename_all = "snake_case")]
pub enum Locator {
    Header {
        name: String,
    },
    Page {
        page: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bbox: Option<Bbox>,
    },
    Lines {
        start: usize,
        end: usize,
    },
    Cell {
        sheet: String,
        row: usize,
        col: usize,
    },
    /// A MIME part of a parent message, addressed by its position: the
    /// 0-based child index at each nesting level from the root part.
    /// For example `[0, 1]` is the second child of the root's first
    /// child. This locates part headers (such as a file name) without
    /// presenting them as top-level message headers.
    MimePart {
        path: Vec<usize>,
    },
    /// Half-open UTF-8 byte span in a decoded MIME text part. The path uses
    /// the same root-relative child indices as `MimePart`. It locates source
    /// text only; it does not establish that a claim is semantically supported.
    /// Graph validation checks the range length and source kind, not the
    /// original bytes, character boundaries, or existence of the MIME path.
    MimeText {
        path: Vec<usize>,
        start: usize,
        end: usize,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provenance {
    Header,
    NativeText,
    Ocr,
    Fallback,
    Model,
}

/// A span of source text that supports a fact.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Mention {
    pub source: Id,
    pub locator: Locator,
    pub text: String,
    pub provenance: Provenance,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TypeStatus {
    Core,
    Proposed,
    Approved,
    Rejected,
}

impl TypeStatus {
    fn usable(self) -> bool {
        matches!(self, TypeStatus::Core | TypeStatus::Approved)
    }
}

/// Core entity types the firm defines. `Event` is stored separately.
pub const CORE_TYPES: &[&str] = &["party", "matter", "document", "event", "amount", "date", "obligation"];

/// Core relation predicates.
pub const CORE_PREDICATES: &[&str] = &["sent", "received", "attended", "party_to", "concerns", "attached_to", "owes", "due_on"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypeDef {
    pub name: String,
    pub status: TypeStatus,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entity {
    pub id: Id,
    #[serde(rename = "type")]
    pub type_name: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    pub mentions: Vec<Mention>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Relation {
    pub id: Id,
    pub subject: Id,
    pub predicate: String,
    pub object: Id,
    pub mentions: Vec<Mention>,
}

/// When an event happened. Exact times keep the source's UTC offset;
/// nothing converts a time without one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum When {
    Exact { at: DateTime<FixedOffset> },
    Day { date: NaiveDate },
    Range { start: NaiveDate, end: NaiveDate },
    Relative { days: i64, anchor: Id },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub id: Id,
    pub label: String,
    pub when: When,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub participants: Vec<Id>,
    pub mentions: Vec<Mention>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AbstentionReason {
    NotFound,
    Unparseable,
    /// Two sources disagree. Both mentions are kept for review.
    Conflict,
    /// A relative date has no anchor event with a known day.
    NoAnchor,
    /// The type is not core or approved (proposed facts are held here).
    UnknownType,
    BelowConfidence,
}

/// A fact the engine did not record, and why. Kept for review.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Abstention {
    pub reason: AbstentionReason,
    pub what: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mentions: Vec<Mention>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GraphError {
    NoMention,
    UnknownSource(Id),
    UnknownEntity(Id),
    Duplicate(Id),
    UnsupportedVersion(u32),
    UnusableType(String),
    CyclicAnchor(Id),
    NonFiniteConfidence,
    InvalidBbox,
    InvalidLocator,
    InvalidJson(String),
}

impl std::fmt::Display for GraphError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GraphError::NoMention => f.write_str("fact has no supporting mention"),
            GraphError::UnknownSource(id) => write!(f, "mention cites unknown source {}", id.0),
            GraphError::UnknownEntity(id) => write!(f, "unknown entity {}", id.0),
            GraphError::Duplicate(id) => write!(f, "duplicate id {}", id.0),
            GraphError::UnsupportedVersion(v) => write!(f, "unsupported graph version {v}"),
            GraphError::UnusableType(name) => write!(f, "unusable type {name}"),
            GraphError::CyclicAnchor(id) => write!(f, "cyclic anchor chain at {}", id.0),
            GraphError::NonFiniteConfidence => f.write_str("confidence must be finite and within 0.0..=1.0"),
            GraphError::InvalidBbox => f.write_str("bbox coordinates must be finite"),
            GraphError::InvalidLocator => f.write_str("invalid source locator"),
            GraphError::InvalidJson(e) => write!(f, "invalid graph json: {e}"),
        }
    }
}

impl AbstentionReason {
    /// The one canonical label for this reason, used in `graph.json`
    /// review output, the timeline and any later integration. Do not
    /// invent a second spelling for the same reason.
    pub fn label(self) -> &'static str {
        match self {
            AbstentionReason::NotFound => "not_found",
            AbstentionReason::Unparseable => "unparseable",
            AbstentionReason::Conflict => "conflict",
            AbstentionReason::NoAnchor => "no_anchor",
            AbstentionReason::UnknownType => "unknown_type",
            AbstentionReason::BelowConfidence => "below_confidence",
        }
    }
}

impl std::error::Error for GraphError {}

/// Result of offering a fact: recorded, or held as an abstention.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Added {
    Recorded(Id),
    Held(AbstentionReason),
}

/// The matter graph. Serialises to `graph.json`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Graph {
    version: u32,
    types: Vec<TypeDef>,
    sources: BTreeMap<Id, Source>,
    entities: BTreeMap<Id, Entity>,
    relations: BTreeMap<Id, Relation>,
    events: BTreeMap<Id, Event>,
    abstentions: Vec<Abstention>,
}

impl Graph {
    pub fn types(&self) -> &[TypeDef] {
        &self.types
    }
    pub fn sources(&self) -> &BTreeMap<Id, Source> {
        &self.sources
    }
    pub fn entities(&self) -> &BTreeMap<Id, Entity> {
        &self.entities
    }
    pub fn relations(&self) -> &BTreeMap<Id, Relation> {
        &self.relations
    }
    pub fn events(&self) -> &BTreeMap<Id, Event> {
        &self.events
    }
    pub fn abstentions(&self) -> &[Abstention] {
        &self.abstentions
    }
    pub fn version(&self) -> u32 {
        self.version
    }
}

fn apply_offset(base: NaiveDate, offset: i64) -> Option<NaiveDate> {
    let d = Days::new(offset.unsigned_abs());
    if offset >= 0 { base.checked_add_days(d) } else { base.checked_sub_days(d) }
}

impl Default for Graph {
    fn default() -> Self {
        Self::new()
    }
}

impl Graph {
    /// An empty graph with the core types.
    pub fn new() -> Self {
        Graph {
            version: GRAPH_VERSION,
            types: CORE_TYPES.iter().map(|n| TypeDef { name: (*n).to_owned(), status: TypeStatus::Core }).collect(),
            sources: BTreeMap::new(),
            entities: BTreeMap::new(),
            relations: BTreeMap::new(),
            events: BTreeMap::new(),
            abstentions: Vec::new(),
        }
    }

    /// Register a proposed type, or set a type's status (admin decision,
    /// supplied by the caller from firm config). Guarded transitions:
    /// core types are immutable; `Rejected` is terminal and cannot be
    /// revived; a new type enters only as `Proposed` (approval follows
    /// review, never creation); a usable type with recorded facts cannot
    /// be demoted, so recorded facts cannot be invalidated by a status
    /// flip. Other transitions are no-ops when they would break these.
    pub fn set_type(&mut self, name: &str, status: TypeStatus) {
        match self.types.iter().position(|t| t.name == name) {
            Some(i) => {
                let current = self.types[i].status;
                if current == TypeStatus::Core || current == TypeStatus::Rejected || current == status || status == TypeStatus::Core {
                    return;
                }
                if current.usable()
                    && !status.usable()
                    && (self.entities.values().any(|e| e.type_name == name) || self.relations.values().any(|r| r.predicate == name))
                {
                    return;
                }
                self.types[i].status = status;
            }
            None => self.types.push(TypeDef { name: name.to_owned(), status: TypeStatus::Proposed }),
        }
    }

    fn type_usable(&self, name: &str) -> bool {
        self.types.iter().any(|t| t.name == name && t.status.usable())
    }

    pub fn add_source(&mut self, source: Source) -> Result<Id, GraphError> {
        let id = source.id.clone();
        if self.sources.contains_key(&id) {
            return Err(GraphError::Duplicate(id));
        }
        self.sources.insert(id.clone(), source);
        Ok(id)
    }

    fn check_mentions(&self, mentions: &[Mention]) -> Result<(), GraphError> {
        if mentions.is_empty() {
            return Err(GraphError::NoMention);
        }
        self.validate_mentions(mentions)
    }

    pub(crate) fn validate_mentions(&self, mentions: &[Mention]) -> Result<(), GraphError> {
        for m in mentions {
            if let Some(c) = m.confidence
                && (!c.is_finite() || !(0.0..=1.0).contains(&c))
            {
                return Err(GraphError::NonFiniteConfidence);
            }
            if let Locator::Page { bbox: Some(b), .. } = &m.locator
                && ![b.x, b.y, b.width, b.height].into_iter().all(f32::is_finite)
            {
                return Err(GraphError::InvalidBbox);
            }
            let Some(source) = self.sources.get(&m.source) else { return Err(GraphError::UnknownSource(m.source.clone())) };
            if let Locator::MimeText { start, end, .. } = &m.locator
                && (self.version < 2 || start >= end || end - start != m.text.len() || source.kind != SourceKind::Email)
            {
                return Err(GraphError::InvalidLocator);
            }
        }
        Ok(())
    }

    fn hold(&mut self, reason: AbstentionReason, what: String, mentions: Vec<Mention>) -> Added {
        self.abstentions.push(Abstention { reason, what, mentions });
        Added::Held(reason)
    }

    /// Add an entity. An entity with the same type and name gains the new
    /// mentions instead of a duplicate. Unusable types are held.
    pub fn add_entity(&mut self, type_name: &str, name: &str, mentions: Vec<Mention>) -> Result<Added, GraphError> {
        self.check_mentions(&mentions)?;
        if !self.type_usable(type_name) {
            return Ok(self.hold(AbstentionReason::UnknownType, format!("{type_name}: {name}"), mentions));
        }
        let id = Id::derive("ent", &[type_name, name]);
        self.entities.entry(id.clone()).and_modify(|e| e.mentions.extend(mentions.iter().cloned())).or_insert_with(|| Entity {
            id: id.clone(),
            type_name: type_name.to_owned(),
            name: name.to_owned(),
            aliases: Vec::new(),
            mentions,
        });
        Ok(Added::Recorded(id))
    }

    /// Add an entity that must stay distinct even when another entity has
    /// the same type and name (two same-name attachments). Identity is
    /// derived from `key` (the attachment source), not just the name.
    pub fn add_entity_unique(&mut self, type_name: &str, name: &str, key: &Id, mentions: Vec<Mention>) -> Result<Added, GraphError> {
        self.check_mentions(&mentions)?;
        if !self.type_usable(type_name) {
            return Ok(self.hold(AbstentionReason::UnknownType, format!("{type_name}: {name}"), mentions));
        }
        let id = Id::derive("ent", &[type_name, name, &key.0]);
        self.entities.entry(id.clone()).and_modify(|e| e.mentions.extend(mentions.iter().cloned())).or_insert_with(|| Entity {
            id: id.clone(),
            type_name: type_name.to_owned(),
            name: name.to_owned(),
            aliases: Vec::new(),
            mentions,
        });
        Ok(Added::Recorded(id))
    }

    /// Add a display-name alias to an existing entity, without duplicates.
    pub fn add_alias(&mut self, id: &Id, alias: &str) -> Result<(), GraphError> {
        let alias = alias.trim();
        if alias.is_empty() {
            return Ok(());
        }
        match self.entities.get_mut(id) {
            Some(entity) if !entity.aliases.iter().any(|a| a == alias) => {
                entity.aliases.push(alias.to_owned());
                Ok(())
            }
            Some(_) => Ok(()),
            None => Err(GraphError::UnknownEntity(id.clone())),
        }
    }

    /// Add a relation between two known entities or events.
    pub fn add_relation(&mut self, subject: &Id, predicate: &str, object: &Id, mentions: Vec<Mention>) -> Result<Added, GraphError> {
        self.check_mentions(&mentions)?;
        for id in [subject, object] {
            if !self.entities.contains_key(id) && !self.events.contains_key(id) && !self.sources.contains_key(id) {
                return Err(GraphError::UnknownEntity(id.clone()));
            }
        }
        if !CORE_PREDICATES.contains(&predicate) && !self.type_usable(predicate) {
            return Ok(self.hold(AbstentionReason::UnknownType, format!("relation {predicate}"), mentions));
        }
        let id = Id::derive("rel", &[&subject.0, predicate, &object.0]);
        self.relations.entry(id.clone()).and_modify(|r| r.mentions.extend(mentions.iter().cloned())).or_insert_with(|| Relation {
            id: id.clone(),
            subject: subject.clone(),
            predicate: predicate.to_owned(),
            object: object.clone(),
            mentions,
        });
        Ok(Added::Recorded(id))
    }

    /// Add a dated event. A relative date whose anchor is missing or has no
    /// known day is held as `NoAnchor`, never guessed. Events with the same label, time and participants merge.
    pub fn add_event(&mut self, label: &str, when: When, participants: Vec<Id>, mentions: Vec<Mention>) -> Result<Added, GraphError> {
        self.check_mentions(&mentions)?;
        if let Some(id) = participants.iter().find(|p| !self.entities.contains_key(*p)) {
            return Err(GraphError::UnknownEntity(id.clone()));
        }
        let Some(_day) = self.resolve(&when) else {
            return Ok(self.hold(AbstentionReason::NoAnchor, label.to_owned(), mentions));
        };
        // Identity: label, the full `when` (both range endpoints, not just
        // the start day), and the participants. Unequal ranges therefore
        // stay distinct events in either ingestion order. Exact times keep
        // distinct emails on the same day apart; the citing sources keep
        // distinct messages sent in the same second apart.
        let time = match &when {
            When::Exact { at } => at.to_rfc3339(),
            When::Day { date } => date.to_string(),
            When::Range { start, end } => format!("{start}..{end}"),
            When::Relative { days, anchor } => format!("rel:{days}:{}", anchor.0),
        };
        let mut who: Vec<&str> = participants.iter().map(|p| p.0.as_str()).collect();
        who.sort_unstable();
        let who = who.join(",");
        let mut from: Vec<&str> = mentions.iter().map(|m| m.source.0.as_str()).collect();
        from.sort_unstable();
        from.dedup();
        let from = from.join(",");
        let id = if matches!(when, When::Exact { .. }) {
            Id::derive("evt", &[label, &time, &who, &from])
        } else {
            Id::derive("evt", &[label, &time, &who])
        };
        self.events
            .entry(id.clone())
            .and_modify(|e| {
                e.mentions.extend(mentions.iter().cloned());
                for p in &participants {
                    if !e.participants.contains(p) {
                        e.participants.push(p.clone());
                    }
                }
            })
            .or_insert_with(|| Event { id: id.clone(), label: label.to_owned(), when, participants, mentions });
        Ok(Added::Recorded(id))
    }

    /// The calendar day an event falls on, if known. Relative dates follow
    /// their anchor chain; a range uses its start. A cyclic anchor chain
    /// (only reachable from hand-edited JSON, never from `add_event`)
    /// resolves to `None` instead of recursing forever.
    pub fn resolve(&self, when: &When) -> Option<NaiveDate> {
        let mut visited = std::collections::HashSet::new();
        let mut offsets = Vec::new();
        let mut current = when;
        let base = loop {
            match current {
                When::Exact { at } => break at.date_naive(),
                When::Day { date } => break *date,
                When::Range { start, end } if start <= end => break *start,
                When::Range { .. } => return None,
                When::Relative { days, anchor } => {
                    if !visited.insert(anchor) {
                        return None;
                    }
                    offsets.push(*days);
                    current = &self.events.get(anchor)?.when;
                }
            }
        };
        offsets.into_iter().rev().try_fold(base, apply_offset)
    }

    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }

    pub fn from_json(text: &str) -> Result<Self, GraphError> {
        #[derive(Deserialize)]
        #[serde(remote = "Graph")]
        struct Wire {
            version: u32,
            types: Vec<TypeDef>,
            sources: BTreeMap<Id, Source>,
            entities: BTreeMap<Id, Entity>,
            relations: BTreeMap<Id, Relation>,
            events: BTreeMap<Id, Event>,
            abstentions: Vec<Abstention>,
        }
        let mut input = serde_json::Deserializer::from_str(text);
        let mut graph = Wire::deserialize(&mut input).map_err(|e| GraphError::InvalidJson(e.to_string()))?;
        input.end().map_err(|e| GraphError::InvalidJson(e.to_string()))?;
        graph.validate()?;
        // Validate the version-1 schema before upgrading it for future writes.
        if graph.version == 1 {
            graph.version = GRAPH_VERSION;
        }
        Ok(graph)
    }

    fn validate(&self) -> Result<(), GraphError> {
        if self.version != 1 && self.version != GRAPH_VERSION {
            return Err(GraphError::UnsupportedVersion(self.version));
        }
        let mut seen = std::collections::HashSet::new();
        for ty in &self.types {
            if !seen.insert(&ty.name) || (ty.status == TypeStatus::Core) != CORE_TYPES.contains(&ty.name.as_str()) {
                return Err(GraphError::UnusableType(ty.name.clone()));
            }
        }
        for name in CORE_TYPES {
            if !self.type_usable(name) {
                return Err(GraphError::UnusableType((*name).to_owned()));
            }
        }
        let usable = |name: &str| self.type_usable(name).then_some(()).ok_or_else(|| GraphError::UnusableType(name.to_owned()));
        for (id, source) in &self.sources {
            if id != &source.id || source.parent.as_ref().is_some_and(|p| !self.sources.contains_key(p)) {
                return Err(GraphError::InvalidJson(format!("invalid source reference {}", id.0)));
            }
        }
        let mut checked = std::collections::HashSet::new();
        for id in self.sources.keys() {
            let mut path = std::collections::HashSet::new();
            let mut current = id;
            while !checked.contains(current) {
                if !path.insert(current) {
                    return Err(GraphError::InvalidJson(format!("cyclic source parent chain at {}", current.0)));
                }
                match self.sources.get(current).and_then(|source| source.parent.as_ref()) {
                    Some(parent) => current = parent,
                    None => break,
                }
            }
            checked.extend(path);
        }
        for (id, e) in &self.entities {
            if id != &e.id {
                return Err(GraphError::UnknownEntity(e.id.clone()));
            }
            usable(&e.type_name)?;
            self.check_mentions(&e.mentions)?;
        }
        for (id, r) in &self.relations {
            if id != &r.id {
                return Err(GraphError::InvalidJson(format!("invalid relation id {}", id.0)));
            }
            for endpoint in [&r.subject, &r.object] {
                if !self.entities.contains_key(endpoint) && !self.events.contains_key(endpoint) && !self.sources.contains_key(endpoint) {
                    return Err(GraphError::UnknownEntity(endpoint.clone()));
                }
            }
            if !CORE_PREDICATES.contains(&r.predicate.as_str()) {
                usable(&r.predicate)?;
            }
            self.check_mentions(&r.mentions)?;
        }
        for (id, e) in &self.events {
            if id != &e.id {
                return Err(GraphError::InvalidJson(format!("invalid event id {}", id.0)));
            }
            if let Some(p) = e.participants.iter().find(|p| !self.entities.contains_key(*p)) {
                return Err(GraphError::UnknownEntity(p.clone()));
            }
            self.check_mentions(&e.mentions)?;
            // Relative events must resolve through an acyclic anchor
            // chain with a known base. `add_event` guarantees this; a
            // hand-edited file must not smuggle in a cycle or a dangling
            // anchor that `resolve` would chase.
            let mut visited = std::collections::HashSet::new();
            let mut current = &e.when;
            while let When::Relative { anchor, .. } = current {
                if !visited.insert(anchor.clone()) {
                    return Err(GraphError::CyclicAnchor(anchor.clone()));
                }
                current = match self.events.get(anchor) {
                    Some(ev) => &ev.when,
                    None => return Err(GraphError::InvalidJson(format!("relative event anchors unknown event {}", anchor.0))),
                };
            }
            if self.resolve(&e.when).is_none() {
                return Err(GraphError::InvalidJson(format!("unresolvable date for event {}", id.0)));
            }
        }
        for a in &self.abstentions {
            self.validate_mentions(&a.mentions)?;
        }
        Ok(())
    }
}
