//! Reads one `court-template/v1` file from LegalX and refuses what Draft cannot build exactly.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{Contract, FieldType, MAX_TAG, Refused, text_is_safe};

/// A checked content file. The document builder needs nothing else from LegalX.
#[derive(Clone, Debug)]
pub struct Template {
    pub slug: String,
    pub name: String,
    pub version: u32,
    /// The key of a document type in the contract.
    pub document_type: String,
    pub form: Form,
    /// In document order.
    pub blocks: Vec<Block>,
    /// The digest a reviewer approves: all of the file except the approval and the library code.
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockKind {
    Heading,
    Paragraph,
    /// Prescribed wording.
    Fixed,
    /// An instruction to staff. It is a placeholder, and is never text of the document.
    StaffText,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    Locked,
    Editable,
}

/// One paragraph of content.
#[derive(Clone, Debug)]
pub struct Block {
    pub slug: String,
    pub label: String,
    pub kind: BlockKind,
    pub edit: Edit,
    /// Word numbers the paragraph.
    pub numbered: bool,
    /// Heading level, numbering level, or indent.
    pub level: u8,
    /// Staff cannot leave the block out.
    pub required: bool,
    /// The block is in a new document unless staff leave it out.
    pub included: bool,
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    template: Head,
    clauses: Vec<Clause>,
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
    variables: Vec<Variable>,
    metadata: Metadata,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Metadata {
    #[serde(rename = "schema")]
    _schema: String,
    template_version: u32,
    document_type: String,
    court_level: String,
    form: Form,
    layout_parts: Vec<String>,
    review: Option<Approved>,
}

#[derive(Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Variable {
    key: String,
    label: String,
    #[serde(rename = "type")]
    kind: String,
    required: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Clause {
    slug: String,
    label: String,
    content: String,
    variables: Vec<Variable>,
    #[serde(rename = "defined_terms")]
    _defined_terms: Vec<Value>,
    display_order: u32,
    required: bool,
    default_included: bool,
    #[serde(rename = "provision_type")]
    _provision_type: String,
    #[serde(rename = "tags")]
    _tags: Vec<String>,
    enrichments: Enrichments,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Enrichments {
    block: RawBlock,
    #[serde(rename = "drafting_notes")]
    _drafting_notes: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawBlock {
    kind: String,
    edit: String,
    #[serde(default, deserialize_with = "present")]
    numbering: Option<String>,
    level: u8,
}

/// `numbering` is absent or a string. `null` is not in the LegalX schema.
fn present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    String::deserialize(d).map(Some)
}

impl Template {
    /// Check one file. This does not need an approval; [`Template::approved`] does.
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
        let File { template: head, mut clauses } = serde_json::from_value(raw).map_err(|_| Refused::new("shape", "file"))?;
        let meta = head.metadata;

        if !is_slug(&head.slug) {
            return Err(Refused::new("slug", "template.slug"));
        }
        if !text_is_safe(&head.name, false) || head.name.trim().is_empty() {
            return Err(Refused::new("characters", "template.name"));
        }
        if meta.template_version == 0 {
            return Err(Refused::new("version", "template.metadata.template_version"));
        }
        let Some(doc) = contract.document_type(&meta.document_type) else {
            return Err(Refused::new("unknown_document_type", "template.metadata.document_type"));
        };
        if meta.court_level != "onsc" {
            return Err(Refused::new("court_level", "template.metadata.court_level"));
        }
        if meta.layout_parts.iter().any(|p| p != crate::BODY && contract.part(p).is_none()) {
            return Err(Refused::new("unknown_part", "template.metadata.layout_parts"));
        }
        if meta.layout_parts != doc.layout_parts {
            return Err(Refused::new("parts_mismatch", "template.metadata.layout_parts"));
        }
        if clauses.is_empty() {
            return Err(Refused::new("no_blocks", "clauses"));
        }
        if clauses.len() > contract.limits.blocks {
            return Err(Refused::new("too_many_blocks", "clauses"));
        }

        let types: BTreeMap<&str, FieldType> = contract.fields(doc).map(|f| (f.key.as_str(), f.kind)).collect();
        let field_type = |key: &str| types.get(key).copied().or_else(|| contract.is_derived(key).then_some(FieldType::Text));
        clauses.sort_by_key(|c| c.display_order);
        let mut declared: BTreeMap<String, Variable> = BTreeMap::new();
        let (mut slugs, mut orders) = (BTreeSet::new(), BTreeSet::new());
        let mut blocks = Vec::new();
        for c in clauses {
            // A bad slug is not repeated; the order finds the block.
            let at = if is_slug(&c.slug) { c.slug.clone() } else { format!("clauses.{}", c.display_order) };
            let refuse = |code| Err(Refused::new(code, at.clone()));
            let name = match c.slug.strip_prefix(&head.slug).and_then(|s| s.strip_prefix('-')) {
                Some(name) if is_slug(&c.slug) && !name.is_empty() => name.to_string(),
                _ => return refuse("slug"),
            };
            if !slugs.insert(c.slug.clone()) {
                return refuse("duplicate_slug");
            }
            if !orders.insert(c.display_order) {
                return refuse("duplicate_order");
            }
            if c.required && !c.default_included {
                return refuse("required_not_included");
            }
            if c.content.chars().count() > contract.limits.block_chars {
                return refuse("too_long");
            }
            if !text_is_safe(&c.content, false) || !text_is_safe(&c.label, false) {
                return refuse("characters");
            }
            if c.content.trim().is_empty() {
                return refuse("empty");
            }
            if has_typed_number(&c.content) {
                return refuse("typed_number");
            }
            for v in &c.variables {
                let Some(kind) = field_type(&v.key) else { return refuse("unknown_field") };
                let expected = if kind == FieldType::Date { "date" } else { "text" };
                if kind == FieldType::Records || v.kind != expected {
                    return refuse("field_type");
                }
                if declared.entry(v.key.clone()).or_insert_with(|| v.clone()) != v {
                    return refuse("blank_defined_twice");
                }
            }
            let Some(text) = pieces(&c.content) else { return refuse("broken_blank") };
            let used: BTreeSet<&str> = text.iter().filter_map(|p| if let Piece::Field(k) = p { Some(k.as_str()) } else { None }).collect();
            let listed: BTreeSet<&str> = c.variables.iter().map(|v| v.key.as_str()).collect();
            if used != listed || listed.len() != c.variables.len() {
                return refuse("blanks_differ");
            }

            let b = c.enrichments.block;
            let kind = match b.kind.as_str() {
                "heading" => BlockKind::Heading,
                "paragraph" => BlockKind::Paragraph,
                "fixed" => BlockKind::Fixed,
                "staff_text" => BlockKind::StaffText,
                _ => return refuse("unknown_block"),
            };
            let edit = match b.edit.as_str() {
                "locked" => Edit::Locked,
                "editable" => Edit::Editable,
                _ => return refuse("unknown_edit"),
            };
            let numbered = match b.numbering.as_deref() {
                None => false,
                Some("paragraph") => true,
                Some(_) => return refuse("unknown_numbering"),
            };
            match (kind, edit) {
                (BlockKind::Heading, _) | (BlockKind::Fixed, Edit::Locked) | (BlockKind::Paragraph | BlockKind::StaffText, Edit::Editable) => {}
                _ => return refuse("edit_rule"),
            }
            if kind == BlockKind::StaffText && !used.is_empty() {
                return refuse("blank_in_prompt");
            }
            if kind == BlockKind::Heading && numbered {
                return refuse("numbered_heading");
            }
            let levels = if kind == BlockKind::Heading || numbered { 1..=3 } else { 0..=3 };
            if !levels.contains(&b.level) {
                return refuse("level");
            }
            let tag = match (kind, edit) {
                (BlockKind::StaffText, _) => Some(format!("prompt:{name}")),
                (_, Edit::Locked) => Some(format!("fixed:{name}")),
                _ => None,
            };
            if tag.as_ref().is_some_and(|t| t.len() > MAX_TAG) {
                return refuse("tag_too_long");
            }
            blocks.push(Block {
                slug: c.slug,
                label: c.label,
                kind,
                edit,
                numbered,
                level: b.level,
                required: c.required,
                included: c.default_included,
                tag,
                text,
            });
        }
        let listed: BTreeMap<String, Variable> = head.variables.iter().map(|v| (v.key.clone(), v.clone())).collect();
        if listed != declared || listed.len() != head.variables.len() {
            return Err(Refused::new("blanks_differ", "template.variables"));
        }

        Ok(Template {
            slug: head.slug,
            name: head.name,
            version: meta.template_version,
            document_type: meta.document_type,
            form: meta.form,
            blocks,
            content_sha256,
            reviewed: head.review_status == "reviewed",
            review: meta.review,
        })
    }

    /// The approval, if it is for exactly this content and version and names its source.
    pub fn approved(&self) -> Result<&Approved, Refused> {
        let refuse = |code, at: &str| Err(Refused::new(code, format!("{}.{at}", self.slug)));
        let Some(review) = self.review.as_ref().filter(|r| self.reviewed && !r.reviewer.trim().is_empty()) else {
            return refuse("not_reviewed", "review");
        };
        if !is_date(&review.date) {
            return refuse("date", "review.date");
        }
        if review.template_version != self.version || review.content_sha256 != self.content_sha256 {
            return refuse("changed_after_review", "review");
        }
        if !self.form.version_date.as_deref().is_some_and(is_date) {
            return refuse("form_version", "form.version_date");
        }
        if !self.form.source_url.as_deref().is_some_and(|u| u.starts_with("https://") && text_is_safe(u, false)) {
            return refuse("form_source", "form.source_url");
        }
        Ok(review)
    }

    /// The fields that the content shows.
    pub fn fields(&self) -> BTreeSet<&str> {
        self.blocks.iter().flat_map(|b| &b.text).filter_map(|p| if let Piece::Field(k) = p { Some(k.as_str()) } else { None }).collect()
    }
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

/// The digest of `content_sha256` in the LegalX checker: compact JSON with
/// sorted keys, without the approval and the library's matter type code.
fn content_sha256(raw: &Value) -> Result<String, Refused> {
    let mut template = raw["template"].clone();
    if let Some(t) = template.as_object_mut() {
        t.retain(|k, _| k != "review_status" && k != "matter_type_code");
    }
    if let Some(m) = template["metadata"].as_object_mut() {
        m.retain(|k, _| k != "review");
    }
    let mut text = String::from("{\"clauses\":");
    canonical(&raw["clauses"], &mut text)?;
    text.push_str(",\"template\":");
    canonical(&template, &mut text)?;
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
