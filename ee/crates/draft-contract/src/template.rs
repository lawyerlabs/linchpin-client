//! Reads one `court-template/v1` file from LegalX and refuses what Draft cannot build exactly.
//!
//! One file is one document: its title, wording, fields and rules. LegalX's own checker also tests
//! the quality of the wording, such as an instruction to staff in printed text.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{BODY, Choice, Condition, Contract, Field, FieldType, Group, MAX_TAG, Refused, is_key, text_is_safe};

/// A checked content file. The document builder needs nothing else from LegalX.
#[derive(Clone, Debug)]
pub struct Template {
    pub slug: String,
    pub name: String,
    pub version: u32,
    /// A name for lists and records. No rule depends on it.
    pub document_type: String,
    /// The document name in the court heading and on the backsheet.
    pub title: String,
    pub form: Form,
    /// In document order. One of them is [`BODY`].
    pub layout_parts: Vec<String>,
    pub numbering: Numbering,
    pub shared: Shared,
    /// The fields that this document adds to those of the proceeding, in screen order.
    pub fields: Vec<Group>,
    /// In document order.
    pub blocks: Vec<Block>,
    /// The digest a reviewer approves: the slug, the metadata without the approval, and the blocks.
    pub content_sha256: String,
    reviewed: bool,
    review: Option<Approved>,
}

/// The official form or rule that the content follows.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Form {
    pub number: Option<String>,
    pub version_date: Option<String>,
    pub source_url: Option<String>,
}

/// Who approved the content, and exactly which content.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Approved {
    pub reviewer: String,
    pub date: String,
    pub template_version: u32,
    pub content_sha256: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Numbering {
    /// `1.`, `(a)`, `(i)`, through the whole document.
    Document,
    /// `(a)`, `(i)`, `(A)`, and again from `(a)` after each heading.
    Section,
}

/// How a document uses the fields of the proceeding.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shared {
    /// The content or a condition uses them.
    pub uses: Vec<String>,
    /// This document needs a value, although a proceeding can be saved without one.
    pub requires: Vec<String>,
    /// Choices that this document sets. The value of the proceeding has no effect.
    #[serde(default)]
    pub fixed: BTreeMap<String, String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockKind {
    Heading,
    Paragraph,
    /// An instruction to staff. It is a placeholder, and is never text of the document.
    Prompt,
}

/// Whether a block is in the document.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Include {
    Always,
    /// It starts in the document. Staff can take it out.
    Suggested,
    /// It starts out of the document. Staff can add it.
    Optional,
    /// The answers decide, and staff cannot.
    When(Condition),
}

