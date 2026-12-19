//! Structured extraction under a firm-dictated schema.
//!
//! This crate is the `ee/` side of the ontology work. It is deliberately
//! separate from `doc-convert`: `doc-convert` reads files into text and
//! layout; this crate turns text into schema fields. It never induces a
//! schema, never calls a model in this scaffold, and never invents a
//! fact: a field with no supporting text is an [`Abstention`], not a
//! guess. Every fact carries its source so a human reviewer can check
//! it. Human review before use is the caller's (firm) policy.

#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

/// Where a piece of text came from. Mirrors `doc-convert`'s provenance
/// vocabulary without depending on that crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProvenanceKind {
    NativeText,
    Ocr,
    Fallback,
}

/// A citable location: source file plus page and optional bounding box
/// (page points for PDFs, pixels for images).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceRef {
    pub file: String,
    pub page: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bbox: Option<Bbox>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Bbox {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// One unit of text to extract from (a line or region from a converted
/// document). The caller adapts `doc-convert` output into these.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextUnit {
    pub text: String,
    pub source: SourceRef,
    pub provenance: ProvenanceKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
}

/// A field the firm dictates. The schema is supplied by the firm; this
/// crate never derives one from documents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldSpec {
    pub name: String,
    pub kind: FieldKind,
    pub required: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldKind {
    Text,
    Amount,
    Date,
    Identifier,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schema {
    pub name: String,
    pub fields: Vec<FieldSpec>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum FactValue {
    Text(String),
    Amount(String),
    Date(String),
    Identifier(String),
}

/// A fact backed by a source unit. `value` is the raw text as found,
/// not a normalised interpretation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fact {
    pub field: String,
    pub value: FactValue,
    pub source: SourceRef,
    pub provenance: ProvenanceKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AbstentionReason {
    /// No text unit matched this field.
    NotFound,
    /// A unit matched, but its value could not be parsed as the kind.
    Unparseable,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Abstention {
    pub field: String,
    pub reason: AbstentionReason,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Extraction {
    pub facts: Vec<Fact>,
    pub abstentions: Vec<Abstention>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtractError {
    /// A schema field name is duplicated.
    DuplicateField(String),
    /// A schema field name is empty.
    EmptyFieldName,
    /// A required field was not found. Facts found so far are lost:
    /// callers that want partial results must use a schema with
    /// `required: false` and inspect `abstentions`.
    MissingRequired(String),
}

impl std::fmt::Display for ExtractError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DuplicateField(n) => write!(f, "duplicate schema field {n:?}"),
            Self::EmptyFieldName => write!(f, "schema field name is empty"),
            Self::MissingRequired(n) => write!(f, "required field {n:?} not found"),
        }
    }
}

impl std::error::Error for ExtractError {}

fn validate(schema: &Schema) -> Result<(), ExtractError> {
    let mut seen = Vec::new();
    for field in &schema.fields {
        if field.name.is_empty() {
            return Err(ExtractError::EmptyFieldName);
        }
        if seen.contains(&field.name) {
            return Err(ExtractError::DuplicateField(field.name.clone()));
        }
        seen.push(field.name.clone());
    }
    Ok(())
}

/// Does `text` look like a value of `kind`? Deterministic, zero-model
/// checks only: an amount carries digits and a decimal or currency
/// mark, a date carries a separator, an identifier is a token.
fn parses_as(kind: FieldKind, value: &str) -> bool {
    let v = value.trim();
    if v.is_empty() {
        return false;
    }
    match kind {
        FieldKind::Text => true,
        FieldKind::Amount => v.chars().any(|c| c.is_ascii_digit()) && (v.contains('.') || v.contains(',') || v.starts_with('$')),
        FieldKind::Date => v.chars().any(|c| c.is_ascii_digit()) && v.contains(['-', '/', ' ']),
        FieldKind::Identifier => v.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '#')),
    }
}

/// Extract fields by matching labelled lines (`Label: value`) against
/// the schema's field names, case-insensitively. Deterministic and
/// zero-model-call: this is the baseline the local-model spike must
/// beat. It never normalises values and never fills a field from a
/// different field's line.
pub fn extract(schema: &Schema, units: &[TextUnit]) -> Result<Extraction, ExtractError> {
    validate(schema)?;
    let mut out = Extraction::default();
    for field in &schema.fields {
        let mut found = None;
        for unit in units {
            if let Some((label, value)) = unit.text.split_once(':')
                && label.trim().eq_ignore_ascii_case(&field.name)
            {
                found = Some((unit, value.trim()));
                break;
            }
        }
        match found {
            Some((unit, value)) if parses_as(field.kind, value) => {
                out.facts.push(Fact {
                    field: field.name.clone(),
                    value: match field.kind {
                        FieldKind::Text => FactValue::Text(value.to_owned()),
                        FieldKind::Amount => FactValue::Amount(value.to_owned()),
                        FieldKind::Date => FactValue::Date(value.to_owned()),
                        FieldKind::Identifier => FactValue::Identifier(value.to_owned()),
                    },
                    source: unit.source.clone(),
                    provenance: unit.provenance,
                    confidence: unit.confidence,
                });
            }
            Some(_) => {
                if field.required {
                    return Err(ExtractError::MissingRequired(field.name.clone()));
                }
                out.abstentions.push(Abstention { field: field.name.clone(), reason: AbstentionReason::Unparseable });
            }
            None => {
                if field.required {
                    return Err(ExtractError::MissingRequired(field.name.clone()));
                }
                out.abstentions.push(Abstention { field: field.name.clone(), reason: AbstentionReason::NotFound });
            }
        }
    }
    Ok(out)
}
