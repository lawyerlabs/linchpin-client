//! The case fields and document fields as HTML, and back. The contract calls a case a *proceeding*.
//!
//! The contract and the template say which fields there are, so nothing here names one kind of
//! document. The server decides what applies. A value that does not apply stays in the form as a
//! hidden control, so staff can change an answer back.
//!
//! Control names: `p.<field>` for the details of the case, `d.<field>` for document details, with `.<row>`
//! for a list and `.<row>.<column>` for a table, and `k.<slug>` for a paragraph that staff choose.

use super::super::html_escape;
use super::super::icons::{Icon, Tone, state_html};
use super::super::ui::{Button, Message};
use linchpin_draft_contract::{
    Block, BlockKind, Contract, Field, FieldType, Format, Group, Include, Piece, Problem, Resolved, SIDES, Template, Values, party_word,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

/// More rows than any field accepts. The contract gives the real limit.
const MAX_ROWS: usize = 200;

/// What a person typed. It can be incomplete or wrong.
#[derive(Clone, Default, Debug, PartialEq)]
pub(super) struct Entered {
    pub proceeding: Values,
    pub details: Values,
    pub kept: BTreeSet<String>,
}

/// A submitted form: the fields, and the other controls by name.
pub(super) struct Submitted {
    pub entered: Entered,
    pub controls: BTreeMap<String, String>,
}

/// What a button inside the form does. The form is shown again after it.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Step {
    /// Show the fields that the answers need now.
    Refresh,
    Add(String),
    Remove(String, usize),
    Up(String, usize),
    Down(String, usize),
}

impl Step {
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split(':');
        let (name, list, row) = (parts.next()?, parts.next(), parts.next());
        if parts.next().is_some() {
            return None;
        }
        let row = match row {
            Some(row) => Some(row.parse::<usize>().ok().filter(|row| *row < MAX_ROWS)?),
            None => None,
        };
        match (name, list.map(str::to_owned), row) {
            ("refresh", None, None) => Some(Self::Refresh),
            ("add", Some(list), None) => Some(Self::Add(list)),
            ("remove", Some(list), Some(row)) => Some(Self::Remove(list, row)),
            ("up", Some(list), Some(row)) => Some(Self::Up(list, row)),
            ("down", Some(list), Some(row)) => Some(Self::Down(list, row)),
            _ => None,
        }
    }
}

/// Reads the submitted names and values. `None` for a name that the form does not have, or a name
/// that came twice. `controls` lists the names that are not fields.
pub(super) fn read(pairs: Vec<(String, String)>, contract: &Contract, template: Option<&Template>, controls: &[&str]) -> Option<Submitted> {
    let mut raw = BTreeMap::new();
    for (name, value) in pairs {
        if raw.insert(name, value).is_some() {
            return None;
        }
    }
    let mut entered = Entered {
        proceeding: read_group("p.", contract.proceeding_fields(), &mut raw)?,
        details: match template {
            Some(template) => read_group("d.", template.own_fields(), &mut raw)?,
            None => Values::new(),
        },
        kept: BTreeSet::new(),
    };
    for block in template.into_iter().flat_map(choosable) {
        if let Some(value) = raw.remove(&format!("k.{}", block.slug)) {
            if value != "yes" {
                return None;
            }
            entered.kept.insert(block.slug.clone());
        }
    }
    raw.keys().all(|name| controls.contains(&name.as_str())).then_some(Submitted { entered, controls: raw })
}

/// The values of a document that has its own fields only, and the other controls by name.
pub(super) fn read_own(pairs: Vec<(String, String)>, groups: &[Group], controls: &[&str]) -> Option<(Values, BTreeMap<String, String>)> {
    let mut raw = BTreeMap::new();
    for (name, value) in pairs {
        if raw.insert(name, value).is_some() {
            return None;
        }
    }
    let values = read_group("d.", groups.iter().flat_map(|g| &g.fields), &mut raw)?;
    raw.keys().all(|name| controls.contains(&name.as_str())).then_some((values, raw))
}

fn read_group<'a>(prefix: &str, fields: impl Iterator<Item = &'a Field>, raw: &mut BTreeMap<String, String>) -> Option<Values> {
    let mut out = Values::new();
    for field in fields {
        let name = format!("{prefix}{}", field.key);
        let rows = match field.kind {
            FieldType::Names => {
                let mut rows = vec![];
                while let Some(text) = raw.remove(&format!("{name}.{}", rows.len())) {
                    rows.push(Value::String(text));
                    if rows.len() > MAX_ROWS {
                        return None;
                    }
                }
                rows
            }
            FieldType::Records => {
                let mut rows = vec![];
                loop {
                    let mut row = Map::new();
                    let mut found = false;
                    for column in &field.columns {
                        if let Some(text) = raw.remove(&format!("{name}.{}.{}", rows.len(), column.key)) {
                            found = true;
                            insert_control(&mut row, column, text)?;
                        }
                    }
                    if !found {
                        break;
                    }
                    rows.push(Value::Object(row));
                    if rows.len() > MAX_ROWS {
                        return None;
                    }
                }
                rows
            }
            _ => {
                if let Some(text) = raw.remove(&name) {
                    insert_control(&mut out, field, text)?;
                }
                continue;
            }
        };
        if !rows.is_empty() {
            out.insert(field.key.clone(), Value::Array(rows));
        }
    }
    Some(out)
}

