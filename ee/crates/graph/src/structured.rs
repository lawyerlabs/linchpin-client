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
//! isolated in `ingest_event` and `ingest_card`. This is a
//! deliberately narrow parser, not full RFC 5545/6350 parsing:
//! only `VCALENDAR`/`VEVENT` (with `VTIMEZONE`/`VALARM` skipped
//! structurally) and top-level `VCARD`s are supported; other
//! calendar components (e.g. `VTODO`, `VJOURNAL`) are rejected.
//! Address parsing accepts only a restricted unescaped email subset;
//! any other address or address scheme is held for review and creates
//! no party.
//! Input is capped at 1 MiB (the shared parser default).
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
    /// Input exceeds the 1 MiB shared parser cap.
    TooLarge,
    Graph(GraphError),
}

impl std::fmt::Display for StructuredError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StructuredError::Parse => f.write_str("unparseable structured input"),
            StructuredError::TooLarge => f.write_str("structured input exceeds 1 MiB limit"),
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

fn valid_token(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// A parameter value is a comma list of items. Each item is either fully
/// quoted or has no quote.
fn valid_param_value(value: &str) -> bool {
    !value.is_empty()
        && split_outside_quotes(value, b',').into_iter().all(|item| match item.strip_prefix('"') {
            Some(rest) => rest.strip_suffix('"').is_some_and(|inner| !inner.contains('"')),
            None => !item.contains('"'),
        })
}

/// Properties this module reads. Their value encoding must be plain UTF-8.
const READ_PROPERTIES: [&str; 9] = ["BEGIN", "END", "DTSTART", "DTEND", "SUMMARY", "ORGANIZER", "ATTENDEE", "FN", "EMAIL"];

/// Encodings that cannot continue a value on an unindented line. After a
/// quoted-printable soft break, value text would read as a property.
const LINE_SAFE_ENCODINGS: [&str; 4] = ["B", "BASE64", "7BIT", "8BIT"];

/// Join continuation lines (leading space or tab) into logical lines,
/// each with its physical line range. Blank lines are skipped.
fn logical_lines(text: &str) -> Result<Vec<(String, usize, usize)>, StructuredError> {
    let mut out: Vec<(String, usize, usize)> = Vec::new();
    for (index, raw) in text.strip_prefix('\u{feff}').unwrap_or(text).lines().enumerate() {
        let line_no = index + 1;
        if raw.starts_with([' ', '\t']) {
            let Some((line, _, end)) = out.last_mut() else { return Err(StructuredError::Parse) };
            line.push_str(&raw[1..]); // Unfolding removes exactly one leading space/tab (RFC 5545/6350).
            *end = line_no;
        } else if !raw.trim().is_empty() {
            out.push((raw.to_owned(), line_no, line_no));
        }
    }
    Ok(out)
}

/// Unfold, then split each logical line into a property. Fail closed: a
/// line without an unquoted `:`, a continuation with no preceding line,
/// an empty property name, or a parameter without `=` is a parse error,
/// never skipped.
///
/// A `;` or `:` inside a quoted parameter value does not split the
/// line. Property names and parameter names must be nonempty ASCII
/// letters/digits/hyphens. Grouped properties are unsupported until
/// the shared parser can preserve their semantics. Parameter values
/// must be nonempty. Encoded values and non-UTF-8 charsets are
/// unsupported on [`READ_PROPERTIES`]. Other properties are never
/// decoded, and may use only the [`LINE_SAFE_ENCODINGS`].
fn unfold(text: &str) -> Result<Vec<Property>, StructuredError> {
    let mut out: Vec<Property> = Vec::new();
    for (line, start, end) in logical_lines(text)? {
        let raw = line.as_str();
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
        let Some(split) = split else { return Err(StructuredError::Parse) };
        let (head, value) = (&raw[..split], &raw[split + 1..]);
        let mut parts = split_outside_quotes(head, b';').into_iter();
        let raw_name = parts.next().unwrap_or_default();
        if !valid_token(raw_name) {
            return Err(StructuredError::Parse);
        }
        let name = raw_name.to_ascii_uppercase();
        let read = READ_PROPERTIES.contains(&name.as_str());
        let mut params = Vec::new();
        for part in parts {
            let Some((k, v)) = part.split_once('=') else { return Err(StructuredError::Parse) };
            let encoded = k.eq_ignore_ascii_case("ENCODING");
            if !valid_token(k)
                || !valid_param_value(v)
                || (read && (encoded || (k.eq_ignore_ascii_case("CHARSET") && !v.eq_ignore_ascii_case("UTF-8"))))
                || (encoded && !LINE_SAFE_ENCODINGS.iter().any(|safe| v.eq_ignore_ascii_case(safe)))
            {
                return Err(StructuredError::Parse);
            }
            params.push((k.to_ascii_uppercase(), v.to_owned()));
        }
        out.push(Property { name, params, value: value.to_owned(), start, end });
    }
    Ok(out)
}

const MAX_STRUCTURED_BYTES: usize = 1024 * 1024;

fn check_singletons(props: &[Property], names: &[&str]) -> Result<(), StructuredError> {
    for name in names {
        if props.iter().filter(|p| p.name == *name).count() > 1 {
            return Err(StructuredError::Parse);
        }
    }
    Ok(())
}

fn unescape(value: &str) -> Result<String, StructuredError> {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n' | 'N') => out.push('\n'),
                Some(c @ (',' | ';' | '\\')) => out.push(c),
                _ => return Err(StructuredError::Parse),
            }
        } else {
            out.push(ch);
        }
    }
    Ok(out)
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
    fn declared_type_matches(prop: &Property) -> bool {
        let types: Vec<_> = prop.params.iter().filter(|(name, _)| name == "VALUE").collect();
        match types.as_slice() {
            [] => true,
            [(_, value)] if value.eq_ignore_ascii_case("DATE") => parse_date(&prop.value).is_some(),
            [(_, value)] if value.eq_ignore_ascii_case("DATE-TIME") => {
                parse_datetime(&prop.value).is_some() || (!prop.value.ends_with('Z') && parse_datetime(&format!("{}Z", prop.value)).is_some())
            }
            _ => false,
        }
    }
    if !declared_type_matches(start) || end.is_some_and(|prop| !declared_type_matches(prop)) {
        return None;
    }
    if start.params.iter().any(|(k, _)| k == "TZID") || end.is_some_and(|p| p.params.iter().any(|(k, _)| k == "TZID")) {
        return None;
    }
    if let Some(start_day) = parse_date(&start.value) {
        return match end {
            None => Some(When::Day { date: start_day }),
            Some(end) => {
                let end_day = parse_date(&end.value)?;
                (end_day > start_day).then_some(When::Range { start: start_day, end: end_day.checked_sub_days(chrono::Days::new(1))? })
            }
        };
    }
    let is_utc = start.value.ends_with('Z');
    let at = if is_utc { parse_datetime(&start.value)? } else { parse_datetime(&format!("{}Z", start.value))? };
    if let Some(end) = end {
        if end.value.ends_with('Z') != is_utc {
            return None;
        }
        let end_at = if is_utc { parse_datetime(&end.value)? } else { parse_datetime(&format!("{}Z", end.value))? };
        if end_at <= at {
            return None;
        }
    }
    if is_utc { Some(When::Exact { at }) } else { Some(When::Day { date: at.date_naive() }) }
}

