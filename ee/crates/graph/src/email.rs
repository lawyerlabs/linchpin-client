//! `.eml` adapter: headers, parties, relations and the sent event, with
//! threading. Body text and attachments are exposed for later steps; quoted
//! reply text creates no facts.

use std::collections::BTreeSet;

use chrono::{DateTime, FixedOffset, NaiveDateTime, TimeZone};
use mail_parser::{HeaderName, Message, MessageParser, MimeHeaders};
use sha2::{Digest, Sha256};

use crate::{Abstention, AbstentionReason, Added, Graph, GraphError, Id, Locator, Mention, Provenance, Source, SourceKind, When};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EmailError {
    /// The bytes did not parse as a message.
    Parse,
    Graph(GraphError),
}

impl std::fmt::Display for EmailError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EmailError::Parse => f.write_str("unparseable .eml message"),
            EmailError::Graph(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for EmailError {}

impl From<GraphError> for EmailError {
    fn from(e: GraphError) -> Self {
        EmailError::Graph(e)
    }
}

fn parse(bytes: &[u8]) -> Result<Message<'_>, EmailError> {
    MessageParser::default().parse(bytes).ok_or(EmailError::Parse)
}

fn mention(source: &Id, header: &str, text: &str) -> Mention {
    Mention {
        source: source.clone(),
        locator: Locator::Header { name: header.to_owned() },
        text: text.to_owned(),
        provenance: Provenance::Header,
        confidence: None,
    }
}

/// All `<...>` tokens in a raw header value, in order.
fn bracketed_ids(raw: &str) -> Vec<String> {
    let mut ids = Vec::new();
    let mut rest = raw;
    while let Some(start) = rest.find('<') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('>') else { break };
        let id = after[..end].trim();
        if !id.is_empty() {
            ids.push(id.to_owned());
        }
        rest = &after[end + 1..];
    }
    ids
}

fn header_raw<'x>(msg: &'x Message<'x>, name: &'x str) -> Option<&'x str> {
    let header: HeaderName<'x> = HeaderName::parse(name.to_owned())?;
    msg.header_raw(header)
}

/// Add a party for one address; the lowercase address is the merge key and
/// the display name, if any, becomes an alias.
fn add_party(graph: &mut Graph, source: &Id, header: &str, addr: &mail_parser::Addr<'_>) -> Result<Option<Id>, EmailError> {
    let Some(address) = addr.address.as_deref() else {
        return Ok(None);
    };
    let key = address.trim().to_lowercase();
    if key.is_empty() {
        return Ok(None);
    }
    let added = graph.add_entity("party", &key, vec![mention(source, header, address)])?;
    let id = match added {
        Added::Recorded(id) => id,
        Added::Held(_) => return Ok(None),
    };
    if let Some(name) = addr.name.as_deref() {
        graph.add_alias(&id, name)?;
    }
    Ok(Some(id))
}

fn parse_date(msg: &Message<'_>) -> Option<DateTime<FixedOffset>> {
    if let Some(raw) = header_raw(msg, "Date").and_then(|r| DateTime::parse_from_rfc2822(r.trim()).ok()) {
        return Some(raw);
    }
    let d = msg.date()?;
    let naive = NaiveDateTime::new(
        chrono::NaiveDate::from_ymd_opt(i32::from(d.year), d.month.into(), d.day.into())?,
        chrono::NaiveTime::from_hms_opt(u32::from(d.hour), u32::from(d.minute), u32::from(d.second))?,
    );
    let offset = if d.tz_before_gmt {
        -(i32::from(d.tz_hour) * 3600 + i32::from(d.tz_minute) * 60)
    } else {
        i32::from(d.tz_hour) * 3600 + i32::from(d.tz_minute) * 60
    };
    FixedOffset::east_opt(offset)?.from_local_datetime(&naive).single()
}