/// Omit blank controls. An unknown party side invalidates the whole submission.
fn insert_control(values: &mut Values, field: &Field, text: String) -> Option<()> {
    let text = text.replace("\r\n", "\n");
    if text.trim().is_empty() {
        return Some(());
    }
    let value = if field.kind == FieldType::Party { parse_party(&text)? } else { Value::String(text) };
    values.insert(field.key.clone(), value);
    Some(())
}

fn parse_party(text: &str) -> Option<Value> {
    let (side, name) = text.split_once(':').map_or((text, None), |(side, name)| (side, Some(name)));
    if !SIDES.iter().any(|(known, _)| *known == side) {
        return None;
    }
    Some(match name {
        Some(name) => json!({"side": side, "name": name}),
        None => json!({"side": side}),
    })
}

fn party_text(value: &Value) -> String {
    let side = value["side"].as_str().unwrap_or_default();
    value["name"].as_str().map_or_else(|| side.to_owned(), |name| format!("{side}:{name}"))
}

impl Entered {
    /// Does the step, and gives the control that gets the focus. `None` for a list that the form does not have.
    pub fn step(&mut self, step: &Step, contract: &Contract, own: &[Group]) -> Option<Option<String>> {
        let (Step::Add(list) | Step::Remove(list, _) | Step::Up(list, _) | Step::Down(list, _)) = step else { return Some(None) };
        let (prefix, key) = list.split_once('.')?;
        let shared = prefix == "p";
        let field = if shared { contract.shared(key) } else { own.iter().filter(|_| prefix == "d").flat_map(|g| &g.fields).find(|f| f.key == key) };
        let field = field.filter(|f| matches!(f.kind, FieldType::Names | FieldType::Records))?;
        let values = if shared { &mut self.proceeding } else { &mut self.details };
        let mut rows = values.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
        let first = field.columns.first().map(|c| format!(".{}", c.key)).unwrap_or_default();
        let row = match *step {
            Step::Remove(_, row) if row < rows.len() => {
                rows.remove(row);
                row.min(rows.len().saturating_sub(1))
            }
            Step::Up(_, row) if row > 0 && row < rows.len() => {
                rows.swap(row, row - 1);
                row - 1
            }
            Step::Down(_, row) if row + 1 < rows.len() => {
                rows.swap(row, row + 1);
                row + 1
            }
            // The page always has one empty row more after Add.
            Step::Add(_) => {
                rows.retain(|row| !is_blank(row));
                rows.len()
            }
            _ => rows.len().saturating_sub(1),
        };
        values.insert(key.to_owned(), Value::Array(rows));
        Some(Some(format!("{list}.{row}{first}")))
    }

    /// Takes out the empty rows. The service refuses an empty name.
    pub fn compact(&mut self) {
        for values in [&mut self.proceeding, &mut self.details] {
            for value in values.values_mut() {
                if let Value::Array(rows) = value {
                    rows.retain(|row| !is_blank(row));
                }
            }
            values.retain(|_, value| value.as_array().is_none_or(|rows| !rows.is_empty()));
        }
    }
}

fn is_blank(row: &Value) -> bool {
    match row {
        Value::String(text) => text.trim().is_empty(),
        Value::Object(cells) => cells.is_empty(),
        _ => false,
    }
}

/// What the contract says about the values: the problems, and what applies without the wrong values.
pub(super) struct Checked {
    pub problems: Vec<Problem>,
    pub resolved: Resolved,
}

pub(super) fn check(contract: &Contract, template: &Template, entered: &Entered) -> Checked {
    match contract.resolve(template, &entered.proceeding, &entered.details, &entered.kept) {
        Ok(resolved) => Checked { problems: vec![], resolved },
        Err(problems) => {
            let mut rest = entered.clone();
            for problem in &problems {
                let key = problem.field.split('.').next().unwrap_or_default();
                rest.proceeding.remove(key);
                rest.details.remove(key);
            }
            let resolved = contract.resolve(template, &rest.proceeding, &rest.details, &rest.kept).unwrap_or_default();
            Checked { problems, resolved }
        }
    }
}

pub(super) fn problem_text(problem: &Problem) -> &'static str {
    match problem.code {
        "characters" => "Take out the characters that a document cannot show. Type the text again if you pasted it.",
        "too_long" => "This text is too long.",
        "too_many" => "This list has too many entries.",
        "date" => "Enter a real date.",
        "time" => "Enter a time, for example 10:00.",
        "choice" | "party" => "Choose one of the options.",
        "number" => "Enter a number. Use digits only.",
        "money" => "Enter an amount in dollars, for example 25000 or 25000.50.",
        "format" => "Check the format of this value.",
        "empty" => "Enter a value here, or remove the row.",
        _ => "This value is not accepted.",
    }
}

/// The words on the screen for a field, a row of a list, or a cell of a table.
pub(super) fn label(contract: &Contract, template: Option<&Template>, path: &str) -> String {
    let mut parts = path.split('.');
    let key = parts.next().unwrap_or_default();
    let field = contract.shared(key).or_else(|| template.and_then(|t| t.own_fields().find(|f| f.key == key)));
    field.map_or_else(|| "A field".to_owned(), |field| named(field, path))
}

/// The words for a path inside this field.
pub(super) fn named(field: &Field, path: &str) -> String {
    let mut parts = path.split('.').skip(1);
    let mut out = field.label.clone();
    if let Some(row) = parts.next().and_then(|row| row.parse::<usize>().ok()) {
        let _ = write!(out, ", {}", row + 1);
        if let Some(column) = parts.next().and_then(|key| field.columns.iter().find(|c| c.key == key)) {
            let _ = write!(out, ": {}", column.label);
        }
    }
    out
}