/// Conservative address subset; unsupported address syntax is rejected.
fn address_of(value: &str) -> Option<String> {
    let value = value.trim();
    let addr = if value.get(..7).is_some_and(|prefix| prefix.eq_ignore_ascii_case("mailto:")) { &value[7..] } else { value };
    let (local, domain) = addr.split_once('@')?;
    if local.is_empty()
        || domain.is_empty()
        || local.starts_with('.')
        || local.ends_with('.')
        || local.contains("..")
        || !local.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'+' | b'-'))
        || domain.split('.').any(|label| {
            label.is_empty() || label.starts_with('-') || label.ends_with('-') || !label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return None;
    }
    Some(addr.to_lowercase())
}

/// Text properties this module reads may carry a language, a UTF-8
/// charset (checked in [`unfold`]) and the parameters in `extra`, each once.
fn plain_text_params(prop: &Property, extra: &[&str]) -> bool {
    prop.params.iter().enumerate().all(|(i, (key, _))| {
        (matches!(key.as_str(), "LANGUAGE" | "CHARSET") || extra.contains(&key.as_str())) && prop.params[..i].iter().all(|(seen, _)| seen != key)
    })
}

/// Hold one unsupported address for review; the rest of the file is kept.
fn hold_address(graph: &mut Graph, source: &Id, prop: &Property) {
    graph.abstentions.push(Abstention {
        reason: AbstentionReason::Unparseable,
        what: format!("{} address", prop.name),
        mentions: vec![line_mention(source, prop.start, prop.end, &prop.value)],
    });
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
    if bytes.len() > MAX_STRUCTURED_BYTES {
        return Err(StructuredError::TooLarge);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| StructuredError::Parse)?;
    // Validate the full component tree before any graph mutation, so a
    // malformed file cannot leave partial facts behind.
    let events = collect_ics_events(&unfold(text)?).ok_or(StructuredError::Parse)?;
    for props in &events {
        check_singletons(props, &["DTSTART", "DTEND", "SUMMARY", "ORGANIZER"])?;
    }
    // Stage mutations on a clone; commit only if every event ingests.
    let mut staged = graph.clone();
    let source_id = staged.add_source(Source::new(SourceKind::Calendar, path, &hash_of(bytes)))?;
    for props in &events {
        ingest_event(&mut staged, &source_id, props)?;
    }
    *graph = staged;
    Ok(source_id)
}

