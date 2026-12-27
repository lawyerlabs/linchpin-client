//! The proceeding fields and document fields as HTML, and back.
//!
//! The contract and the template say which fields there are, so nothing here names one kind of
//! document. The server decides what applies. A value that does not apply stays in the form as a
//! hidden control, so staff can change an answer back.
//!
//! Control names: `p.<field>` for shared details, `d.<field>` for document details, with `.<row>`
//! for a list and `.<row>.<column>` for a table, and `k.<slug>` for a paragraph that staff choose.

use super::super::html_escape;
use super::super::ui::{Button, Message};
use linchpin_draft_contract::{Block, BlockKind, Contract, Field, FieldType, Format, Include, Piece, Problem, Resolved, SIDES, Template, Values};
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

fn read_group<'a>(prefix: &str, fields: impl Iterator<Item = &'a Field>, raw: &mut BTreeMap<String, String>) -> Option<Values> {
    let mut out = Values::new();
    for field in fields {
        let name = format!("{prefix}{}", field.key);
        let value = match field.kind {
            FieldType::Names => {
                let mut rows = vec![];
                while let Some(text) = raw.remove(&format!("{name}.{}", rows.len())) {
                    rows.push(Value::String(text));
                    if rows.len() > MAX_ROWS {
                        return None;
                    }
                }
                Value::Array(rows)
            }
            FieldType::Records => {
                let mut rows = vec![];
                loop {
                    let mut row = Map::new();
                    let mut found = false;
                    for column in &field.columns {
                        if let Some(text) = raw.remove(&format!("{name}.{}.{}", rows.len(), column.key)) {
                            found = true;
                            if let Some(value) = one(column, text)? {
                                row.insert(column.key.clone(), value);
                            }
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
                Value::Array(rows)
            }
            _ => match raw.remove(&name) {
                Some(text) => match one(field, text)? {
                    Some(value) => value,
                    None => continue,
                },
                None => continue,
            },
        };
        if value.as_array().is_none_or(|rows| !rows.is_empty()) {
            out.insert(field.key.clone(), value);
        }
    }
    Some(out)
}

/// One control as a value, or `Some(None)` when it is empty.
fn one(field: &Field, text: String) -> Option<Option<Value>> {
    let text = text.replace("\r\n", "\n");
    if text.trim().is_empty() {
        return Some(None);
    }
    if field.kind != FieldType::Party {
        return Some(Some(Value::String(text)));
    }
    let (side, name) = text.split_once(':').map_or((text.as_str(), None), |(side, name)| (side, Some(name)));
    if !SIDES.iter().any(|(known, _)| *known == side) {
        return None;
    }
    Some(Some(match name {
        Some(name) => json!({"side": side, "name": name}),
        None => json!({"side": side}),
    }))
}

fn party_text(value: &Value) -> String {
    let side = value["side"].as_str().unwrap_or_default();
    value["name"].as_str().map_or_else(|| side.to_owned(), |name| format!("{side}:{name}"))
}

impl Entered {
    /// Does the step, and gives the control that gets the focus. `None` for a list that the form does not have.
    pub fn step(&mut self, step: &Step, contract: &Contract, template: Option<&Template>) -> Option<Option<String>> {
        let (Step::Add(list) | Step::Remove(list, _) | Step::Up(list, _) | Step::Down(list, _)) = step else { return Some(None) };
        let (prefix, key) = list.split_once('.')?;
        let shared = prefix == "p";
        let field = if shared { contract.shared(key) } else { template.filter(|_| prefix == "d")?.own_fields().find(|f| f.key == key) };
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
    let Some(field) = field else { return "A field".to_owned() };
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
    /// The fields that documents share.
    pub fn shared(&self) -> String {
        let fixed = self.template.map(|t| &t.shared.fixed);
        let mut values = self.entered.proceeding.clone();
        for (key, id) in fixed.into_iter().flatten() {
            values.insert(key.clone(), json!(id));
        }
        let shown = self.contract.proceeding_shown(&values);
        let mut out = String::new();
        for group in &self.contract.proceeding {
            let fields: String = group
                .fields
                .iter()
                .map(|field| match fixed.and_then(|fixed| fixed.get(&field.key)) {
                    Some(id) => {
                        let answer = field.option(id).map_or(id.as_str(), |o| o.label.as_str());
                        let kept = self.hidden("p.", field, self.entered.proceeding.get(&field.key));
                        format!("<p>{}: <strong>{}</strong>. This document sets it.</p>{kept}", html_escape(&field.label), html_escape(answer))
                    }
                    None if shown.contains(field.key.as_str()) => self.field("p.", field, self.entered.proceeding.get(&field.key)),
                    None => self.hidden("p.", field, self.entered.proceeding.get(&field.key)),
                })
                .collect();
            out += &fieldset(&group.label, &fields);
        }
        out
    }

    /// The fields of this document.
    pub fn details(&self) -> String {
        let Some(template) = self.template else { return String::new() };
        let mut out = String::new();
        for group in &template.fields {
            let mut any = false;
            let fields: String = group
                .fields
                .iter()
                .map(|field| {
                    let value = self.entered.details.get(&field.key);
                    if self.resolved.is_none_or(|r| r.applies(&field.key)) {
                        any = true;
                        self.field("d.", field, value)
                    } else {
                        self.hidden("d.", field, value)
                    }
                })
                .collect();
            out += &if any { fieldset(&group.label, &fields) } else { fields };
        }
        out
    }

    /// The paragraphs that staff can add or take out.
    pub fn paragraphs(&self) -> String {
        let Some(template) = self.template else { return String::new() };
        let rows: String = choosable(template)
            .map(|block| {
                let on = if self.entered.kept.contains(&block.slug) { " checked" } else { "" };
                let kind = match (block.kind, &block.include) {
                    (BlockKind::Heading, _) => "Heading",
                    (BlockKind::Prompt, _) => "Prompt for you to replace",
                    (_, Include::Optional) => "Optional paragraph",
                    _ => "Suggested paragraph",
                };
                format!(
                    "<li><input type=\"checkbox\" id=\"k-{slug}\" name=\"k.{slug}\" value=\"yes\"{on}{}> <label for=\"k-{slug}\">{}<small>{kind}</small></label></li>",
                    self.disabled(),
                    html_escape(&block_label(template, self.contract, block)),
                    slug = block.slug,
                )
            })
            .collect();
        if rows.is_empty() { String::new() } else { fieldset("Suggested paragraphs", &format!("<ul class=\"draft-paragraphs\">{rows}</ul>")) }
    }

    /// The required values that have no answer.
    pub fn missing(&self) -> String {
        let missing = self.resolved.map(|r| r.missing.as_slice()).unwrap_or_default();
        if missing.is_empty() {
            return String::new();
        }
        let items: String = missing.iter().map(|path| format!("<li>{}</li>", html_escape(&label(self.contract, self.template, path)))).collect();
        format!("<div class=\"card\"><p><strong>Incomplete.</strong> These values are missing:</p><ul>{items}</ul></div>")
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

    /// A list, with buttons to add, remove and move a row.
    fn list(&self, name: &str, field: &Field, value: Option<&Value>) -> String {
        let rows = value.and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        let focused = self.focus.and_then(|f| f.strip_prefix(name)?.strip_prefix('.')?.split('.').next()?.parse::<usize>().ok());
        let limit = field.max_items.unwrap_or(1);
        let blank = !self.read_only
            && rows.len() < limit
            && (rows.is_empty() && field.kind == FieldType::Names || focused.is_some_and(|row| row >= rows.len()));
        let count = rows.len() + usize::from(blank);
        let list = html_escape(&field.label);
        let mut out = format!("<div class=\"draft-list\" id=\"f-{name}\"><h4>{list}{}</h4>{}", required(field), help(name, field));
        out += &self.error(&field.key);
        for row in 0..count {
            let value = rows.get(row);
            let at = format!("{name}.{row}");
            let path = format!("{}.{row}", field.key);
            let body: String = if field.kind == FieldType::Names {
                let one = Field {
                    label: format!("{}, {}", field.label, row + 1),
                    kind: FieldType::Text,
                    help: String::new(),
                    required: false,
                    ..field.clone()
                };
                self.control(&at, &path, &one, value)
            } else {
                field
                    .columns
                    .iter()
                    .map(|c| self.control(&format!("{at}.{}", c.key), &format!("{path}.{}", c.key), c, value.and_then(|v| v.get(&c.key))))
                    .collect()
            };
            let button = |step: &str, words: &str, on: bool| {
                if on && !self.read_only {
                    let button = if step == "remove" { Button::danger(words) } else { Button::soft(words) };
                    let button = button.sends("do", &format!("{step}:{name}:{row}")).named(&format!("{words}: {}, {}", field.label, row + 1));
                    format!("{button} ")
                } else {
                    String::new()
                }
            };
            let buttons =
                format!("{}{}{}", button("up", "Move up", row > 0), button("down", "Move down", row + 1 < count), button("remove", "Remove", true));
            let _ = write!(out, "<div class=\"draft-row\">{body}<p>{buttons}</p></div>");
        }
        if count < limit && !self.read_only {
            let _ = write!(
                out,
                "<p>{add_to_list}</p>",
                add_to_list = Button::soft(&format!("Add to {}", field.label)).sends("do", &format!("add:{name}"))
            );
        }
        out + "</div>"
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
            required(field),
            help(name, field)
        )
    }

    /// Each side of the proceeding, and each party on it.
    fn parties(&self) -> Vec<(String, String)> {
        let mut out = vec![];
        for (side, list) in SIDES {
            let all = self.contract.shared(list).map_or(side, |f| f.label.as_str());
            out.push((side.to_owned(), format!("All {}", lower_first(all))));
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

    /// Every value, in form order, for the review step.
    pub fn review(&self) -> String {
        let Some((template, resolved)) = self.template.zip(self.resolved) else { return String::new() };
        let mut rows = String::new();
        let mut add = |field: &Field, value: Option<&Value>, fixed: Option<&String>| {
            let shown = match fixed {
                Some(id) => field.option(id).map(|o| o.label.clone()).unwrap_or_default(),
                None => self.plain(field, value),
            };
            let gone = resolved.missing.iter().any(|path| path.split('.').next() == Some(field.key.as_str()));
            let shown = match (shown.is_empty(), gone) {
                (true, true) => "<strong>Missing</strong>".to_owned(),
                (true, false) => "Not given".to_owned(),
                (false, true) => format!("{}<br><strong>A value is missing or does not match the parties.</strong>", html_escape(&shown)),
                (false, false) => html_escape(&shown),
            };
            let _ = write!(rows, "<dt>{}</dt><dd class=\"plugin-value\">{shown}</dd>", html_escape(&field.label));
        };
        let mut values = self.entered.proceeding.clone();
        for (key, id) in &template.shared.fixed {
            values.insert(key.clone(), json!(id));
        }
        let shown = self.contract.proceeding_shown(&values);
        for field in self.contract.proceeding_fields().filter(|f| shown.contains(f.key.as_str())) {
            add(field, self.entered.proceeding.get(&field.key), template.shared.fixed.get(&field.key));
        }
        for field in template.own_fields().filter(|f| resolved.applies(&f.key)) {
            add(field, self.entered.details.get(&field.key), None);
        }
        let blocks: String = choosable(template)
            .filter(|b| self.entered.kept.contains(&b.slug))
            .map(|b| format!("<li>{}</li>", html_escape(&block_label(template, self.contract, b))))
            .collect();
        let blocks = if blocks.is_empty() { "<p>None.</p>".to_owned() } else { format!("<ul>{blocks}</ul>") };
        format!("<dl>{rows}</dl><h2>Suggested paragraphs that you chose</h2>{blocks}")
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

fn fieldset(label: &str, body: &str) -> String {
    format!("<fieldset class=\"draft-group\"><legend>{}</legend>{body}</fieldset>", html_escape(label))
}

fn required(field: &Field) -> &'static str {
    if field.required { "" } else { " <span class=\"muted\">(optional)</span>" }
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

fn block_label(template: &Template, contract: &Contract, block: &Block) -> String {
    const CHARS: usize = 90;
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
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() > CHARS { format!("{}…", text.chars().take(CHARS).collect::<String>().trim_end()) } else { text }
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
                let html = format!("{}{}{}", view.shared(), view.details(), view.paragraphs());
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
    fn rows_can_be_added_removed_and_moved() {
        let (contract, _) = library();
        let names = |items: &[&str]| items.iter().enumerate().map(|(i, n)| (format!("p.first_parties.{i}"), (*n).to_owned())).collect::<Vec<_>>();
        let run = |step: &str| {
            let mut form = read(names(&["A", "", "B", "C"]), &contract, None, &[]).unwrap().entered;
            let focus = form.step(&Step::parse(step).unwrap(), &contract, None).unwrap();
            form.compact();
            (form.proceeding["first_parties"].clone(), focus.unwrap())
        };
        assert_eq!(run("remove:p.first_parties:2"), (json!(["A", "C"]), "p.first_parties.2".to_owned()));
        assert_eq!(run("up:p.first_parties:3"), (json!(["A", "C", "B"]), "p.first_parties.2".to_owned()));
        assert_eq!(run("down:p.first_parties:2"), (json!(["A", "C", "B"]), "p.first_parties.3".to_owned()));
        assert_eq!(run("add:p.first_parties"), (json!(["A", "B", "C"]), "p.first_parties.3".to_owned()));
        let mut form = Entered::default();
        for bad in ["add:p.court_name", "add:d.first_parties", "add:first_parties"] {
            assert!(form.step(&Step::parse(bad).unwrap(), &contract, None).is_none(), "{bad}");
        }
        for bad in ["", "add", "remove:p.first_parties", "remove:p.first_parties:999", "delete:x:1", "up:a:1:2"] {
            assert!(Step::parse(bad).is_none(), "{bad}");
        }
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
        let html = view.shared();
        assert!(html.contains("id=\"e-lawyer_email\"") && html.contains("value=\"not an address\""));
        assert!(problem_summary(&contract, Some(template), &checked.problems).contains("href=\"#f-p.lawyer_email\""));
        assert!(view.missing().contains("Lawyer"));
    }
}