/// A list of the problems, with a link to each control.
pub(super) fn problem_summary(contract: &Contract, template: Option<&Template>, problems: &[Problem]) -> String {
    if problems.is_empty() {
        return String::new();
    }
    let items: String = problems
        .iter()
        .map(|p| {
            let prefix = if p.field.is_empty() || contract.shared(p.field.split('.').next().unwrap_or_default()).is_some() { "p." } else { "d." };
            format!(
                "<li><a href=\"#f-{prefix}{}\">{}</a>: {}</li>",
                html_escape(&p.field),
                html_escape(&label(contract, template, &p.field)),
                problem_text(p)
            )
        })
        .collect();
    format!(
        "<div class=\"card\" role=\"alert\" tabindex=\"-1\" id=\"draft-problems\">{message}<ul>{items}</ul></div>",
        message = Message::bad("Some values need a change.")
    )
}

/// How to show the fields.
#[derive(Clone, Copy)]
pub(super) struct View<'a> {
    pub contract: &'a Contract,
    pub template: Option<&'a Template>,
    pub entered: &'a Entered,
    pub problems: &'a [Problem],
    pub resolved: Option<&'a Resolved>,
    /// The control that gets the focus. Its list also gets an empty row, if the row does not exist.
    pub focus: Option<&'a str>,
    pub read_only: bool,
}