/// Collect only properties directly inside each `VEVENT` (nested
/// subcomponents such as `VALARM` are skipped structurally). `None` on
/// any mismatched, stray, nested-target or unclosed boundary, a
/// `VEVENT` outside `VCALENDAR`, or no event.
fn collect_ics_events(properties: &[Property]) -> Option<Vec<Vec<Property>>> {
    let mut stack: Vec<String> = Vec::new();
    let mut events: Vec<Vec<Property>> = Vec::new();
    let mut current: Vec<Property> = Vec::new();
    let mut closed_root = false;
    for prop in properties {
        match prop.name.as_str() {
            "BEGIN" => {
                if !prop.params.is_empty() {
                    return None;
                }
                let value = prop.value.to_ascii_uppercase();
                if stack.is_empty() {
                    if closed_root || value != "VCALENDAR" {
                        return None;
                    }
                } else if stack.last().map(String::as_str) == Some("VCALENDAR") {
                    if value != "VEVENT" && value != "VTIMEZONE" {
                        return None;
                    }
                    if value == "VEVENT" {
                        current = Vec::new();
                    }
                } else if stack.last().map(String::as_str) == Some("VEVENT") {
                    // Only alarms are supported as nested event components.
                    if value != "VALARM" {
                        return None;
                    }
                } else if stack.last().map(String::as_str) == Some("VTIMEZONE") {
                    if !matches!(value.as_str(), "STANDARD" | "DAYLIGHT") {
                        return None;
                    }
                } else {
                    return None; // BEGIN inside a nested subcomponent
                }
                stack.push(value);
            }
            "END" => {
                if !prop.params.is_empty() {
                    return None;
                }
                let value = prop.value.to_ascii_uppercase();
                if stack.pop().as_deref() != Some(value.as_str()) {
                    return None;
                }
                if value == "VEVENT" {
                    events.push(std::mem::take(&mut current));
                } else if value == "VCALENDAR" {
                    closed_root = true;
                }
            }
            _ => {
                if stack.is_empty() {
                    return None;
                }
                // Only direct VEVENT properties feed facts; VCALENDAR and
                // nested-subcomponent properties are ignored.
                if stack.len() == 2 && stack[1] == "VEVENT" {
                    current.push(prop.clone());
                }
            }
        }
    }
    if !stack.is_empty() || !closed_root || events.is_empty() {
        return None;
    }
    Some(events)
}