/// One paragraph of content.
#[derive(Clone, Debug)]
pub struct Block {
    pub slug: String,
    /// A short name for lists on the screen, when the text is not a good one.
    pub label: Option<String>,
    pub kind: BlockKind,
    /// Staff cannot change the text.
    pub locked: bool,
    /// Word numbers the paragraph.
    pub numbered: bool,
    /// Heading or numbering level, from 1. Zero for other paragraphs.
    pub level: u8,
    pub include: Include,
    /// The tag of the control around the block: `fixed:` or `prompt:`. Other blocks have none.
    pub tag: Option<String>,
    pub text: Vec<Piece>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Piece {
    Text(String),
    /// The key of a field.
    Field(String),
}

impl Block {
    /// The fields that the block prints.
    pub fn fields(&self) -> impl Iterator<Item = &str> {
        self.text.iter().filter_map(|p| if let Piece::Field(k) = p { Some(k.as_str()) } else { None })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    template: Head,
    blocks: Vec<RawBlock>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Head {
    slug: String,
    name: String,
    #[serde(rename = "description")]
    _description: String,
    #[serde(rename = "matter_type_code")]
    _matter_type_code: String,
    review_status: String,
    metadata: Metadata,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Metadata {
    #[serde(rename = "schema")]
    _schema: String,
    template_version: u32,
    document_type: String,
    title: String,
    court_level: String,
    form: Form,
    layout_parts: Vec<String>,
    numbering: Numbering,
    shared: Shared,
    inputs: Vec<RawInput>,
    review: Option<Approved>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawInput {
    key: String,
    #[serde(rename = "type")]
    kind: FieldType,
    label: String,
    group: String,
    #[serde(default)]
    help: String,
    required: bool,
    #[serde(default)]
    applies_when: Condition,
    #[serde(default)]
    options: Vec<Choice>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawBlock {
    slug: String,
    kind: BlockKind,
    text: String,
    #[serde(default, deserialize_with = "present")]
    label: Option<String>,
    #[serde(default, deserialize_with = "present")]
    locked: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    numbered: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    level: Option<u8>,
    include: Include,
}

/// A member is absent or has a value. `null` is not in the LegalX schema.
fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

impl Template {
    /// Check one file. [`Template::approved`] checks its source and any approval.
    pub fn read(contract: &Contract, bytes: &[u8]) -> Result<Template, Refused> {
        if bytes.len() > contract.limits.template_bytes {
            return Err(Refused::new("too_large", "file"));
        }
        let raw: Value = serde_json::from_slice(bytes).map_err(|_| Refused::new("shape", "file"))?;
        // The schema has a name, so say so before the shape of another version is refused.
        match raw.pointer("/template/metadata/schema") {
            Some(Value::String(s)) if s == "court-template/v1" => {}
            _ => return Err(Refused::new("schema", "template.metadata.schema")),
        }
        let content_sha256 = content_sha256(&raw)?;
        // The message of a serde error can quote the file, so only its place is kept.
        let File { template: head, blocks } = serde_json::from_value(raw).map_err(|_| Refused::new("shape", "file"))?;
        let meta = head.metadata;

        if !is_slug(&head.slug) {
            return Err(Refused::new("slug", "template.slug"));
        }
        for (text, at) in [(&head.name, "template.name"), (&meta.title, "template.metadata.title")] {
            if !is_label(text) {
                return Err(Refused::new("characters", at));
            }
        }
        if meta.template_version == 0 {
            return Err(Refused::new("version", "template.metadata.template_version"));
        }
        if !is_key(&meta.document_type) {
            return Err(Refused::new("document_type", "template.metadata.document_type"));
        }
        if meta.court_level != "onsc" {
            return Err(Refused::new("court_level", "template.metadata.court_level"));
        }
        let reviewed = match head.review_status.as_str() {
            "reviewed" => true,
            "unreviewed" => false,
            _ => return Err(Refused::new("review_status", "template.review_status")),
        };
        check_parts(contract, &meta.layout_parts)?;
        let fields = groups(contract, meta.inputs)?;
        let blocks = read_blocks(contract, &head.slug, blocks)?;

        let template = Template {
            slug: head.slug,
            name: head.name,
            version: meta.template_version,
            document_type: meta.document_type,
            title: meta.title,
            form: meta.form,
            layout_parts: meta.layout_parts,
            numbering: meta.numbering,
            shared: meta.shared,
            fields,
            blocks,
            content_sha256,
            reviewed,
            review: meta.review,
        };
        template.check_references(contract)?;
        Ok(template)
    }

    /// The approval, or `None` if the file claims no review. A claimed review must be for exactly
    /// this content and version. Each file must name its source.
    pub fn approved(&self) -> Result<Option<&Approved>, Refused> {
        let refuse = |code, at: &str| Err(Refused::new(code, format!("{}.{at}", self.slug)));
        let review = self.review.as_ref();
        if self.reviewed != review.is_some() || review.is_some_and(|r| r.reviewer.trim().is_empty()) {
            return refuse("not_reviewed", "review");
        }
        if let Some(review) = review {
            if !is_date(&review.date) {
                return refuse("date", "review.date");
            }
            if review.template_version != self.version || review.content_sha256 != self.content_sha256 {
                return refuse("changed_after_review", "review");
            }
        }
        if !self.form.version_date.as_deref().is_some_and(is_date) {
            return refuse("form_version", "form.version_date");
        }
        if !self.form.source_url.as_deref().is_some_and(|u| u.starts_with("https://") && text_is_safe(u, false)) {
            return refuse("form_source", "form.source_url");
        }
        Ok(review)
    }

    /// The fields that this document adds, without their groups.
    pub fn own_fields(&self) -> impl Iterator<Item = &Field> {
        self.fields.iter().flat_map(|g| &g.fields)
    }

    /// The fields that a block can print, also when the block is not in the document.
    pub fn printed(&self) -> BTreeSet<&str> {
        self.blocks.iter().flat_map(Block::fields).collect()
    }

    /// The parts that Draft builds, in document order.
    pub fn built_parts(&self) -> impl Iterator<Item = &String> {
        self.layout_parts.iter().filter(|p| *p != BODY)
    }

    /// Every name in the file is defined, and every condition can be decided.
    fn check_references(&self, contract: &Contract) -> Result<(), Refused> {
        let refuse = |code, at: &str| Err(Refused::new(code, at));
        let own: BTreeMap<&str, &Field> = self.own_fields().map(|f| (f.key.as_str(), f)).collect();
        let shared: BTreeSet<&str> = self.shared.uses.iter().map(String::as_str).collect();
        let printed = self.printed();

        for key in self.shared.uses.iter().chain(&self.shared.requires) {
            // The place names the list, because the key comes from the file and can be wrong.
            if contract.shared(key).is_none() {
                return refuse("not_shared", "template.metadata.shared");
            }
        }
        for (key, id) in &self.shared.fixed {
            if contract.shared(key).is_none_or(|f| f.option(id).is_none()) {
                return refuse("not_shared", "template.metadata.shared.fixed");
            }
        }
        for b in &self.blocks {
            for key in b.fields() {
                let field = own.get(key).copied().or_else(|| contract.shared(key).filter(|_| shared.contains(key)));
                match field {
                    None => return refuse("unknown_field", &b.slug),
                    // A list of people to serve has several paragraphs.
                    Some(f) if f.kind == FieldType::Records => return refuse("field_type", &b.slug),
                    Some(f) if f.options.iter().any(|o| o.text.is_none()) => return refuse("choice_text", &b.slug),
                    Some(_) => {}
                }
            }
        }

        let conditions = self
            .own_fields()
            .map(|f| (&f.key, &f.applies_when))
            .chain(self.blocks.iter().filter_map(|b| if let Include::When(c) = &b.include { Some((&b.slug, c)) } else { None }));
        for (at, condition) in conditions {
            for (key, ids) in condition {
                let field = own.get(key.as_str()).copied().or_else(|| contract.shared(key).filter(|_| shared.contains(key.as_str())));
                let Some(field) = field else { return refuse("unknown_field", at) };
                if field.kind != FieldType::Choice || ids.is_empty() || ids.iter().any(|id| field.option(id).is_none()) {
                    return refuse("condition", at);
                }
            }
        }
        for f in self.own_fields().filter(|f| !f.applies_when.is_empty()) {
            // For a field that prints, the blocks already decide. A second rule could disagree.
            if f.kind != FieldType::Choice || printed.contains(f.key.as_str()) {
                return refuse("applies_when", &f.key);
            }
        }
        for key in own.keys() {
            // Follow the conditions. More steps than fields means that they make a loop.
            let mut open = vec![*key];
            for _ in 0..=own.len() {
                open = open
                    .iter()
                    .filter_map(|k| own.get(k))
                    .flat_map(|f| f.applies_when.keys())
                    .map(String::as_str)
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect();
            }
            if !open.is_empty() {
                return refuse("loop", key);
            }
        }

        for part in self.built_parts() {
            for (key, words) in contract.part(part).into_iter().flat_map(|p| &p.versions).flat_map(|v| &v.wording) {
                let ids: Option<BTreeSet<&String>> = own.get(key.as_str()).map(|f| f.options.iter().map(|o| &o.id).collect());
                if ids.is_none_or(|ids| !ids.into_iter().eq(words.keys())) {
                    return refuse("part_needs_choice", part);
                }
            }
        }
        Ok(())
    }
}

/// Known parts, each once. The backsheet has its own page size, so it is last, and the part before
/// it ends the section.
fn check_parts(contract: &Contract, parts: &[String]) -> Result<(), Refused> {
    let refuse = |code| Err(Refused::new(code, "template.metadata.layout_parts"));
    if parts.iter().any(|p| p != BODY && contract.part(p).is_none()) {
        return refuse("unknown_part");
    }
    let once = parts.iter().collect::<BTreeSet<_>>().len() == parts.len();
    let backsheet = parts.iter().position(|p| p == BACKSHEET);
    let last = backsheet.is_none_or(|i| i + 1 == parts.len() && i > 0 && parts[i - 1] != BODY);
    if !once || !last || !parts.iter().any(|p| p == BODY) { refuse("parts_order") } else { Ok(()) }
}

const BACKSHEET: &str = "backsheet";

/// The fields in their groups, with the limits that the contract gives to each type.
fn groups(contract: &Contract, inputs: Vec<RawInput>) -> Result<Vec<Group>, Refused> {
    let (mut out, mut keys): (Vec<Group>, _) = (Vec::new(), BTreeSet::new());
    for (n, i) in inputs.into_iter().enumerate() {
        // A bad key is not repeated.
        let at = if is_key(&i.key) { i.key.clone() } else { format!("inputs.{n}") };
        let refuse = |code| Err(Refused::new(code, at.clone()));
        if !is_key(&i.key) {
            return refuse("key");
        }
        if contract.shared(&i.key).is_some() || contract.is_derived(&i.key) {
            return refuse("shared_key");
        }
        if !keys.insert(i.key.clone()) {
            return refuse("duplicate_field");
        }
        let option_texts = i.options.iter().filter_map(|o| o.text.as_ref());
        if !is_label(&i.label)
            || !is_label(&i.group)
            || !text_is_safe(&i.help, false)
            || !i.options.iter().map(|o| &o.label).chain(option_texts).all(|t| is_label(t))
        {
            return refuse("characters");
        }
        let (l, k) = (&contract.limits, i.kind);
        let field = Field {
            key: i.key,
            label: i.label,
            help: i.help,
            kind: k,
            required: i.required,
            applies_when: i.applies_when,
            max_chars: match k {
                FieldType::Text | FieldType::Names => Some(l.text_chars),
                FieldType::Lines => Some(l.lines_chars),
                _ => None,
            },
            max_lines: (k == FieldType::Lines).then_some(l.lines),
            max_items: (k == FieldType::Names).then_some(l.names),
            format: None,
            options: i.options,
            columns: Vec::new(),
        };
        // `records` has no columns here, so it is refused too.
        if !field.is_sound() {
            return refuse("field");
        }
        match out.last_mut() {
            Some(g) if g.label == i.group => g.fields.push(field),
            _ => out.push(Group { label: i.group, fields: vec![field] }),
        }
    }
    Ok(out)
}

fn read_blocks(contract: &Contract, template: &str, raw: Vec<RawBlock>) -> Result<Vec<Block>, Refused> {
    if raw.is_empty() {
        return Err(Refused::new("no_blocks", "blocks"));
    }
    if raw.len() > contract.limits.blocks {
        return Err(Refused::new("too_many_blocks", "blocks"));
    }
    let (mut slugs, mut blocks) = (BTreeSet::new(), Vec::new());
    for (n, b) in raw.into_iter().enumerate() {
        // A bad slug is not repeated.
        let at = if is_slug(&b.slug) { b.slug.clone() } else { format!("blocks.{n}") };
        let refuse = |code| Err(Refused::new(code, at.clone()));
        let name = match b.slug.strip_prefix(template).and_then(|s| s.strip_prefix('-')) {
            Some(name) if is_slug(&b.slug) && !name.is_empty() => name.to_string(),
            _ => return refuse("slug"),
        };
        if !slugs.insert(b.slug.clone()) {
            return refuse("duplicate_slug");
        }
        if b.text.chars().count() > contract.limits.block_chars {
            return refuse("too_long");
        }
        if !text_is_safe(&b.text, false) || b.label.as_ref().is_some_and(|l| !is_label(l)) {
            return refuse("characters");
        }
        if b.text.trim().is_empty() {
            return refuse("empty");
        }
        if has_typed_number(&b.text) {
            return refuse("typed_number");
        }
        let Some(text) = pieces(&b.text) else { return refuse("broken_blank") };
        let (heading, prompt) = (b.kind == BlockKind::Heading, b.kind == BlockKind::Prompt);
        if prompt && text.iter().any(|p| matches!(p, Piece::Field(_))) {
            return refuse("blank_in_prompt");
        }
        // A prompt has no lock, a heading has no number, and the others say so themselves.
        if b.locked.is_some() == prompt {
            return refuse("lock");
        }
        if b.numbered.is_some() == heading {
            return refuse("numbered");
        }
        let (locked, numbered) = (b.locked == Some(true), b.numbered == Some(true));
        // A changed answer takes the block out. In an unlocked block, that would delete staff text.
        if matches!(b.include, Include::When(_)) && !locked {
            return refuse("lock");
        }
        if matches!(&b.include, Include::When(c) if c.is_empty()) {
            return refuse("condition");
        }
        let level = match b.level {
            Some(l @ 1..=3) if heading || numbered => l,
            None if !heading && !numbered => 0,
            _ => return refuse("level"),
        };
        let tag = if prompt { Some(format!("prompt:{name}")) } else { locked.then(|| format!("fixed:{name}")) };
        if tag.as_ref().is_some_and(|t| t.len() > MAX_TAG) {
            return refuse("tag_too_long");
        }
        blocks.push(Block { slug: b.slug, label: b.label, kind: b.kind, locked, numbered, level, include: b.include, tag, text });
    }
    Ok(blocks)
}

fn is_label(text: &str) -> bool {
    text_is_safe(text, false) && !text.trim().is_empty()
}

pub(crate) fn is_date(text: &str) -> bool {
    chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d").is_ok_and(|d| d.format("%Y-%m-%d").to_string() == text)
}

pub(crate) fn is_slug(slug: &str) -> bool {
    slug.strip_prefix("on-court-")
        .is_some_and(|s| (1..=71).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'))
}

/// Split at each `{{key}}`. `None` if any other pair of braces remains.
fn pieces(content: &str) -> Option<Vec<Piece>> {
    let whole = |t: &str| !t.contains("{{") && !t.contains("}}");
    let mut out = Vec::new();
    let mut rest = content;
    while let Some((before, after)) = rest.split_once("{{") {
        let (key, after) = after.split_once("}}")?;
        if !whole(before) || key.is_empty() || !key.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') {
            return None;
        }
        out.push(Piece::Text(before.into()));
        out.push(Piece::Field(key.into()));
        rest = after;
    }
    out.push(Piece::Text(rest.into()));
    out.retain(|p| *p != Piece::Text(String::new()));
    whole(rest).then_some(out)
}

/// The content starts with a number that Word must write: `1.`, `2)`, `(a)`, `(3)`.
fn has_typed_number(content: &str) -> bool {
    let text = content.trim_start();
    let Some(end) = text.find(char::is_whitespace) else { return false };
    let word = &text[..end];
    let digits = |t: &str, max| (1..=max).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_digit());
    let letters = |t: &str| (1..=3).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_lowercase());
    word.strip_suffix(['.', ')']).is_some_and(|t| digits(t, 3))
        || word.strip_prefix('(').and_then(|t| t.strip_suffix(')')).is_some_and(|t| digits(t, 2) || letters(t))
}

/// The digest of `content_sha256` in the LegalX checker: compact JSON with sorted keys. It covers
/// the wording, fields and rules, and not the approval or the text and codes of the library list.
fn content_sha256(raw: &Value) -> Result<String, Refused> {
    let mut metadata = raw["template"]["metadata"].clone();
    if let Some(m) = metadata.as_object_mut() {
        m.retain(|k, _| k != "review");
    }
    let mut text = String::from("{\"blocks\":");
    canonical(&raw["blocks"], &mut text)?;
    text.push_str(",\"metadata\":");
    canonical(&metadata, &mut text)?;
    text.push_str(",\"slug\":");
    canonical(&raw["template"]["slug"], &mut text)?;
    text.push('}');
    Ok(sha256(text.as_bytes()))
}

fn canonical(value: &Value, out: &mut String) -> Result<(), Refused> {
    match value {
        Value::Array(items) => {
            out.push('[');
            for (i, v) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                canonical(v, out)?;
            }
            out.push(']');
        }
        Value::Object(map) => {
            // Sorted here, because another crate can turn on serde_json's insertion order.
            let sorted: BTreeMap<&String, &Value> = map.iter().collect();
            out.push('{');
            for (i, (k, v)) in sorted.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::from(k.as_str()).to_string());
                out.push(':');
                canonical(v, out)?;
            }
            out.push('}');
        }
        // Python and Rust write some of these differently, so a digest would not be the same.
        Value::Number(n) if n.is_f64() => return Err(Refused::new("fraction", "file")),
        v => out.push_str(&v.to_string()),
    }
    Ok(())
}

pub(crate) fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}