impl View<'_> {
    /// The fields of the case, one group each. `extra` gives more HTML for the group that has this field.
    pub fn case_groups(&self, extra: (&str, &str)) -> String {
        let mut values = self.entered.proceeding.clone();
        let fixed = self.template.map(|t| &t.shared.fixed);
        // A document can need one type of case. A new case gets that type.
        let set = |field: &Field| {
            let id = fixed?.get(&field.key)?;
            self.entered.proceeding.get(&field.key).is_none_or(|value| value.as_str() == Some(id)).then_some(id)
        };
        for field in self.contract.proceeding_fields() {
            if let Some(id) = set(field) {
                values.insert(field.key.clone(), json!(id));
            }
        }
        let shown = self.contract.proceeding_shown(&values);
        let group = |(at, group): (usize, &Group)| {
            let mut fields = if group.fields.iter().any(|field| field.key == extra.0) { extra.1.to_owned() } else { String::new() };
            for field in &group.fields {
                let value = values.get(&field.key);
                fields += &match set(field) {
                    Some(id) => {
                        let answer = field.option(id).map_or(id.as_str(), |o| o.label.as_str());
                        let kept = self.hidden("p.", field, value);
                        format!("<p>{}: <strong>{}</strong>. This document sets it.</p>{kept}", html_escape(&field.label), html_escape(answer))
                    }
                    None if shown.contains(field.key.as_str()) => self.field("p.", field, value),
                    None => self.hidden("p.", field, value),
                };
            }
            let filled = self.filled("p.", group.fields.iter().filter(|f| shown.contains(f.key.as_str())), &values);
            step(&format!("p-{at}"), &html_escape(&group.label), &filled.state(), &fields, filled.open)
        };
        self.contract.proceeding.iter().enumerate().map(group).collect()
    }

    /// The fields of this document, one group each.
    pub fn details(&self) -> String {
        self.template.map_or_else(String::new, |template| self.own_groups(&template.fields))
    }

    /// The fields of these groups. Each group opens and closes.
    pub fn own_groups(&self, groups: &[Group]) -> String {
        let applies = |field: &&Field| self.resolved.is_none_or(|r| r.applies(&field.key));
        let mut kept = String::new();
        let mut out = String::new();
        for (at, group) in groups.iter().enumerate() {
            let fields: String = group.fields.iter().filter(applies).map(|f| self.field("d.", f, self.entered.details.get(&f.key))).collect();
            kept.extend(group.fields.iter().filter(|f| !applies(f)).map(|f| self.hidden("d.", f, self.entered.details.get(&f.key))));
            if !fields.is_empty() {
                let filled = self.filled("d.", group.fields.iter().filter(applies), &self.entered.details);
                out += &step(&format!("d-{at}"), &html_escape(&group.label), &filled.state(), &fields, filled.open);
            }
        }
        // Outside the groups: a list has only list items.
        if kept.is_empty() { out } else { format!("<li hidden>{kept}</li>{out}") }
    }

    /// How much of a group is filled in.
    fn filled<'f>(&self, prefix: &str, fields: impl Iterator<Item = &'f Field>, values: &Values) -> Filled {
        let mut out = Filled::default();
        let named = |path: &str, field: &Field| path.split('.').next() == Some(field.key.as_str());
        for field in fields {
            let has = values.get(&field.key).is_some_and(|value| value.as_array().is_none_or(|rows| !rows.is_empty()));
            let gap = self.resolved.is_some_and(|r| r.missing.iter().any(|path| named(path, field)));
            out.any |= has;
            if self.needed(field) || gap {
                out.needed += 1;
                out.done += usize::from(has && !gap);
            }
            out.wrong |= self.problems.iter().any(|p| named(&p.field, field));
            out.open |= self.focus.and_then(|focus| focus.strip_prefix(prefix)).is_some_and(|path| named(path, field));
        }
        out.open |= out.wrong;
        out
    }

    fn needed(&self, field: &Field) -> bool {
        field.required || self.template.is_some_and(|t| t.shared.requires.contains(&field.key))
    }

    /// The paragraphs and headings that staff can add or take out.
    pub fn paragraphs(&self) -> String {
        let Some(template) = self.template else { return String::new() };
        let group = |id: &str, title: &str, heading: bool| {
            let (mut rows, mut all, mut on) = (String::new(), 0, 0);
            for block in choosable(template).filter(|b| (b.kind == BlockKind::Heading) == heading) {
                let checked = self.entered.kept.contains(&block.slug);
                (all, on) = (all + 1, on + usize::from(checked));
                let kind = match (block.kind, &block.include) {
                    (BlockKind::Prompt, _) => "A prompt for you to replace",
                    (_, Include::Optional) => "Optional",
                    _ => "Suggested",
                };
                let _ = write!(
                    rows,
                    "<li><input type=\"checkbox\" id=\"k-{slug}\" name=\"k.{slug}\" value=\"yes\"{}{}> <label for=\"k-{slug}\">{}<small>{kind}</small></label></li>",
                    if checked { " checked" } else { "" },
                    self.disabled(),
                    html_escape(&block_words(template, self.contract, block)),
                    slug = block.slug,
                );
            }
            let body = format!("<ul class=\"draft-paragraphs\">{rows}</ul>");
            if all == 0 { String::new() } else { step(id, title, &fact(&format!("{on} of {all}")), &body, false) }
        };
        group("paragraphs", "Paragraphs", false) + &group("headings", "Headings", true)
    }

    /// The required values that have no answer, each with a link to its control.
    pub fn missing(&self) -> String {
        let missing = self.resolved.map(|r| r.missing.as_slice()).unwrap_or_default();
        if missing.is_empty() {
            return "<p class=\"muted\">All required fields are filled in.</p>".to_owned();
        }
        let shared = |path: &&String| self.contract.shared(path.split('.').next().unwrap_or_default()).is_some();
        let list = |title: &str, prefix: &str, paths: Vec<&String>| {
            let item = |path: &&String| {
                let words = label(self.contract, self.template, path);
                let go = Button::link(&words).attr("data-draft-go", &format!("f-{prefix}{path}"));
                if self.read_only { format!("<li>{}</li>", html_escape(&words)) } else { format!("<li>{go}</li>") }
            };
            let items: String = paths.iter().map(item).collect();
            if items.is_empty() { items } else { format!("<h3>{title}</h3><ul class=\"draft-missing\">{items}</ul>") }
        };
        let (of_case, own): (Vec<_>, Vec<_>) = missing.iter().partition(shared);
        format!(
            "<p class=\"muted\">Required fields without a value: {}</p>{}{}",
            missing.len(),
            list("From the case", "p.", of_case),
            list("For this document", "d.", own)
        )
    }

    fn disabled(&self) -> &'static str {
        if self.read_only { " disabled" } else { "" }
    }

    fn field(&self, prefix: &str, field: &Field, value: Option<&Value>) -> String {
        let name = format!("{prefix}{}", field.key);
        match field.kind {
            FieldType::Names | FieldType::Records => self.list(&name, field, value),
            _ => self.control(&name, &field.key, field, value),
        }
    }

    /// "Plaintiff" for the first parties of an action. The document or the case gives the type of proceeding.
    fn party_word(&self, key: &str) -> Option<&'static str> {
        let fixed = self.template.and_then(|t| t.shared.fixed.get("proceeding_type")).map(String::as_str);
        party_word(fixed.or_else(|| self.entered.proceeding.get("proceeding_type")?.as_str())?, key)
    }

    /// A list, with buttons to add, remove and move a row.
    fn list(&self, name: &str, field: &Field, value: Option<&Value>) -> String {
        let rows = value.and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        let focused = self.focus.and_then(|f| f.strip_prefix(name)?.strip_prefix('.')?.split('.').next()?.parse::<usize>().ok());
        let limit = field.max_items.unwrap_or(1);
        let blank = !self.read_only
            && rows.len() < limit
            && (rows.is_empty() && field.kind == FieldType::Names || focused.is_some_and(|row| row >= rows.len()));
        let count = rows.len() + usize::from(blank);
        let party = self.party_word(&field.key);
        // A party has a short name, so its list needs no heading.
        let named = |row: usize| match party {
            Some(word) if row == 0 => word.to_owned(),
            Some(word) => format!("{word} {}", row + 1),
            None => format!("{}, {}", field.label, row + 1),
        };
        let names = field.kind == FieldType::Names && count > 0;
        let heading =
            if names || party.is_some() { String::new() } else { format!("<h4>{}{}</h4>", html_escape(&field.label), self.optional(field)) };
        let mut out = format!("<div class=\"draft-list\" id=\"f-{name}\">{heading}");
        if !names {
            out += &help(name, field);
        }
        out += &self.error(&field.key);
        for row in 0..count {
            let value = rows.get(row);
            let at = format!("{name}.{row}");
            let path = format!("{}.{row}", field.key);
            let body: String = if field.kind == FieldType::Names {
                let one = Field { label: named(row), kind: FieldType::Text, help: String::new(), required: party.is_some(), ..field.clone() };
                self.control(&at, &path, &one, value)
            } else {
                field
                    .columns
                    .iter()
                    .map(|c| self.control(&format!("{at}.{}", c.key), &format!("{path}.{}", c.key), c, value.and_then(|v| v.get(&c.key))))
                    .collect()
            };
            let button = |step: &str, words: &str, icon: Icon, on: bool| {
                if on && !self.read_only {
                    Button::icon(icon, &format!("{words}: {}", named(row))).sends("do", &format!("{step}:{name}:{row}")).to_string()
                } else {
                    String::new()
                }
            };
            let mut buttons = format!(
                "{}{}{}",
                button("up", "Move up", Icon::Up, row > 0),
                button("down", "Move down", Icon::Down, row + 1 < count),
                button("remove", "Remove", Icon::Minus, party.is_none() || count > 1)
            );
            if names && row + 1 == count && count < limit && !self.read_only {
                let add = party.map_or_else(|| format!("Add to {}", field.label), |word| format!("Add {}", lower_first(word)));
                buttons += &Button::icon(Icon::Plus, &add).sends("do", &format!("add:{name}")).to_string();
            }
            let buttons = if buttons.is_empty() { buttons } else { format!("<p class=\"row-actions\">{buttons}</p>") };
            let kind = if field.kind == FieldType::Names { " data-name" } else { "" };
            let _ = write!(out, "<div class=\"draft-row\"{kind}>{body}{buttons}</div>");
        }
        if names {
            out += &help(name, field);
        } else if count < limit && !self.read_only {
            let add = Button::add(&format!("Add to {}", field.label)).sends("do", &format!("add:{name}"));
            let _ = write!(out, "<p>{add}</p>");
        }
        out + "</div>"
    }

    fn optional(&self, field: &Field) -> &'static str {
        if self.needed(field) { "" } else { " <span class=\"muted\">(optional)</span>" }
    }

    fn error(&self, path: &str) -> String {
        let problem = self.problems.iter().find(|p| p.field == path);
        problem.map_or_else(String::new, |p| format!("<p class=\"error\" id=\"e-{path}\">{}</p>", problem_text(p)))
    }

    fn control(&self, name: &str, path: &str, field: &Field, value: Option<&Value>) -> String {
        let error = self.error(path);
        let mut about = vec![];
        if !field.help.is_empty() {
            about.push(format!("h-{name}"));
        }
        if !error.is_empty() {
            about.push(format!("e-{path}"));
        }
        let mut attributes = format!(" id=\"f-{name}\" name=\"{name}\"{}", self.disabled());
        if !about.is_empty() {
            let _ = write!(attributes, " aria-describedby=\"{}\"", about.join(" "));
        }
        if !error.is_empty() {
            attributes += " aria-invalid=\"true\"";
        }
        if self.focus == Some(name) {
            attributes += " autofocus";
        }
        let text = value.and_then(Value::as_str).unwrap_or_default();
        let input = |kind: &str| {
            let most = field.max_chars.map(|n| format!(" maxlength=\"{n}\"")).unwrap_or_default();
            format!("<input type=\"{kind}\"{attributes}{most} value=\"{}\">", html_escape(text))
        };
        let control = match field.kind {
            FieldType::Lines => {
                format!("<textarea{attributes} rows=\"{}\">\n{}</textarea>", field.max_lines.unwrap_or(4).clamp(2, 6), html_escape(text))
            }
            FieldType::Date => input("date"),
            FieldType::Time => input("time"),
            FieldType::Number | FieldType::Money => input("text\" inputmode=\"decimal"),
            FieldType::Choice => {
                let options = field.options.iter().map(|o| (o.id.clone(), o.label.clone())).collect();
                select(&format!("{attributes} data-refresh"), options, text)
            }
            FieldType::Party => {
                let chosen = value.map(party_text).unwrap_or_default();
                select(&attributes, self.parties(), &chosen)
            }
            _ => input(match field.format {
                Some(Format::Email) => "email",
                Some(Format::Phone) => "tel",
                _ => "text",
            }),
        };
        let update = if field.kind == FieldType::Party && !self.read_only {
            Button::soft("Update the list of parties").sends("do", "refresh").to_string()
        } else {
            String::new()
        };
        format!(
            "<div class=\"field\"><label for=\"f-{name}\">{}{}</label>{}{control}{update}{error}</div>",
            html_escape(&field.label),
            self.optional(field),
            help(name, field)
        )
    }

    /// Each side of the proceeding, and each party on it.
    fn parties(&self) -> Vec<(String, String)> {
        let mut out = vec![];
        for (side, list) in SIDES {
            let all = match self.party_word(list) {
                Some(word) => format!("{word}s"),
                None => self.contract.shared(list).map_or(side, |f| f.label.as_str()).to_owned(),
            };
            out.push((side.to_owned(), format!("All {}", lower_first(&all))));
            for name in self.entered.proceeding.get(list).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                if !name.trim().is_empty() {
                    out.push((format!("{side}:{}", name.trim()), name.trim().to_owned()));
                }
            }
        }
        out
    }

    /// Keeps a value that does not apply now.
    fn hidden(&self, prefix: &str, field: &Field, value: Option<&Value>) -> String {
        let Some(value) = value else { return String::new() };
        let name = format!("{prefix}{}", field.key);
        let one = |name: String, value: &Value| {
            let text = if value.is_object() { party_text(value) } else { value.as_str().unwrap_or_default().to_owned() };
            format!("<input type=\"hidden\" name=\"{name}\" value=\"{}\"{}>", html_escape(&text), self.disabled())
        };
        match (field.kind, value.as_array()) {
            (FieldType::Names, Some(rows)) => rows.iter().enumerate().map(|(i, row)| one(format!("{name}.{i}"), row)).collect(),
            (FieldType::Records, Some(rows)) => rows
                .iter()
                .enumerate()
                .flat_map(|(i, row)| row.as_object().into_iter().flatten().map(move |(key, cell)| (i, key, cell)))
                .map(|(i, key, cell)| one(format!("{name}.{i}.{key}"), cell))
                .collect(),
            _ => one(name, value),
        }
    }

    /// Each value of the case that is different in `new`, as list items.
    pub fn changes(&self, new: &Self) -> String {
        let shown = |view: &Self, field: &Field| {
            let text = view.plain(field, view.entered.proceeding.get(&field.key));
            if text.is_empty() { "Empty".to_owned() } else { html_escape(&text) }
        };
        let row = |field: &Field| {
            let (old, new) = (shown(self, field), shown(new, field));
            (old != new).then(|| format!("<li>{}: <del>{old}</del> <ins>{new}</ins></li>", html_escape(&field.label)))
        };
        self.contract.proceeding_fields().filter_map(row).collect()
    }

    fn plain(&self, field: &Field, value: Option<&Value>) -> String {
        let Some(value) = value else { return String::new() };
        match field.kind {
            FieldType::Names => value.as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join("\n"),
            FieldType::Records => {
                let row = |row: &Value| {
                    field.columns.iter().map(|c| self.plain(c, row.get(&c.key))).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n")
                };
                value.as_array().into_iter().flatten().map(row).collect::<Vec<_>>().join("\n\n")
            }
            FieldType::Choice => value.as_str().and_then(|id| field.option(id)).map(|o| o.label.clone()).unwrap_or_default(),
            FieldType::Party => {
                let chosen = party_text(value);
                self.parties().into_iter().find(|(id, _)| *id == chosen).map(|(_, words)| words).unwrap_or(chosen)
            }
            _ => value.as_str().unwrap_or_default().to_owned(),
        }
    }
}