fn ingest_event(graph: &mut Graph, source: &Id, props: &[Property]) -> Result<(), StructuredError> {
    // Singletons pre-validated in `ingest_ics` before staging.
    let find = |name: &str| props.iter().find(|p| p.name == name);
    // ALTREP must be a quoted URI: an unquoted one splits at its own colon.
    if find("SUMMARY")
        .is_some_and(|p| !plain_text_params(p, &["ALTREP"]) || p.params.iter().any(|(key, value)| key == "ALTREP" && !value.starts_with('"')))
    {
        return Err(StructuredError::Parse);
    }
    let summary = find("SUMMARY").map(|p| unescape(&p.value)).transpose()?;
    let label = summary.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "Calendar event".to_owned());

    for prop in props.iter().filter(|p| p.name == "ORGANIZER" || p.name == "ATTENDEE") {
        let mailto = prop.value.get(..7).is_some_and(|prefix| prefix.eq_ignore_ascii_case("mailto:"));
        match address_of(&prop.value).filter(|_| mailto) {
            Some(address) => add_party(graph, source, prop, &address)?,
            None => hold_address(graph, source, prop),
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
/// without an email become parties keyed by `FN`. An unsupported address
/// is held for review. Returns the new source id and one [`ContactCard`]
/// per card with a usable name or address, for
/// [`crate::resolve::apply_contacts`].
pub fn ingest_vcf(graph: &mut Graph, path: &str, bytes: &[u8]) -> Result<(Id, Vec<ContactCard>), StructuredError> {
    if bytes.len() > MAX_STRUCTURED_BYTES {
        return Err(StructuredError::TooLarge);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| StructuredError::Parse)?;
    // Validate all cards before any graph mutation (see `ingest_ics`).
    let collected = collect_vcf_cards(&unfold(text)?).ok_or(StructuredError::Parse)?;
    for props in &collected {
        check_singletons(props, &["FN"])?;
    }
    let mut staged = graph.clone();
    let source_id = staged.add_source(Source::new(SourceKind::Contact, path, &hash_of(bytes)))?;
    let mut cards = Vec::new();
    for props in &collected {
        cards.extend(ingest_card(&mut staged, &source_id, props)?);
    }
    *graph = staged;
    Ok((source_id, cards))
}

/// Collect only properties directly inside top-level `VCARD`s. `None`
/// on any nested/mismatched/stray/unclosed boundary or property
/// outside a card; nested cards are unsupported, not flattened.
fn collect_vcf_cards(properties: &[Property]) -> Option<Vec<Vec<Property>>> {
    let mut cards: Vec<Vec<Property>> = Vec::new();
    let mut current: Option<Vec<Property>> = None;
    for prop in properties {
        match prop.name.as_str() {
            "BEGIN" => {
                if !prop.params.is_empty() || current.is_some() || !prop.value.eq_ignore_ascii_case("VCARD") {
                    return None;
                }
                current = Some(Vec::new());
            }
            "END" => {
                if !prop.params.is_empty() {
                    return None;
                }
                let done = current.take()?;
                if !prop.value.eq_ignore_ascii_case("VCARD") {
                    return None;
                }
                cards.push(done);
            }
            _ => current.as_mut()?.push(prop.clone()),
        }
    }
    if current.is_some() || cards.is_empty() {
        return None;
    }
    Some(cards)
}

fn ingest_card(graph: &mut Graph, source: &Id, props: &[Property]) -> Result<Option<ContactCard>, StructuredError> {
    // FN singleton pre-validated in `ingest_vcf` before staging.
    let fn_prop = props.iter().find(|p| p.name == "FN");
    if fn_prop.is_some_and(|p| !plain_text_params(p, &[])) {
        return Err(StructuredError::Parse);
    }
    let name = fn_prop.map(|p| unescape(&p.value)).transpose()?.unwrap_or_default();
    let emails: Vec<&Property> = props.iter().filter(|p| p.name == "EMAIL").collect();
    for prop in emails.iter().filter(|p| address_of(&p.value).is_none()) {
        hold_address(graph, source, prop);
    }
    let addresses: Vec<String> = emails.iter().filter_map(|p| address_of(&p.value)).collect();
    // A card with neither a usable FN nor a usable EMAIL has no anchor;
    // never invent a line-1 one.
    let anchor = fn_prop.filter(|_| !name.trim().is_empty()).or_else(|| emails.iter().copied().find(|p| address_of(&p.value).is_some()));
    let Some(anchor) = anchor else {
        // A card whose only address was held is skipped, not fatal.
        return if emails.is_empty() { Err(StructuredError::Parse) } else { Ok(None) };
    };
    let mention = line_mention(source, anchor.start, anchor.end, &anchor.value);
    if addresses.is_empty() {
        if !name.trim().is_empty() {
            // No email merge key: keep this card occurrence distinct from
            // other same-name cards, and flag the shared name for review.
            let key = Id(format!("occurrence:{}:{}", source.0, anchor.start));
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
    Ok(Some(ContactCard { name, addresses, mention }))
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
