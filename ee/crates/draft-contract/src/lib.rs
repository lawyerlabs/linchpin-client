//! The Draft contract (ADR 0026): the shared proceeding fields, the layout parts, which LegalX
//! content a release may hold, what applies to a document, and what the text of each field is.
//!
//! `linchpin/contracts/draft/README.md` explains the rules. The shared fields and parts are in
//! `contract-v1.json` beside it. Each template file defines its own fields and rules. The form, the
//! document builder and Apply read them from here, and must not list them again. Nothing in this
//! code may name one kind of document.

pub mod firm;
mod release;
mod template;
mod values;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::Deserialize;

pub use release::{Approval, Document, Release};
pub use template::{Approved, Block, BlockKind, Form, Include, Numbering, Piece, Shared, Template};
pub use values::{BLANK_LINE, Problem, Resolved, SIDES, Values, party_word, text_is_safe};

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
    /// One party, or all parties on one side: `{"side": "first", "name": "..."}`. Without `name`,
    /// it is the whole side.
    Party,
    /// Digits, with an optional decimal point. It shows as entered.
    Number,
    /// Dollars, with optional cents.
    Money,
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
    /// The words on the screen.
    pub label: String,
    /// The words in the document. A choice that never prints has none.
    #[serde(default)]
    pub text: Option<String>,
}

/// True when each of these choices has one of the listed options.
pub type Condition = BTreeMap<String, Vec<String>>;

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
    /// The field exists for staff only when this is true. Empty: always.
    #[serde(default)]
    pub applies_when: Condition,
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

/// One version of a layout part. A published version never changes; a correction adds a version.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartVersion {
    pub version: u32,
    pub fields: Vec<String>,
    /// What a person completes on paper. Draft leaves it blank.
    pub by_hand: Vec<String>,
    /// Text of the part that follows a choice: field, option, text. A template that names the part
    /// must define this choice, with exactly these options.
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
    /// The largest value of a field that a template defines. The fields of the proceeding have their own.
    pub text_chars: usize,
    pub lines_chars: usize,
    pub lines: usize,
    pub names: usize,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contract {
    pub schema: String,
    pub limits: Limits,
    pub proceeding: Vec<Group>,
    pub derived: Vec<Derived>,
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

    pub fn part(&self, key: &str) -> Option<&Part> {
        self.layout_parts.iter().find(|p| p.key == key)
    }

    pub fn proceeding_fields(&self) -> impl Iterator<Item = &Field> {
        self.proceeding.iter().flat_map(|g| &g.fields)
    }

    /// Every field that staff can enter for a document: the proceeding's, then its own.
    pub fn fields<'a>(&'a self, template: &'a Template) -> impl Iterator<Item = &'a Field> {
        self.proceeding_fields().chain(template.own_fields())
    }

    /// A proceeding field.
    pub fn shared(&self, key: &str) -> Option<&Field> {
        self.proceeding_fields().find(|f| f.key == key)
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
        let mut seen: BTreeMap<&str, &Field> = BTreeMap::new();
        for f in self.proceeding_fields() {
            // A condition can test only an earlier choice, so it cannot make a loop.
            let tests = |(k, ids): (&String, &Vec<String>)| {
                !ids.is_empty() && seen.get(k.as_str()).is_some_and(|c| ids.iter().all(|id| c.option(id).is_some()))
            };
            if seen.contains_key(f.key.as_str()) || self.is_derived(&f.key) || !f.is_sound() || !f.applies_when.iter().all(tests) {
                return bad(&f.key);
            }
            seen.insert(&f.key, f);
        }
        for part in &self.layout_parts {
            for v in &part.versions {
                if let Some(f) = v.fields.iter().find(|f| !seen.contains_key(f.as_str()) && !self.is_derived(f)) {
                    return bad(&format!("{}.{f}", part.key));
                }
                if let Some(f) = v.wording.iter().find(|(k, words)| seen.contains_key(k.as_str()) || words.is_empty()) {
                    return bad(&format!("{}.wording.{}", part.key, f.0));
                }
            }
        }
        Ok(())
    }
}

impl Field {
    pub fn option(&self, id: &str) -> Option<&Choice> {
        self.options.iter().find(|o| o.id == id)
    }

    /// The field has the limits its type needs, and no others.
    fn is_sound(&self) -> bool {
        use FieldType as T;
        let limits = (self.max_chars.is_some(), self.max_lines.is_some(), self.max_items.is_some());
        let expected = match self.kind {
            T::Text => (true, false, false),
            T::Lines => (true, true, false),
            T::Names => (true, false, true),
            T::Records => (false, false, true),
            T::Party | T::Number | T::Money | T::Date | T::Time | T::Choice => (false, false, false),
        };
        let mut ids = BTreeSet::new();
        is_key(&self.key)
            && !self.label.trim().is_empty()
            && self.options.iter().all(|o| is_key(&o.id) && !o.label.trim().is_empty() && ids.insert(&o.id))
            && limits == expected
            && self.options.is_empty() != (self.kind == T::Choice)
            && self.columns.is_empty() != (self.kind == T::Records)
            && (self.format.is_none() || self.kind == T::Text)
            && self.columns.iter().all(|c| matches!(c.kind, T::Text | T::Lines | T::Party) && c.applies_when.is_empty() && c.is_sound())
    }
}

pub(crate) fn is_key(key: &str) -> bool {
    key.starts_with(|c: char| c.is_ascii_lowercase())
        && key.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && (2..=50).contains(&key.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_contract_that_does_not_agree_with_itself_is_refused() {
        for (from, to, at) in [
            ("draft-contract/v1", "draft-contract/v2", "schema"),
            ("\"key\": \"first_role\"", "\"key\": \"other_role\"", "derived"),
            ("\"key\": \"court_location\"", "\"key\": \"court_name\"", "court_name"),
            ("\"key\": \"court_location\"", "\"key\": \"first_role\"", "first_role"),
            ("{\"proceeding_type\": [\"application\"]}", "{\"proceeding_type\": [\"appeal\"]}", "application_under"),
            ("{\"proceeding_type\": [\"application\"]}", "{\"lawyer_for\": [\"application\"]}", "application_under"),
            ("\"oath\": {\"swear\"", "\"court_name\": {\"swear\"", "jurat.wording.court_name"),
            ("\"key\": \"lawyer_for\"", "\"key\": \"client\"", "signature_block.lawyer_for"),
        ] {
            assert!(CONTRACT.contains(from), "{from}");
            assert_eq!(Contract::parse(&CONTRACT.replacen(from, to, 1)).unwrap_err(), Refused::new("contract", at));
        }
    }
}
