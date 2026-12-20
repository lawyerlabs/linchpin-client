//! Secondary structured adapters: `.ics` calendars, `.vcf` contacts,
//! caller-parsed CSV records and caller-supplied spreadsheet cells.
//! All deterministic, no model.
//!
//! Parser boundary (AGENTS.md rule 9): reusable format parsers belong
//! in `linchpin-libs`, not in this crate, and this crate takes no new
//! `linchpin-libs` pin. CSV is therefore caller-parsed: the caller
//! supplies [`CsvRecord`]s (parsed fields plus exact physical line
//! ranges) and this module only maps them to graph facts, as it does
//! for caller-converted [`SheetCell`]s and attachment pages. Moving
//! CSV parsing into `linchpin-libs` and pinning it is a follow-up
//! PR; until then no CSV parser lives here. Direct CSV ingestion
//! (`bytes` -> graph) is therefore unavailable: no approved reusable
//! CSV parser exists in this workspace (no `linchpin-libs` dependency
//! or pin at all, and no `csv` crate in `Cargo.lock`), and adding one
//! here would violate rule 9. The precise prerequisite is: (1) a CSV
//! parser merged on `lawyerlabs/linchpin-libs` `main` returning, per
//! record, parsed fields, the 1-based physical start/end line range
//! and the raw record text, handling BOM, LF/CRLF, quoted fields,
//! `\"\"` escapes and embedded newlines, and rejecting an
//! unterminated quote; (2) a separate pin PR adding it as a
//! `workspace.dependencies` entry at that merged `rev` (all
//! `linchpin-libs` crates at one `rev`), updating `Cargo.lock`; then
//! (3) a thin `ingest_csv` here that only parses and delegates to
//! [`ingest_csv_records`], hashing the bytes itself. A crates.io
//! `csv` dependency is not a shortcut: rule 26 requires its licence
//! to be on the Craft allowlist, which is not established in this
//! repo, and rule 9 still puts the parser in `linchpin-libs`. No
//! `doc-convert` pin is involved: this crate does not depend on it.
//! ICS/VCF unfolding below
//! only locates property lines for evidence; graph mapping is
//! isolated in `ingest_event` and `ingest_card`.
//!
//! Facts cite [`Locator::Lines`] for ICS/VCF/CSV and
//! [`Locator::Cell`] for sheets. Line numbers are 1-based physical
//! lines of the raw input; cell rows and columns are 1-based, as
//! spreadsheets display them. An ICS invitation is not attendance:
//! ORGANIZER/ATTENDEE lines create parties citing their own line
//! only, never `attended` relations or event participants.

use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, TimeZone, Utc};
use sha2::{Digest, Sha256};

use crate::resolve::ContactCard;
use crate::{Abstention, AbstentionReason, Added, Graph, GraphError, Id, Locator, Mention, Provenance, Source, SourceKind, When};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StructuredError {
    /// The input did not parse as the expected format.
    Parse,
    Graph(GraphError),
}