fn select(attributes: &str, mut options: Vec<(String, String)>, chosen: &str) -> String {
    if !chosen.is_empty() && !options.iter().any(|(id, _)| id == chosen) {
        options.push((chosen.to_owned(), format!("{} (not available any more)", chosen.split_once(':').map_or(chosen, |(_, name)| name))));
    }
    let options: String = options
        .iter()
        .map(|(id, words)| {
            format!("<option value=\"{}\"{}>{}</option>", html_escape(id), if id == chosen { " selected" } else { "" }, html_escape(words))
        })
        .collect();
    format!("<select{attributes}><option value=\"\">Choose…</option>{options}</select>")
}

/// Fields that open and close together, as an item of a `setup-steps` list. `title`, `state` and `body` are HTML.
pub(super) fn step(id: &str, title: &str, state: &str, body: &str, open: bool) -> String {
    format!(
        "<li><details class=\"setup-step\" id=\"step-{id}\"{}><summary><span class=\"grow\">{title}</span>{state}</summary>\
         <div class=\"setup-step-body\">{body}</div></details></li>",
        if open { " open" } else { "" }
    )
}

/// A short fact at the end of a step's line.
pub(super) fn fact(words: &str) -> String {
    format!("<span class=\"step-fact\">{words}</span>")
}

