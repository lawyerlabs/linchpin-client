//! The Draft contract (ADR 0026): which fields exist, which layout parts use them, which LegalX
//! content a release may hold, and what the text of each field is.
//!
//! `linchpin/contracts/draft/README.md` explains the rules. The fields and parts are in
//! `contract-v1.json` beside it. The form, the document builder and Apply read them from here, and
//! must not list them again.

mod release;
mod template;
mod values;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::Deserialize;

pub use release::{Approval, Document, Release};
pub use template::{Approved, Block, BlockKind, Edit, Form, Piece, Template};
pub use values::{Problem, Resolved, Values, text_is_safe};

const CONTRACT: &str = include_str!("../../../../linchpin/contracts/draft/contract-v1.json");

/// Word accepts at most 64 characters in the tag of a content control.
pub const MAX_TAG: usize = 64;

/// Why a file was refused: a stable code, and where. It never quotes a value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    pub code: &'static str,
    pub at: String,
}

impl Refused {
    fn new(code: &'static str, at: impl Into<String>) -> Refused {
        Refused { code, at: at.into() }
    }
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.at, self.code)
    }
}

impl std::error::Error for Refused {}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldType {
    /// One line of text.
    Text,
    /// Several lines of text, such as an address.
    Lines,
    /// `YYYY-MM-DD`.
    Date,
    /// `HH:MM`, 24 hours.
    Time,
    /// The `id` of one option.
    Choice,
    /// A list of names.
    Names,
    /// A list of rows, each with the columns of the field. Layout parts only.
    Records,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Email,
    Phone,
    LsoNumber,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    pub id: String,
    pub text: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub help: String,
    #[serde(rename = "type")]
    pub kind: FieldType,
    /// A draft without this value can be saved, but it is incomplete.
    pub required: bool,
    /// Also required when each of these fields has this value.
    #[serde(default)]
    pub required_when: BTreeMap<String, String>,
    #[serde(default)]
    pub max_chars: Option<usize>,
    #[serde(default)]
    pub max_lines: Option<usize>,
    #[serde(default)]
    pub max_items: Option<usize>,
    #[serde(default)]
    pub format: Option<Format>,
    #[serde(default)]
    pub options: Vec<Choice>,
    #[serde(default)]
    pub columns: Vec<Field>,
}

/// The tag of the content control that shows a field.
pub fn field_tag(key: &str) -> String {
    format!("field:{key}")
}

/// Fields shown together in the form.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub label: String,
    pub fields: Vec<Field>,
}

/// A field that Draft works out from others. Staff do not enter it.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Derived {
    pub key: String,
    pub label: String,
    pub help: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentType {
    pub key: String,
    pub name: String,
    /// The document name in the court heading and on the backsheet.
    pub title: String,
    /// The kind of proceeding this document belongs to; `None` uses the proceeding's own.
    pub proceeding_type: Option<String>,
    /// In document order.
    pub layout_parts: Vec<String>,
    pub fields: Vec<Field>,
}

/// One version of a layout part. A published version never changes; a correction adds a version.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartVersion {
    pub version: u32,
    pub fields: Vec<String>,
    /// What a person completes on paper. Draft leaves it blank.
    pub by_hand: Vec<String>,
    /// Text of the part that follows a choice: field, option, text.
    #[serde(default)]
    pub wording: BTreeMap<String, BTreeMap<String, String>>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub key: String,
    pub versions: Vec<PartVersion>,
}

impl Part {
    /// The tag of the content control around the part.
    pub fn tag(&self) -> String {
        format!("part:{}", self.key)
    }

