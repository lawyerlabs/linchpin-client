//! Field values: what staff may enter, what applies, what is missing, and the text each field shows.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{NaiveDate, NaiveTime, Timelike};
use serde_json::{Map, Value};

use crate::{Condition, Contract, Field, FieldType, Format, Include, Refused, Template};

/// Field values by key, as the form sends them and the draft stores them.
pub type Values = Map<String, Value>;

/// The fields [`Contract::resolve`] works out, in the order the contract lists them.
pub(crate) const DERIVED: [&str; 2] = ["first_role", "second_role"];
/// Each side of a party value, and the field with the names on that side.
pub const SIDES: [(&str, &str); 2] = [("first", "first_parties"), ("second", "second_parties")];

/// What an optional field of the content shows without a value, to complete by hand.
pub const BLANK_LINE: &str = "____________________";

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
    /// The text of each field that applies. A required field without a value has empty text, never a
    /// sample. A field that does not apply is not here, so its value cannot reach the document.
    pub text: BTreeMap<String, String>,
    /// The option of each choice that applies and has an answer.
    pub choices: BTreeMap<String, String>,
    /// The slugs of the blocks in the document.
    pub blocks: BTreeSet<String>,
    /// Required fields that apply and have no value, in form order. The draft is incomplete until
    /// this is empty.
    pub missing: Vec<String>,
}

impl Resolved {
    /// Whether the form shows the field and the document counts it.
    pub fn applies(&self, key: &str) -> bool {
        self.text.contains_key(key)
    }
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
    /// Check the values of a document, and work out what applies and the text of each field. This is
    /// the only place that decides what applies.
    ///
    /// The values are the document's own copy: a later change to a saved proceeding does not reach
    /// them. `kept` holds the suggested and optional blocks that staff have in the document.
    pub fn resolve(&self, template: &Template, proceeding: &Values, details: &Values, kept: &BTreeSet<String>) -> Result<Resolved, Vec<Problem>> {
        let mut problems = unknown(proceeding, self.proceeding_fields());
        problems.extend(unknown(details, template.own_fields()));
        let staff_choose =
            |slug: &String| template.blocks.iter().any(|b| b.slug == *slug && matches!(b.include, Include::Suggested | Include::Optional));
        problems.extend(kept.iter().filter(|k| !staff_choose(k)).map(|_| Problem { field: String::new(), code: "unknown_block" }));

        let mut texts = BTreeMap::new();
        for f in self.proceeding_fields() {
            texts.insert(f.key.as_str(), check(f, proceeding.get(&f.key), &f.key, &mut problems));
        }
        for f in template.own_fields() {
            texts.insert(f.key.as_str(), check(f, details.get(&f.key), &f.key, &mut problems));
        }
        if !problems.is_empty() {
            return Err(problems);
        }

        // Each value is valid from here.
        let answer = |f: &Field| -> Option<String> {
            let value = if self.shared(&f.key).is_some() { proceeding.get(&f.key) } else { details.get(&f.key) };
            let id = template.shared.fixed.get(&f.key).map(String::as_str).or_else(|| value.and_then(Value::as_str));
            id.map(str::trim).filter(|id| !id.is_empty()).map(String::from)
        };
        let rules = Rules { contract: self, template, kept };
        let answers: Answers =
            self.fields(template).filter(|f| f.kind == FieldType::Choice).filter_map(|f| Some((f.key.as_str(), answer(f)?))).collect();
        let shown = rules.shown(&answers);

        let mut out = Resolved { blocks: rules.blocks(&answers).map(|b| b.slug.clone()).collect(), ..Default::default() };
        let kind = answers.get("proceeding_type").map_or("", String::as_str);
        let names = |list: &str| proceeding.get(list).and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        for f in self.fields(template) {
            let own = self.shared(&f.key).is_none();
            let applies = if own { shown.contains(f.key.as_str()) } else { rules.met(&f.applies_when, &answers) };
            if !applies {
                // A layout part can ask for a field of the proceeding, so it is empty and not absent.
                if !own {
                    out.text.insert(f.key.clone(), String::new());
                }
                continue;
            }
            let answered = answers.get(f.key.as_str());
            if let Some(id) = answered {
                out.choices.insert(f.key.clone(), id.clone());
            }
            let source = if own { details } else { proceeding };
            let (text, empty) = match f.kind {
                FieldType::Choice => (answered.and_then(|id| f.option(id)).and_then(|o| o.text.clone()).unwrap_or_default(), answered.is_none()),
                FieldType::Party => {
                    let text = source.get(&f.key).map(|v| party(v, kind, names)).unwrap_or_default();
                    (text.clone(), text.is_empty())
                }
                FieldType::Records => {
                    let mut stale_rows = Vec::new();
                    let text = records_text(f, source.get(&f.key), kind, names, &mut stale_rows);
                    for (i, col) in stale_rows {
                        out.missing.push(format!("{}.{i}.{col}", f.key));
                    }
                    (text.clone(), text.is_empty())
                }
                _ => {
                    let text = texts.remove(f.key.as_str()).unwrap_or_default();
                    (text.clone(), text.is_empty())
                }
            };
            // A party that is not in the proceeding any more is a mistake, not an empty blank.
            let stale = f.kind == FieldType::Party && empty && source.get(&f.key).is_some_and(|v| !v.is_null());
            let required = f.required || template.shared.requires.contains(&f.key) || stale;
            if required && empty {
                out.missing.push(f.key.clone());
            }
            out.text.insert(f.key.clone(), if own && empty && !required { BLANK_LINE.into() } else { text });
        }
        for (role, (_, list)) in DERIVED.iter().zip(SIDES) {
            out.text.insert((*role).into(), role_name(kind, role, names(list).len() > 1).into());
        }
        Ok(out)
    }