/// Ingest one `.eml` message. Returns the new source id.
pub fn ingest_eml(graph: &mut Graph, path: &str, bytes: &[u8]) -> Result<Id, EmailError> {
    let msg = parse(bytes)?;
    let mut digest = Sha256::new();
    digest.update(bytes);
    let content_hash: String = digest.finalize().iter().map(|b| format!("{b:02x}")).collect();

    let message_id = header_raw(&msg, "Message-ID").and_then(|r| bracketed_ids(r).into_iter().next()).or_else(|| msg.message_id().map(str::to_owned));
    let in_reply_to = header_raw(&msg, "In-Reply-To").and_then(|r| bracketed_ids(r).into_iter().next());
    let references = header_raw(&msg, "References").map(bracketed_ids).unwrap_or_default();

    let mut source = Source::new(SourceKind::Email, path, &content_hash);
    source.message_id = message_id;
    source.in_reply_to = in_reply_to;
    source.references = references;
    let source_id = graph.add_source(source)?;

    // Parties: From first, then To and Cc.
    let mut sender: Option<(Id, String)> = None;
    for addr in msg.header_values("From").filter_map(|v| v.as_address()).flat_map(|a| a.iter()) {
        if sender.is_none()
            && let Some(id) = add_party(graph, &source_id, "From", addr)?
        {
            sender = Some((id, addr.address.as_deref().unwrap_or_default().to_owned()));
        }
    }
    let mut recipients: Vec<(Id, &str, String)> = Vec::new();
    for (header, values) in [("To", msg.header_values("To")), ("Cc", msg.header_values("Cc"))] {
        for addr in values.filter_map(|v| v.as_address()).flat_map(|a| a.iter()) {
            if let Some(id) = add_party(graph, &source_id, header, addr)? {
                recipients.push((id, header, addr.address.as_deref().unwrap_or_default().to_owned()));
            }
        }
    }

    if let Some((sender_id, address)) = &sender {
        graph.add_relation(sender_id, "sent", &source_id, vec![mention(&source_id, "From", address)])?;
    }
    for (recipient, header, address) in &recipients {
        graph.add_relation(recipient, "received", &source_id, vec![mention(&source_id, header, address)])?;
    }

    // Sent event, or an abstention when the Date is missing or unparseable.
    let has_date = msg.headers_raw().any(|(name, _)| name.eq_ignore_ascii_case("Date"));
    match parse_date(&msg) {
        Some(at) => {
            let raw = header_raw(&msg, "Date").unwrap_or_default();
            graph.add_event(
                "Email sent",
                When::Exact { at },
                sender.map(|(id, _)| id).into_iter().collect(),
                vec![mention(&source_id, "Date", raw)],
            )?;
        }
        None if !has_date => {
            graph.abstentions.push(Abstention { reason: AbstentionReason::NotFound, what: "Email sent".to_owned(), mentions: Vec::new() });
        }
        None => {
            let raw = header_raw(&msg, "Date").unwrap_or_default();
            graph.abstentions.push(Abstention {
                reason: AbstentionReason::Unparseable,
                what: "Email sent".to_owned(),
                mentions: vec![mention(&source_id, "Date", raw)],
            });
        }
    }
    Ok(source_id)
}

fn by_message_id<'g>(graph: &'g Graph, id: &str) -> Option<&'g Source> {
    graph.sources.values().find(|s| s.message_id.as_deref().is_some_and(|m| m.trim_matches(|c| c == '<' || c == '>') == id))
}

/// Root message of the thread containing `source`: follow `In-Reply-To`, then
/// `References`, to sources already in the graph; otherwise the source itself.
pub fn thread_of(graph: &Graph, source: &Id) -> Id {
    let mut visited = BTreeSet::new();
    let mut current = source.clone();
    while visited.insert(current.clone()) {
        let Some(src) = graph.sources.get(&current) else { break };
        let mut parent =
            src.in_reply_to.as_deref().and_then(|id| by_message_id(graph, id.trim_matches(|c| c == '<' || c == '>')).map(|s| s.id.clone()));
        if parent.is_none() {
            for r in &src.references {
                if let Some(found) = by_message_id(graph, r.trim_matches(|c| c == '<' || c == '>')) {
                    parent = Some(found.id.clone());
                    break;
                }
            }
        }
        match parent {
            Some(next) if next != current => current = next,
            _ => break,
        }
    }
    current
}

/// Drop quoted reply text: `>` lines and everything from an "On ... wrote:"
/// line onward.
fn clean_quotes(text: &str) -> String {
    let mut kept = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('>') {
            continue;
        }
        if trimmed.starts_with("On ") && trimmed.ends_with("wrote:") {
            break;
        }
        kept.push(line);
    }
    kept.join("\n").trim_end().to_owned()
}

fn strip_html(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&nbsp;", " ")
}

/// Plain-text body with quoted replies removed; HTML is stripped crudely when
/// no text part exists.
pub fn body_text(bytes: &[u8]) -> Option<String> {
    let msg = parse(bytes).ok()?;
    let raw = if let Some(text) = msg.body_text(0) { text.into_owned() } else { strip_html(&msg.body_html(0)?) };
    Some(clean_quotes(&raw))
}

/// Attachments as `(file name, decoded bytes)`. No conversion.
pub fn attachments(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let Ok(msg) = parse(bytes) else { return Vec::new() };
    msg.attachments()
        .filter_map(|part| {
            let name =
                part.content_disposition().and_then(|d| d.attribute("filename")).or_else(|| part.content_type().and_then(|t| t.attribute("name")))?;
            Some((name.to_owned(), part.contents().to_vec()))
        })
        .collect()
}