    pub fn version(&self, version: u32) -> Option<&PartVersion> {
        self.versions.iter().find(|v| v.version == version)
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub template_bytes: usize,
    pub blocks: usize,
    pub block_chars: usize,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contract {
    pub schema: String,
    pub limits: Limits,
    pub proceeding: Vec<Group>,
    pub derived: Vec<Derived>,
    pub document_types: Vec<DocumentType>,
    pub layout_parts: Vec<Part>,
}

/// The place in the document for the content blocks. It is not a built part.
pub const BODY: &str = "body";

impl Contract {
    /// The contract that this release was built with.
    pub fn load() -> Result<Contract, Refused> {
        Contract::parse(CONTRACT)
    }

    fn parse(json: &str) -> Result<Contract, Refused> {
        let c: Contract = serde_json::from_str(json).map_err(|e| Refused::new("shape", format!("contract line {}", e.line())))?;
        c.check()?;
        Ok(c)
    }

    pub fn document_type(&self, key: &str) -> Option<&DocumentType> {
        self.document_types.iter().find(|d| d.key == key)
    }

    pub fn part(&self, key: &str) -> Option<&Part> {
        self.layout_parts.iter().find(|p| p.key == key)
    }

    pub fn proceeding_fields(&self) -> impl Iterator<Item = &Field> {
        self.proceeding.iter().flat_map(|g| &g.fields)
    }

    /// The fields staff enter for a document: the proceeding's, then its own.
    pub fn fields<'a>(&'a self, doc: &'a DocumentType) -> impl Iterator<Item = &'a Field> {
        self.proceeding_fields().chain(&doc.fields)
    }

    fn is_derived(&self, key: &str) -> bool {
        self.derived.iter().any(|d| d.key == key)
    }

    /// The contract agrees with itself, so its readers need no checks of their own.
    fn check(&self) -> Result<(), Refused> {
        let bad = |at: &str| Err(Refused::new("contract", at));
        if self.schema != "draft-contract/v1" {
            return bad("schema");
        }
        if !self.derived.iter().map(|d| d.key.as_str()).eq(values::DERIVED) {
            return bad("derived");
        }
        for part in &self.layout_parts {
            let versions: BTreeSet<u32> = part.versions.iter().map(|v| v.version).collect();
            if versions.is_empty() || versions.len() != part.versions.len() || part.key == BODY {
                return bad(&part.key);
            }
        }
        for doc in &self.document_types {
            let mut keys = BTreeSet::new();
            for f in self.fields(doc) {
                if !keys.insert(f.key.as_str())
                    || self.is_derived(&f.key)
                    || !f.is_sound()
                    || f.required_when.keys().any(|k| !keys.contains(k.as_str()))
                {
                    return bad(&format!("{}.{}", doc.key, f.key));
                }
            }
            if doc.layout_parts.iter().filter(|p| *p == BODY).count() != 1 {
                return bad(&doc.key);
            }
            for key in doc.layout_parts.iter().filter(|p| *p != BODY) {
                let Some(part) = self.part(key) else { return bad(&format!("{}.{key}", doc.key)) };
                let used = part.versions.iter().flat_map(|v| v.fields.iter().chain(v.wording.keys()));
                if let Some(f) = used.into_iter().find(|f| !keys.contains(f.as_str()) && !self.is_derived(f)) {
                    return bad(&format!("{}.{key}.{f}", doc.key));
                }
                for (field, words) in part.versions.iter().flat_map(|v| &v.wording) {
                    let options = self.fields(doc).find(|f| f.key == *field).map(|f| &f.options);
                    if !options.is_some_and(|o| !o.is_empty() && o.len() == words.len() && o.iter().all(|o| words.contains_key(&o.id))) {
                        return bad(&format!("{key}.wording.{field}"));
                    }
                }
            }
        }
        Ok(())
    }
}

impl Field {
    /// The field has the limits its type needs, and no others.
    fn is_sound(&self) -> bool {
        use FieldType as T;
        let limits = (self.max_chars.is_some(), self.max_lines.is_some(), self.max_items.is_some());
        let expected = match self.kind {
            T::Text => (true, false, false),
            T::Lines => (true, true, false),
            T::Names => (true, false, true),
            T::Records => (false, false, true),
            T::Date | T::Time | T::Choice => (false, false, false),
        };
        let key = self.key.starts_with(|c: char| c.is_ascii_lowercase())
            && self.key.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
            && (2..=50).contains(&self.key.len());
        key && !self.label.is_empty()
            && limits == expected
            && self.options.is_empty() != (self.kind == T::Choice)
            && self.columns.is_empty() != (self.kind == T::Records)
            && (self.format.is_none() || self.kind == T::Text)
            && self.columns.iter().all(|c| matches!(c.kind, T::Text | T::Lines) && c.required_when.is_empty() && c.is_sound())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_contract_that_does_not_agree_with_itself_is_refused() {
        for (from, to, at) in [
            ("draft-contract/v1", "draft-contract/v2", "schema"),
            ("\"key\": \"first_role\"", "\"key\": \"other_role\"", "derived"),
            ("\"key\": \"trial_location\"", "\"key\": \"court_location\"", "statement_of_claim.court_location"),
            ("\"key\": \"trial_location\"", "\"key\": \"first_role\"", "statement_of_claim.first_role"),
            ("\"affirm\": \"AFFIRMED\"", "\"affirmed\": \"AFFIRMED\"", "jurat.wording.oath"),
            ("\"key\": \"jurat\"", "\"key\": \"oath\"", "affidavit.jurat"),
            ("\"key\": \"lawyer_for\"", "\"key\": \"client\"", "statement_of_claim.signature_block.lawyer_for"),
        ] {
            assert!(CONTRACT.contains(from), "{from}");
            assert_eq!(Contract::parse(&CONTRACT.replacen(from, to, 1)).unwrap_err(), Refused::new("contract", at));
        }
    }
}