impl std::fmt::Display for StructuredError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StructuredError::Parse => f.write_str("unparseable structured input"),
            StructuredError::Graph(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for StructuredError {}

impl From<GraphError> for StructuredError {
    fn from(e: GraphError) -> Self {
        StructuredError::Graph(e)
    }
}

fn hash_of(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn line_mention(source: &Id, start: usize, end: usize, text: &str) -> Mention {
    Mention {
        source: source.clone(),
        locator: Locator::Lines { start, end },
        text: text.to_owned(),
        provenance: Provenance::NativeText,
        confidence: None,
    }
}

/// One unfolded property: `NAME;PARAM=...:value`, with its 1-based
/// physical line range in the raw input.
#[derive(Debug, Clone, PartialEq)]
struct Property {
    name: String,
    params: Vec<(String, String)>,
    value: String,
    start: usize,
    end: usize,
}

fn split_outside_quotes(text: &str, delim: u8) -> Vec<&str> {
    let mut out = Vec::new();
    let mut in_quotes = false;
    let mut start = 0;
    for (i, b) in text.bytes().enumerate() {
        if b == b'"' {
            in_quotes = !in_quotes;
        } else if b == delim && !in_quotes {
            out.push(&text[start..i]);
            start = i + 1;
        }
    }
    out.push(&text[start..]);
    out
}

/// Unfold continuation lines (leading space or tab) and split into
/// properties. Lines without an unquoted `:` are skipped.
fn unfold(text: &str) -> Vec<Property> {
    let mut out: Vec<Property> = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let line_no = index + 1;
        if raw.starts_with([' ', '\t'])
            && let Some(last) = out.last_mut()
        {
            last.value.push_str(&raw[1..]); // Unfolding removes exactly one leading space/tab (RFC 5545/6350).
            last.end = line_no;
            continue;
        }
        // Split at the first colon outside double quotes, so a quoted
        // parameter such as CN="Jane: Legal" does not become the value.
        let mut in_quotes = false;
        let split = raw.bytes().position(|b| {
            if b == b'"' {
                in_quotes = !in_quotes;
                false
            } else {
                b == b':' && !in_quotes
            }
        });
        let Some(split) = split else { continue };
        let (head, value) = (&raw[..split], &raw[split + 1..]);
        let mut parts = split_outside_quotes(head, b';').into_iter();
        let Some(name) = parts.next() else { continue };
        let params = parts.filter_map(|p| p.split_once('=')).map(|(k, v)| (k.to_ascii_uppercase(), v.to_owned())).collect();
        out.push(Property { name: name.trim().to_ascii_uppercase(), params, value: value.to_owned(), start: line_no, end: line_no });
    }
    out
}

fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n' | 'N') => out.push('\n'),
                Some(c) => out.push(c),
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn parse_date(value: &str) -> Option<NaiveDate> {
    let digits: Vec<u8> = value.bytes().filter(u8::is_ascii_digit).collect();
    if digits.len() != 8 || !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    NaiveDate::from_ymd_opt(value[0..4].parse::<i32>().ok()?, value[4..6].parse::<u32>().ok()?, value[6..8].parse::<u32>().ok()?)
}

fn parse_datetime(value: &str) -> Option<DateTime<FixedOffset>> {
    let (local, utc) = value.strip_suffix('Z').map_or((value, false), |v| (v, true));
    let digits: Vec<u8> = local.bytes().filter(u8::is_ascii_digit).collect();
    if digits.len() != 14 || local.len() != 15 || local.as_bytes().get(8) != Some(&b'T') {
        return None;
    }
    let naive = NaiveDateTime::new(
        NaiveDate::from_ymd_opt(local[0..4].parse::<i32>().ok()?, local[4..6].parse::<u32>().ok()?, local[6..8].parse::<u32>().ok()?)?,
        chrono::NaiveTime::from_hms_opt(local[9..11].parse::<u32>().ok()?, local[11..13].parse::<u32>().ok()?, local[13..15].parse::<u32>().ok()?)?,
    );
    if utc {
        return Some(Utc.from_utc_datetime(&naive).with_timezone(&FixedOffset::east_opt(0)?));
    }
    None
}

/// When for a DTSTART/DTEND pair. Date-only values give a `Day`, or a
/// `Range` whose end is the day before the (exclusive) DTEND. A `Z`
/// datetime is `Exact` in UTC; a floating datetime has no offset, so only
/// its day is recorded. `TZID` values return `None`: the offset is not
/// known, and the event is held rather than guessed.
fn when_for(start: &Property, end: Option<&Property>) -> Option<When> {
    if start.params.iter().any(|(k, _)| k == "TZID") {
        return None;
    }
    if let Some(at) = parse_datetime(&start.value) {
        return Some(When::Exact { at });
    }
    if let Some(start_day) = parse_date(&start.value) {
        return Some(match end.filter(|e| !e.params.iter().any(|(k, _)| k == "TZID")).and_then(|e| parse_date(&e.value)) {
            Some(end_day) if end_day > start_day => When::Range { start: start_day, end: end_day.checked_sub_days(chrono::Days::new(1))? },
            _ => When::Day { date: start_day },
        });
    }
    // Floating datetime: keep the day, drop the unknown-offset time.
    let day = parse_datetime(&format!("{}Z", start.value.trim_end_matches('Z'))).map(|at| at.date_naive());
    day.map(|date| When::Day { date })
}

/// Address from a `mailto:` value, lowercased; `None` when empty.
fn address_of(value: &str) -> Option<String> {
    let addr = value.trim().strip_prefix("mailto:").unwrap_or(value.trim()).trim().to_lowercase();
    (!addr.is_empty()).then_some(addr)
}

fn add_party(graph: &mut Graph, source: &Id, prop: &Property, address: &str) -> Result<(), StructuredError> {
    let _ = graph.add_entity("party", address, vec![line_mention(source, prop.start, prop.end, &prop.value)])?;
    Ok(())
}

/// Ingest one `.ics` file: each `VEVENT` becomes an event, and
/// ORGANIZER/ATTENDEE addresses become parties citing their own
/// property line. Invitations do not prove attendance, so no
/// `attended` relation or event participant is recorded.
/// Events with a missing, unparseable or `TZID` start are held as
/// abstentions. Returns the new source id.
pub fn ingest_ics(graph: &mut Graph, path: &str, bytes: &[u8]) -> Result<Id, StructuredError> {
    let text = std::str::from_utf8(bytes).map_err(|_| StructuredError::Parse)?;
    let properties = unfold(text);
    if !properties.iter().any(|p| p.name == "BEGIN" && p.value.eq_ignore_ascii_case("VEVENT")) {
        return Err(StructuredError::Parse);
    }
    let source_id = graph.add_source(Source::new(SourceKind::Calendar, path, &hash_of(bytes)))?;

    let mut in_event = false;
    let mut current: Vec<Property> = Vec::new();
    for prop in properties {
        match prop.name.as_str() {
            "BEGIN" if prop.value.eq_ignore_ascii_case("VEVENT") => {
                in_event = true;
                current = Vec::new();
            }
            "END" if prop.value.eq_ignore_ascii_case("VEVENT") => {
                if in_event {
                    ingest_event(graph, &source_id, &current)?;
                }
                in_event = false;
                current = Vec::new();
            }
            _ if in_event => current.push(prop),
            _ => {}
        }
    }
    Ok(source_id)
}

fn ingest_event(graph: &mut Graph, source: &Id, props: &[Property]) -> Result<(), StructuredError> {
    let find = |name: &str| props.iter().find(|p| p.name == name);
    let summary = find("SUMMARY").map(|p| unescape(&p.value));
    let label = summary.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "Calendar event".to_owned());

    for prop in props.iter().filter(|p| p.name == "ORGANIZER" || p.name == "ATTENDEE") {
        if let Some(address) = address_of(&prop.value) {
            add_party(graph, source, prop, &address)?;
        }
    }

    let Some(start) = find("DTSTART") else {
        graph.abstentions.push(Abstention { reason: AbstentionReason::NotFound, what: label, mentions: Vec::new() });
        return Ok(());
    };
    let mention = line_mention(source, start.start, start.end, &start.value);
    match when_for(start, find("DTEND")) {
        Some(when) => {
            let mut mentions = vec![mention];
            for prop in find("SUMMARY").into_iter().chain(find("DTEND").filter(|_| matches!(when, When::Range { .. }))) {
                mentions.push(line_mention(source, prop.start, prop.end, &prop.value));
            }
            graph.add_event(&label, when, Vec::new(), mentions)?;
            Ok(())
        }
        None => {
            graph.abstentions.push(Abstention { reason: AbstentionReason::Unparseable, what: label, mentions: vec![mention] });
            Ok(())
        }
    }
}