/// How much of a group of fields has a value.
#[derive(Default)]
struct Filled {
    needed: usize,
    done: usize,
    any: bool,
    wrong: bool,
    open: bool,
}

impl Filled {
    fn state(&self) -> String {
        match self {
            Self { wrong: true, .. } => state_html("Needs attention", Icon::Warn, Tone::Warn),
            Self { needed, done, any, .. } if needed == done => {
                if *any {
                    state_html("Done", Icon::Check, Tone::Good)
                } else {
                    fact("Optional")
                }
            }
            Self { any: false, .. } => state_html("Not set up", Icon::Draft, Tone::Plain),
            Self { needed, done, .. } => fact(&format!("{done} of {needed}")),
        }
    }
}

fn help(name: &str, field: &Field) -> String {
    if field.help.is_empty() { String::new() } else { format!("<p class=\"muted\" id=\"h-{name}\">{}</p>", html_escape(&field.help)) }
}

fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|c| c.to_lowercase().chain(chars).collect()).unwrap_or_default()
}

/// The paragraphs that staff choose.
pub(super) fn choosable(template: &Template) -> impl Iterator<Item = &Block> {
    template.blocks.iter().filter(|b| matches!(b.include, Include::Suggested | Include::Optional))
}

/// The paragraphs that a new document starts with.
pub(super) fn suggested(template: &Template) -> BTreeSet<String> {
    template.blocks.iter().filter(|b| b.include == Include::Suggested).map(|b| b.slug.clone()).collect()
}

/// The fields that Apply could not change, each with the paragraph that has the old value.
pub(super) fn disconnected_list(contract: &Contract, template: &Template, fields: &[Disconnected]) -> String {
    let row = |d: &Disconnected| {
        let block =
            template.blocks.iter().find(|b| b.slug == d.block).map_or_else(|| "A paragraph".to_owned(), |b| block_label(template, contract, b));
        format!("<li><strong>{}</strong>, in: {}</li>", html_escape(&label(contract, Some(template), &d.field)), html_escape(&block))
    };
    fields.iter().map(row).collect()
}

/// A field that has a new value, in a paragraph that Apply could not change.
#[derive(Deserialize)]
pub(super) struct Disconnected {
    block: String,
    field: String,
}