    /// The proceeding fields that apply before staff choose a document. A template can fix an answer,
    /// so a page with a template adds [`crate::Shared::fixed`] to the values first.
    pub fn proceeding_shown(&self, proceeding: &Values) -> BTreeSet<&str> {
        let met = |f: &Field| {
            f.applies_when.iter().all(|(key, ids)| proceeding.get(key).and_then(Value::as_str).is_some_and(|id| ids.iter().any(|i| i == id)))
        };
        self.proceeding_fields().filter(|f| met(f)).map(|f| f.key.as_str()).collect()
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

type Answers<'a> = BTreeMap<&'a str, String>;

/// What applies, for one template and the blocks that staff keep.
struct Rules<'a> {
    contract: &'a Contract,
    template: &'a Template,
    kept: &'a BTreeSet<String>,
}

impl<'a> Rules<'a> {
    /// A choice that does not apply has no effect, also when it still has an answer.
    fn met(&self, condition: &Condition, answers: &Answers) -> bool {
        condition.iter().all(|(key, ids)| {
            answers.get(key.as_str()).is_some_and(|id| ids.contains(id))
                && self.contract.fields(self.template).find(|f| f.key == *key).is_some_and(|f| self.met(&f.applies_when, answers))
        })
    }

    fn blocks(&self, answers: &Answers) -> impl Iterator<Item = &'a crate::Block> {
        self.template.blocks.iter().filter(|b| match &b.include {
            Include::Always => true,
            Include::Suggested | Include::Optional => self.kept.contains(&b.slug),
            Include::When(condition) => self.met(condition, answers),
        })
    }

    fn printed(&self, answers: &Answers) -> BTreeSet<&'a str> {
        self.blocks(answers).flat_map(|b| b.fields()).collect()
    }

    /// The fields of the template that apply.
    fn shown(&self, answers: &Answers<'a>) -> BTreeSet<&'a str> {
        let mut out = self.printed(answers);
        let choices = || self.template.own_fields().filter(|f| f.kind == FieldType::Choice && self.met(&f.applies_when, answers));
        // Before staff answer a choice, show each field that every answer needs.
        for f in choices().filter(|f| !answers.contains_key(f.key.as_str())) {
            let with = |id: &String| {
                let mut answers = answers.clone();
                answers.insert(&f.key, id.clone());
                self.printed(&answers)
            };
            out.extend(f.options.iter().map(|o| with(&o.id)).reduce(|a, b| a.intersection(&b).copied().collect()).unwrap_or_default());
        }
        out.extend(choices().map(|f| f.key.as_str()));
        out
    }
}

/// "Defendant Rowan Ellery" for one party, or "Defendants" for the side. Empty if the party is not in
/// the proceeding, or the type of proceeding is not known.
fn party<'a>(value: &Value, kind: &str, names: impl Fn(&str) -> &'a [Value]) -> String {
    let Some(at) = SIDES.iter().position(|(side, _)| value["side"].as_str() == Some(side)) else { return String::new() };
    let list = names(SIDES[at].1);
    let role = |many| role_name(kind, DERIVED[at], many);
    match value["name"].as_str().map(str::trim) {
        _ if role(false).is_empty() || list.is_empty() => String::new(),
        Some(name) if list.iter().any(|n| n.as_str().map(str::trim) == Some(name)) => format!("{} {name}", role(false)),
        Some(_) => String::new(),
        None => role(list.len() > 1).into(),
    }
}

