//! Field values: what staff may enter, what is missing, and the text each field shows.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{NaiveDate, NaiveTime, Timelike};
use serde_json::{Map, Value};

use crate::{Contract, DocumentType, Field, FieldType, Format, Refused};

/// Field values by key, as the form sends them and the draft stores them.
pub type Values = Map<String, Value>;

/// The fields [`Contract::resolve`] works out, in the order the contract lists them.
pub(crate) const DERIVED: [&str; 2] = ["first_role", "second_role"];

/// A value that is refused. It names the field and never quotes the value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// The field, with the row and column of a list: `other_lawyers.0.email`.
    pub field: String,
    pub code: &'static str,
}

/// The values of one document, checked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Resolved {
    /// The text each field shows. A field without a value has empty text, never a sample.
    pub text: BTreeMap<String, String>,
    /// Required fields without a value, in form order. The draft is incomplete until this is empty.
    pub missing: Vec<String>,
}

/// Text that a DOCX, the editor and the page can all hold: no control characters, and no
/// characters that hide text, change its direction or stand for an object.
pub fn text_is_safe(text: &str, lines: bool) -> bool {
    text.chars().all(|c| match c {
        '\n' => lines,
        '\u{ad}' | '\u{200b}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}' | '\u{fff9}'..='\u{ffff}' => false,
        c => !c.is_control(),
    })
}

impl Contract {
    /// Check the values of a document and work out the text of each field. The values are the
    /// document's own copy: a later change to a saved proceeding does not reach them.
    pub fn resolve(&self, doc: &DocumentType, proceeding: &Values, details: &Values) -> Result<Resolved, Vec<Problem>> {
        let mut problems = unknown(proceeding, self.proceeding_fields());
        problems.extend(unknown(details, doc.fields.iter()));
        let mut out = Resolved::default();
        let value = |f: &Field| if doc.fields.iter().any(|d| d.key == f.key) { details.get(&f.key) } else { proceeding.get(&f.key) };

        // The document decides the kind of proceeding, if it belongs to one kind only.
        let kind = doc.proceeding_type.as_deref().or_else(|| proceeding.get("proceeding_type").and_then(Value::as_str)).unwrap_or("");
        let is = |key: &str, id: &str| {
            if key == "proceeding_type" { kind == id } else { proceeding.get(key).or_else(|| details.get(key)).and_then(Value::as_str) == Some(id) }
        };

        for f in self.fields(doc) {
            let applies = f.required_when.iter().all(|(k, id)| is(k, id));
            let mut text = check(f, value(f), &f.key, &mut problems);
            if !applies {
                text = String::new();
            }
            let required = f.required || (!f.required_when.is_empty() && applies);
            if required && text.is_empty() {
                out.missing.push(f.key.clone());
            }
            out.text.insert(f.key.clone(), text);
        }
        if let Some(own) = self.proceeding_fields().find(|f| f.key == "proceeding_type").and_then(|f| f.options.iter().find(|o| o.id == kind)) {
            out.text.insert("proceeding_type".into(), own.text.clone());
            out.missing.retain(|m| m != "proceeding_type");
        }
        for (role, list) in DERIVED.iter().zip(["first_parties", "second_parties"]) {
            let many = proceeding.get(list).and_then(Value::as_array).is_some_and(|n| n.len() > 1);
            out.text.insert((*role).into(), role_name(kind, role, many).into());
        }
        if problems.is_empty() { Ok(out) } else { Err(problems) }
    }

    /// Check the values of a saved proceeding. It can be incomplete.
    pub fn check_proceeding(&self, proceeding: &Values) -> Result<(), Vec<Problem>> {
        let mut problems = unknown(proceeding, self.proceeding_fields());
        for f in self.proceeding_fields() {
            check(f, proceeding.get(&f.key), &f.key, &mut problems);
        }
        if problems.is_empty() { Ok(()) } else { Err(problems) }
    }

    /// Read stored or submitted values: one JSON object.
    pub fn read_values(json: &[u8]) -> Result<Values, Refused> {
        serde_json::from_slice(json).map_err(|_| Refused::new("shape", "values"))
    }
}

fn role_name(kind: &str, role: &str, many: bool) -> &'static str {
    match (kind, role == DERIVED[0], many) {
        ("action", true, false) => "Plaintiff",
        ("action", true, true) => "Plaintiffs",
        ("action", false, false) => "Defendant",
        ("action", false, true) => "Defendants",
        ("application", true, false) => "Applicant",
        ("application", true, true) => "Applicants",
        ("application", false, false) => "Respondent",
        ("application", false, true) => "Respondents",
        _ => "",
    }
}

fn unknown<'a>(values: &Values, fields: impl Iterator<Item = &'a Field>) -> Vec<Problem> {
    let known: BTreeSet<&str> = fields.map(|f| f.key.as_str()).collect();
    let extra = values.keys().filter(|k| !known.contains(k.as_str()));
    // The name of an unknown field comes from outside, so it is not repeated.
    extra.map(|_| Problem { field: String::new(), code: "unknown_field" }).collect()
}