/// The start of a paragraph, to name it.
fn block_label(template: &Template, contract: &Contract, block: &Block) -> String {
    const CHARS: usize = 90;
    let text = block_words(template, contract, block);
    if text.chars().count() > CHARS { format!("{}…", text.chars().take(CHARS).collect::<String>().trim_end()) } else { text }
}

/// The name of a paragraph, or all its words.
fn block_words(template: &Template, contract: &Contract, block: &Block) -> String {
    if let Some(label) = &block.label {
        return label.clone();
    }
    let text: String = block
        .text
        .iter()
        .map(|piece| match piece {
            Piece::Text(text) => text.clone(),
            Piece::Field(key) => format!("[{}]", label(contract, Some(template), key)),
        })
        .collect();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A case with one group of each state.
#[cfg(any(test, feature = "catalog"))]
pub(super) fn example() -> String {
    let Ok(contract) = Contract::load() else { return String::new() };
    let mut entered = Entered::default();
    entered.proceeding.insert("first_parties".into(), json!(["Synthetic Plaintiff One Inc."]));
    entered.proceeding.insert("second_parties".into(), json!(["Synthetic Defendant Ltd."]));
    entered.proceeding.insert("lawyer_name".into(), json!("Synthetic Lawyer"));
    let view = View {
        contract: &contract,
        template: None,
        entered: &entered,
        problems: &[],
        resolved: None,
        focus: Some("p.first_parties"),
        read_only: false,
    };
    format!(
        "<div class=\"draft-case\"><div><strong>Synthetic Plaintiff One Inc. v. Synthetic Defendant Ltd.</strong><span>SYN-0001</span></div>{}</div>\
         <ul class=\"setup-steps\">{}</ul>",
        Button::quiet("Change"),
        view.case_groups(("", ""))
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use linchpin_draft_contract::Release;

    fn library() -> (Contract, Release) {
        let contract = Contract::load().unwrap();
        let release = Release::embedded(&contract).unwrap();
        (contract, release)
    }

    fn pairs(items: &[(&str, &str)]) -> Vec<(String, String)> {
        items.iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())).collect()
    }

    /// The names and values that a browser sends for the form.
    fn sent(html: &str) -> Vec<(String, String)> {
        let plain = |text: &str| text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&");
        let attribute = |tag: &str, name: &str| tag.split_once(&format!(" {name}=\"")).map(|(_, rest)| plain(rest.split('"').next().unwrap()));
        let mut out = vec![];
        for part in html.split('<').skip(1) {
            let (tag, after) = part.split_once('>').unwrap();
            let Some(name) = attribute(tag, "name").filter(|name| name != "do") else {
                if tag.starts_with("option") && tag.ends_with(" selected") {
                    let value = attribute(tag, "value").unwrap();
                    if let Some((_, last)) = out.last_mut() {
                        *last = value;
                    }
                }
                continue;
            };
            let value = match tag.split(' ').next().unwrap() {
                "input" if tag.contains("type=\"checkbox\"") && !tag.contains(" checked") => continue,
                "input" => attribute(tag, "value").unwrap(),
                "textarea" => plain(after.strip_prefix('\n').unwrap()),
                _ => String::new(),
            };
            out.push((name, value));
        }
        out
    }

    fn filled(contract: &Contract, template: &Template) -> Entered {
        let mut entered = Entered { kept: choosable(template).map(|b| b.slug.clone()).collect(), ..Default::default() };
        let value = |f: &Field| match f.kind {
            FieldType::Choice => json!(f.options.last().unwrap().id),
            FieldType::Names => json!(["Zoë \"Q\" <b>&amp;", "شركة الاختبار"]),
            FieldType::Party => json!({"side": "first", "name": "شركة الاختبار"}),
            FieldType::Date => json!("2027-01-05"),
            FieldType::Time => json!("10:00"),
            FieldType::Number | FieldType::Money => json!("1000"),
            FieldType::Lines => json!("\nOne\nTwo <&>"),
            _ => json!("Synthetic 'text'"),
        };
        let full = |f: &Field| {
            if f.kind == FieldType::Records {
                let row: Map<String, Value> = f.columns.iter().map(|c| (c.key.clone(), value(c))).collect();
                json!([row, row])
            } else {
                value(f)
            }
        };
        entered.proceeding = contract.proceeding_fields().map(|f| (f.key.clone(), full(f))).collect();
        entered.details = template.own_fields().map(|f| (f.key.clone(), full(f))).collect();
        entered
    }

    #[test]
    fn every_value_of_every_document_survives_the_form() {
        let (contract, release) = library();
        assert!(release.offered().count() >= 6);
        for document in release.offered() {
            let template = &document.template;
            let mut entered = filled(&contract, template);
            // The other answers too, so each value is shown at least once and hidden at least once.
            for last in [true, false] {
                if !last {
                    for f in template.own_fields().filter(|f| f.kind == FieldType::Choice) {
                        entered.details.insert(f.key.clone(), json!(f.options[0].id));
                    }
                }
                let checked = check(&contract, template, &entered);
                let view = View {
                    contract: &contract,
                    template: Some(template),
                    entered: &entered,
                    problems: &checked.problems,
                    resolved: Some(&checked.resolved),
                    focus: None,
                    read_only: false,
                };
                let html = format!("{}{}{}", view.case_groups(("", "")), view.details(), view.paragraphs());
                let back = read(sent(&html), &contract, Some(template), &[]).unwrap();
                assert_eq!(back.entered, entered, "{}", template.slug);
            }
        }
    }

    #[test]
    fn an_unknown_or_repeated_name_is_refused() {
        let (contract, release) = library();
        let template = &release.offered().next().unwrap().template;
        let ok = |items: &[(&str, &str)]| read(pairs(items), &contract, Some(template), &["do"]).is_some();
        assert!(ok(&[("p.court_file_number", "1"), ("do", "refresh")]));
        for bad in [
            &[("p.unknown", "1")][..],
            &[("d.unknown", "1")],
            &[("k.unknown", "yes")],
            &[("other", "1")],
            &[("p.first_parties.1", "1")],
            &[("p.lawyer_for", "third")],
        ] {
            assert!(!ok(bad), "{bad:?}");
        }
        assert!(!ok(&[("p.court_file_number", "1"), ("p.court_file_number", "2")]));
    }

    #[test]
    fn blank_controls_are_omitted_but_a_submitted_row_keeps_its_place() {
        let (contract, _) = library();
        let fields = pairs(&[("p.lawyer_for", "  "), ("p.other_lawyers.0.email", ""), ("p.other_lawyers.1.email", "a@example.org")]);
        let form = read(fields, &contract, None, &[]).unwrap();
        assert!(!form.entered.proceeding.contains_key("lawyer_for"));
        assert_eq!(form.entered.proceeding["other_lawyers"], json!([{}, {"email": "a@example.org"}]));
    }

    #[test]
    fn rows_can_be_added_removed_and_moved() {
        let (contract, _) = library();
        let names = |items: &[&str]| items.iter().enumerate().map(|(i, n)| (format!("p.first_parties.{i}"), (*n).to_owned())).collect::<Vec<_>>();
        let run = |step: &str| {
            let mut form = read(names(&["A", "", "B", "C"]), &contract, None, &[]).unwrap().entered;
            let focus = form.step(&Step::parse(step).unwrap(), &contract, &[]).unwrap();
            form.compact();
            (form.proceeding["first_parties"].clone(), focus.unwrap())
        };
        assert_eq!(run("remove:p.first_parties:2"), (json!(["A", "C"]), "p.first_parties.2".to_owned()));
        assert_eq!(run("up:p.first_parties:3"), (json!(["A", "C", "B"]), "p.first_parties.2".to_owned()));
        assert_eq!(run("down:p.first_parties:2"), (json!(["A", "C", "B"]), "p.first_parties.3".to_owned()));
        assert_eq!(run("add:p.first_parties"), (json!(["A", "B", "C"]), "p.first_parties.3".to_owned()));
        let mut form = Entered::default();
        for bad in ["add:p.court_name", "add:d.first_parties", "add:first_parties"] {
            assert!(form.step(&Step::parse(bad).unwrap(), &contract, &[]).is_none(), "{bad}");
        }
        for bad in ["", "add", "remove:p.first_parties", "remove:p.first_parties:999", "delete:x:1", "up:a:1:2"] {
            assert!(Step::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn a_party_has_the_name_of_its_type_of_proceeding() {
        let (contract, _) = library();
        let show = |kind: Option<&str>| {
            let mut entered = Entered::default();
            entered.proceeding.insert("second_parties".into(), json!(["A", "B"]));
            if let Some(kind) = kind {
                entered.proceeding.insert("proceeding_type".into(), json!(kind));
            }
            View { contract: &contract, template: None, entered: &entered, problems: &[], resolved: None, focus: None, read_only: false }
                .case_groups(("", ""))
        };
        let action = show(Some("action"));
        for words in [">Plaintiff</label>", ">Defendant</label>", ">Defendant 2</label>", "Add defendant", ">All plaintiffs<"] {
            assert!(action.contains(words), "{words}: {action}");
        }
        for label in ["Move down: Defendant", "Move up: Defendant 2", "Remove: Defendant 2"] {
            assert!(action.contains(&format!(r#"aria-label="{label}" title="{label}""#)));
        }
        assert!(!action.contains("Plaintiffs or applicants"));
        assert!(show(Some("application")).contains(">Respondent 2</label>"));
        assert!(show(None).contains("Plaintiffs or applicants, 1"));
    }

    #[test]
    fn a_wrong_value_is_named_beside_its_field() {
        let (contract, release) = library();
        let template = &release.offered().next().unwrap().template;
        let form = read(pairs(&[("p.lawyer_email", "not an address"), ("p.court_file_number", "CV-1")]), &contract, Some(template), &[]).unwrap();
        let checked = check(&contract, template, &form.entered);
        assert_eq!(checked.problems.len(), 1);
        assert!(!checked.resolved.missing.is_empty());
        let view = View {
            contract: &contract,
            template: Some(template),
            entered: &form.entered,
            problems: &checked.problems,
            resolved: Some(&checked.resolved),
            focus: None,
            read_only: false,
        };
        let html = view.case_groups(("", ""));
        assert!(html.contains("id=\"e-lawyer_email\"") && html.contains("value=\"not an address\""));
        // The group with the wrong value is open, and only that one.
        assert!(html.contains("id=\"step-p-2\" open") && html.matches(" open>").count() == 1 && html.contains("Needs attention"), "{html}");
        assert!(problem_summary(&contract, Some(template), &checked.problems).contains("href=\"#f-p.lawyer_email\""));
        assert!(view.missing().contains("data-draft-go=\"f-p.first_parties\""), "{}", view.missing());
    }
}