/// Ingest one `.vcf` file: each card's `EMAIL` addresses become party
/// entities keyed by lowercase address, with `FN` as an alias. Cards
/// without an email become parties keyed by `FN`. Returns the new source
/// id and one [`ContactCard`] per card, for [`crate::resolve::apply_contacts`].
pub fn ingest_vcf(graph: &mut Graph, path: &str, bytes: &[u8]) -> Result<(Id, Vec<ContactCard>), StructuredError> {
    let text = std::str::from_utf8(bytes).map_err(|_| StructuredError::Parse)?;
    let properties = unfold(text);
    if !properties.iter().any(|p| p.name == "BEGIN" && p.value.eq_ignore_ascii_case("VCARD")) {
        return Err(StructuredError::Parse);
    }
    let source_id = graph.add_source(Source::new(SourceKind::Contact, path, &hash_of(bytes)))?;

    let mut cards = Vec::new();
    let mut in_card = false;
    let mut current: Vec<Property> = Vec::new();
    for prop in properties {
        match prop.name.as_str() {
            "BEGIN" if prop.value.eq_ignore_ascii_case("VCARD") => {
                in_card = true;
                current = Vec::new();
            }
            "END" if prop.value.eq_ignore_ascii_case("VCARD") => {
                if in_card {
                    cards.push(ingest_card(graph, &source_id, &current)?);
                }
                in_card = false;
                current = Vec::new();
            }
            _ if in_card => current.push(prop),
            _ => {}
        }
    }
    Ok((source_id, cards))
}