/// The text of one value; empty if there is none, or if it is refused.
fn check(f: &Field, value: Option<&Value>, at: &str, problems: &mut Vec<Problem>) -> String {
    let mut refuse = |field: String, code| problems.push(Problem { field, code });
    let Some(value) = value.filter(|v| !v.is_null()) else { return String::new() };
    match f.kind {
        FieldType::Names => {
            let Some(names) = value.as_array() else {
                refuse(at.into(), "type");
                return String::new();
            };
            if names.len() > f.max_items.unwrap_or(0) {
                refuse(at.into(), "too_many");
                return String::new();
            }
            let mut out = Vec::new();
            for (i, n) in names.iter().enumerate() {
                match n.as_str().ok_or("type").and_then(|t| one_text(f, t)) {
                    Ok(t) if t.is_empty() => refuse(format!("{at}.{i}"), "empty"),
                    Ok(t) => out.push(t),
                    Err(code) => refuse(format!("{at}.{i}"), code),
                }
            }
            joined(&out)
        }
        FieldType::Records => {
            let Some(rows) = value.as_array() else {
                refuse(at.into(), "type");
                return String::new();
            };
            if rows.len() > f.max_items.unwrap_or(0) {
                refuse(at.into(), "too_many");
                return String::new();
            }
            let mut out = Vec::new();
            for (i, row) in rows.iter().enumerate() {
                let at = format!("{at}.{i}");
                let Some(row) = row.as_object() else {
                    problems.push(Problem { field: at, code: "type" });
                    continue;
                };
                problems.extend(unknown(row, f.columns.iter()).into_iter().map(|p| Problem { field: at.clone(), ..p }));
                let mut cells = BTreeMap::new();
                for c in &f.columns {
                    let cell = format!("{at}.{}", c.key);
                    let text = check(c, row.get(&c.key), &cell, problems);
                    if text.is_empty() && c.required {
                        problems.push(Problem { field: cell, code: "empty" });
                    }
                    cells.insert(c.key.as_str(), text);
                }
                out.push(person(&cells));
            }
            out.join("\n\n")
        }
        _ => match value.as_str().ok_or("type").and_then(|t| one_text(f, t)) {
            Ok(t) => t,
            Err(code) => {
                refuse(at.into(), code);
                String::new()
            }
        },
    }
}

/// A person to serve, as the signature block lists them.
fn person(cells: &BTreeMap<&str, String>) -> String {
    let lines = [
        ("firm_name", ""),
        ("address", ""),
        ("name", ""),
        ("lso_number", "LSO No. "),
        ("phone", "Tel: "),
        ("email", "Email: "),
        ("acts_for", "Lawyer for the "),
    ];
    let filled = lines.iter().filter_map(|(key, before)| cells.get(key).filter(|t| !t.is_empty()).map(|t| format!("{before}{t}")));
    filled.collect::<Vec<_>>().join("\n")
}

/// "A", "A and B", "A, B and C".
fn joined(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

fn one_text(f: &Field, raw: &str) -> Result<String, &'static str> {
    let lines = f.kind == FieldType::Lines;
    let text = raw.replace("\r\n", "\n");
    let text = text.trim();
    if text.is_empty() {
        return Ok(String::new());
    }
    if !text_is_safe(text, lines) {
        return Err("characters");
    }
    if f.max_chars.is_some_and(|m| text.chars().count() > m) || f.max_lines.is_some_and(|m| text.lines().count() > m) {
        return Err("too_long");
    }
    match f.kind {
        // `format` writes the same text back only for the one accepted spelling.
        FieldType::Date => match NaiveDate::parse_from_str(text, "%Y-%m-%d") {
            Ok(d) if d.format("%Y-%m-%d").to_string() == text => Ok(d.format("%B %-d, %Y").to_string()),
            _ => Err("date"),
        },
        FieldType::Time => match NaiveTime::parse_from_str(text, "%H:%M") {
            Ok(t) if t.format("%H:%M").to_string() == text => Ok(format!("{} {}", t.format("%-I:%M"), if t.hour() < 12 { "a.m." } else { "p.m." })),
            _ => Err("time"),
        },
        FieldType::Choice => f.options.iter().find(|o| o.id == text).map(|o| o.text.clone()).ok_or("choice"),
        _ if f.format.is_some_and(|format| !matches(format, text)) => Err("format"),
        _ => Ok(text.to_string()),
    }
}

/// Finds typing mistakes only. It does not prove that an address or number exists.
fn matches(format: Format, text: &str) -> bool {
    match format {
        Format::Email => {
            let parts: Vec<&str> = text.split('@').collect();
            !text.contains(char::is_whitespace)
                && matches!(parts[..], [local, domain] if !local.is_empty() && domain.contains('.') && domain.split('.').all(|p| !p.is_empty()))
        }
        Format::Phone => {
            let number = text.split(['e', 'x', 'E', 'X']).next().unwrap_or("");
            number.chars().all(|c| c.is_ascii_digit() || " +().-".contains(c))
                && (7..=15).contains(&number.chars().filter(char::is_ascii_digit).count())
        }
        Format::LsoNumber => {
            let digits = |t: &str| (4..=6).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_digit());
            text.strip_prefix('P').is_some_and(digits) || text.strip_suffix(|c: char| c.is_ascii_uppercase()).is_some_and(digits)
        }
    }
}