/// What one party of this list is called, such as "Plaintiff". `None` if the type of proceeding is not known.
pub fn party_word(kind: &str, list: &str) -> Option<&'static str> {
    let at = SIDES.iter().position(|(_, key)| *key == list)?;
    Some(role_name(kind, DERIVED[at], false)).filter(|word| !word.is_empty())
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

pub(crate) fn unknown<'a>(values: &Values, fields: impl Iterator<Item = &'a Field>) -> Vec<Problem> {
    let known: BTreeSet<&str> = fields.map(|f| f.key.as_str()).collect();
    let extra = values.keys().filter(|k| !known.contains(k.as_str()));
    // The name of an unknown field comes from outside, so it is not repeated.
    extra.map(|_| Problem { field: String::new(), code: "unknown_field" }).collect()
}

/// Records text with party columns resolved against the proceeding. Values were already checked;
/// a party column that resolves empty but was entered is stale and reported by row and column.
fn records_text<'a>(f: &Field, value: Option<&Value>, kind: &str, names: impl Fn(&str) -> &'a [Value], stale: &mut Vec<(usize, String)>) -> String {
    let Some(rows) = value.and_then(Value::as_array) else { return String::new() };
    let mut out = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let Some(row) = row.as_object() else { continue };
        let mut cells = BTreeMap::new();
        for c in &f.columns {
            let text = match c.kind {
                FieldType::Party => match row.get(&c.key).filter(|v| !v.is_null()) {
                    Some(v) => {
                        let t = party(v, kind, &names);
                        if t.is_empty() {
                            stale.push((i, c.key.clone()));
                        }
                        t
                    }
                    None => String::new(),
                },
                _ => {
                    let mut scratch = Vec::new();
                    check(c, row.get(&c.key), "", &mut scratch)
                }
            };
            cells.insert(c.key.as_str(), text);
        }
        out.push(person(&cells));
    }
    out.join("\n\n")
}

/// The text of one value; empty if there is none, or if it is refused.
pub(crate) fn check(f: &Field, value: Option<&Value>, at: &str, problems: &mut Vec<Problem>) -> String {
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
        // The text needs the proceeding, so `resolve` writes it.
        FieldType::Party => {
            let known = value.as_object().is_some_and(|o| o.keys().all(|k| k == "side" || k == "name"));
            let side = SIDES.iter().any(|(side, _)| value["side"].as_str() == Some(side));
            let name = value.get("name").is_none_or(|n| n.as_str().is_some_and(|n| text_is_safe(n, false) && !n.trim().is_empty()));
            if !known || !side || !name {
                refuse(at.into(), "party");
            }
            String::new()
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
        FieldType::Choice => f.option(text).map(|o| o.text.clone().unwrap_or_default()).ok_or("choice"),
        FieldType::Number => decimal(text).map(|_| text.to_string()).ok_or("number"),
        FieldType::Money => match decimal(text) {
            Some((dollars, None)) => Ok(format!("${}", grouped(dollars))),
            Some((dollars, Some(cents))) if cents.len() == 2 => Ok(format!("${}.{cents}", grouped(dollars))),
            _ => Err("money"),
        },
        _ if f.format.is_some_and(|format| !matches(format, text)) => Err("format"),
        _ => Ok(text.to_string()),
    }
}

/// The digits before and after the decimal point. No sign, separator or extra zero in front.
fn decimal(text: &str) -> Option<(&str, Option<&str>)> {
    let digits = |t: &str, max| (1..=max).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_digit());
    let (whole, part) = text.split_once('.').map_or((text, None), |(w, p)| (w, Some(p)));
    let sound = digits(whole, 12) && (whole.len() == 1 || !whole.starts_with('0')) && part.is_none_or(|p| digits(p, 6));
    sound.then_some((whole, part))
}

/// "1,250,000"
fn grouped(digits: &str) -> String {
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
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
            let digits = |t: &str| (4..=8).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_digit());
            text.strip_prefix('P').is_some_and(digits) || text.strip_suffix(|c: char| c.is_ascii_uppercase()).is_some_and(digits)
        }
    }
}