fn ingest_card(graph: &mut Graph, source: &Id, props: &[Property]) -> Result<ContactCard, StructuredError> {
    let name = props.iter().find(|p| p.name == "FN").map(|p| unescape(&p.value)).unwrap_or_default();
    let emails: Vec<&Property> = props.iter().filter(|p| p.name == "EMAIL").collect();
    let addresses: Vec<String> = emails.iter().filter_map(|p| address_of(&p.value)).collect();
    let anchor = props.iter().find(|p| p.name == "FN").or_else(|| emails.first().copied()).cloned();
    let mention = anchor.as_ref().map(|p| line_mention(source, p.start, p.end, &p.value)).unwrap_or_else(|| line_mention(source, 1, 1, ""));
    if addresses.is_empty() {
        if !name.trim().is_empty() {
            // No email merge key: keep this card occurrence distinct from
            // other same-name cards, and flag the shared name for review.
            let key = Id(format!("occurrence:{}:{}", source.0, anchor.as_ref().map_or(0, |p| p.start)));
            if let Added::Recorded(id) = graph.add_entity_unique("party", &name, &key, vec![mention.clone()])? {
                graph.add_alias(&id, &name)?;
            }
        }
    } else {
        for prop in emails {
            let Some(address) = address_of(&prop.value) else { continue };
            let added = graph.add_entity("party", &address, vec![line_mention(source, prop.start, prop.end, &prop.value)])?;
            if let Added::Recorded(id) = added {
                graph.add_alias(&id, &name)?;
            }
        }
    }
    Ok(ContactCard { name, addresses, mention })
}

/// One parsed CSV record, supplied by the caller. `fields` are the
/// parsed fields; `start_line`/`end_line` are the record's 1-based
/// physical line range in the raw input (a quoted field may span
/// lines); `raw` is the record text as cited by mentions.
#[derive(Debug, Clone, PartialEq)]
pub struct CsvRecord {
    pub start_line: usize,
    pub end_line: usize,
    pub fields: Vec<String>,
    pub raw: String,
}

/// One [`Mention`] per non-blank CSV record, citing its line range.
/// Provenance is `NativeText`.
pub fn csv_mentions(source: &Id, records: &[CsvRecord]) -> Vec<Mention> {
    records.iter().filter(|r| !r.raw.trim().is_empty()).map(|r| line_mention(source, r.start_line, r.end_line, &r.raw)).collect()
}

/// Ingest one caller-parsed CSV: registers a `Sheet` source under the
/// caller's content hash and a `document` entity named by path,
/// citing each record by its supplied line range, including a final
/// record with no trailing newline. No entities or events are
/// inferred from the contents; that needs a model or a firm-defined
/// mapping (later steps). Returns the new source id.
pub fn ingest_csv_records(graph: &mut Graph, path: &str, content_hash: &str, records: &[CsvRecord]) -> Result<Id, StructuredError> {
    let source = Source::new(SourceKind::Sheet, path, content_hash);
    let mentions = csv_mentions(&source.id, records);
    if mentions.is_empty() {
        return Err(StructuredError::Graph(GraphError::NoMention));
    }
    let source_id = graph.add_source(source)?;
    match graph.add_entity("document", path, mentions)? {
        Added::Recorded(_) => Ok(source_id),
        Added::Held(_) => Err(StructuredError::Graph(GraphError::NoMention)),
    }
}

/// One caller-converted spreadsheet cell. `row` and `col` are 1-based,
/// as spreadsheets display them.
#[derive(Debug, Clone, PartialEq)]
pub struct SheetCell {
    pub sheet: String,
    pub row: usize,
    pub col: usize,
    pub value: String,
}

/// One [`Mention`] per non-empty cell, citing `Cell`. Provenance is
/// `NativeText`.
pub fn cell_mentions(source: &Id, cells: &[SheetCell]) -> Vec<Mention> {
    cells
        .iter()
        .filter(|c| !c.value.trim().is_empty())
        .map(|c| Mention {
            source: source.clone(),
            locator: Locator::Cell { sheet: c.sheet.clone(), row: c.row, col: c.col },
            text: c.value.clone(),
            provenance: Provenance::NativeText,
            confidence: None,
        })
        .collect()
}

/// Record a caller-converted spreadsheet: registers a `Sheet` source
/// under the caller's content hash and a `document` entity named by
/// path, citing each cell. No entities or events are inferred.
/// Returns the new source id.
pub fn ingest_sheet(graph: &mut Graph, path: &str, content_hash: &str, cells: &[SheetCell]) -> Result<Id, StructuredError> {
    let source = Source::new(SourceKind::Sheet, path, content_hash);
    let mentions = cell_mentions(&source.id, cells);
    if mentions.is_empty() {
        return Err(StructuredError::Graph(GraphError::NoMention));
    }
    let source_id = graph.add_source(source)?;
    match graph.add_entity("document", path, mentions)? {
        Added::Recorded(_) => Ok(source_id),
        Added::Held(_) => Err(StructuredError::Graph(GraphError::NoMention)),
    }
}
