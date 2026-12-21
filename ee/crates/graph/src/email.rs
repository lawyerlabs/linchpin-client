//! `.eml` adapter: headers, parties, relations and the sent event, with
//! threading. Body text and attachments are exposed for later steps; quoted
//! reply text creates no facts.

use base64::Engine;
use chrono::{DateTime, FixedOffset, NaiveDateTime, TimeZone};
use mail_parser::{HeaderName, HeaderValue, Message, MessageParser, MessagePart, MimeHeaders};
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
    // Fallback parser normalises malformed zones (e.g. +2561, XYZ, missing
    // zone) into plausible offsets; only trust it when the raw header ends
    // in a well-formed numeric zone.
    let raw = header_raw(msg, "Date")?.trim();
    let zone = raw.split_whitespace().last()?;
    let zb = zone.as_bytes();
    if zb.len() != 5 || !matches!(zb[0], b'+' | b'-') || !zb[1..].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let (zh, zm) = (zone[1..3].parse::<u32>().ok()?, zone[3..5].parse::<u32>().ok()?);
    if zh > 23 || zm > 59 {
        return None;
    }
    let d = msg.date()?;
    if d.tz_hour > 23 || d.tz_minute > 59 {
        return None;
    }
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
    let mut path: Vec<Id> = Vec::new();
    let mut current = source.clone();
    loop {
        if let Some(pos) = path.iter().position(|id| *id == current) {
            // Cycle: every member (and every descendant entering it) resolves
            // to the same canonical representative, the smallest id in the cycle.
            return path[pos..].iter().min().cloned().unwrap_or(current);
        }
        path.push(current.clone());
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

/// Why an exact MIME text range could not be resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MimeTextError {
    InvalidMessage,
    InvalidPart,
    UnsupportedEncoding,
    InvalidText,
    InvalidRange,
}

impl std::fmt::Display for MimeTextError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::InvalidMessage => "invalid email message",
            Self::InvalidPart => "invalid or ambiguous MIME part",
            Self::UnsupportedEncoding => "unsupported MIME content or encoding",
            Self::InvalidText => "invalid or lossy MIME content",
            Self::InvalidRange => "invalid MIME text range",
        })
    }
}

impl std::error::Error for MimeTextError {}

fn strict_quoted_printable(raw: &[u8]) -> Option<Vec<u8>> {
    if raw.iter().any(|b| !matches!(b, b'\t' | b'\r' | b'\n' | b' '..=b'~')) {
        return None;
    }
    let mut i = 0;
    while i < raw.len() {
        if raw[i] != b'=' {
            i += 1;
        } else if raw.get(i + 1) == Some(&b'\n') {
            i += 2;
        } else if raw.get(i + 1..i + 3) == Some(b"\r\n")
            || (raw.get(i + 1).is_some_and(u8::is_ascii_hexdigit) && raw.get(i + 2).is_some_and(u8::is_ascii_hexdigit))
        {
            i += 3;
        } else {
            return None;
        }
    }
    mail_parser::decoders::quoted_printable::quoted_printable_decode(raw)
}

fn transfer_encoding<'a>(part: &'a MessagePart<'_>) -> Result<&'a str, MimeTextError> {
    let mut encodings = part.headers.iter().filter(|h| h.name == HeaderName::ContentTransferEncoding);
    let encoding = match encodings.next() {
        Some(header) => match &header.value {
            HeaderValue::Text(value) => value.as_ref(),
            _ => return Err(MimeTextError::InvalidPart),
        },
        None => "7bit",
    };
    if encodings.next().is_some() { Err(MimeTextError::InvalidPart) } else { Ok(encoding) }
}

fn extended_parameter(part: &MessagePart<'_>, bytes: &[u8], header_name: HeaderName<'_>, name: &[u8]) -> bool {
    // shortcut: quoted values containing this spelling also abstain; parse raw parameters to lift this limit.
    part.headers.iter().filter(|h| h.name == header_name).any(|header| {
        bytes.get(header.offset_field as usize..header.offset_end as usize).is_none_or(|raw| {
            raw.windows(name.len()).enumerate().any(|(i, w)| {
                w.eq_ignore_ascii_case(name)
                    && raw.get(i + name.len()..).is_some_and(|tail| tail.iter().copied().find(|b| !b.is_ascii_whitespace()) == Some(b'*'))
            })
        })
    })
}

fn parameter_mentions_match(part: &MessagePart<'_>, bytes: &[u8], header_name: HeaderName<'_>, name: &[u8], parsed: usize) -> bool {
    let Some(header) = part.headers.iter().find(|h| h.name == header_name) else { return parsed == 0 };
    let Some(raw) = bytes.get(header.offset_field as usize..header.offset_end as usize) else { return false };
    let mut quoted = false;
    let mut escaped = false;
    for &byte in raw {
        if quoted && escaped {
            escaped = false;
        } else if quoted && byte == b'\\' {
            escaped = true;
        } else if byte == b'"' {
            quoted = !quoted;
        }
    }
    // shortcut: name-like text inside quoted values also abstains; use a strict shared MIME parameter parser to lift this limit.
    !quoted && !escaped && raw.windows(name.len()).filter(|value| value.eq_ignore_ascii_case(name)).count() == parsed
}

fn valid_multipart(part: &MessagePart<'_>, bytes: &[u8]) -> bool {
    if part.is_encoding_problem || part.headers.iter().filter(|h| h.name == HeaderName::ContentType).count() != 1 {
        return false;
    }
    let Some(content_type) = part.content_type() else { return false };
    if !content_type.ctype().eq_ignore_ascii_case("multipart")
        || content_type.attributes().into_iter().flatten().filter(|a| a.name.eq_ignore_ascii_case("boundary")).count() != 1
        || content_type.attributes().into_iter().flatten().any(|a| a.name.to_ascii_lowercase().starts_with("boundary*"))
        || extended_parameter(part, bytes, HeaderName::ContentType, b"boundary")
    {
        return false;
    }
    transfer_encoding(part).is_ok_and(|encoding| ["7bit", "8bit", "binary"].iter().any(|permitted| encoding.eq_ignore_ascii_case(permitted)))
}

fn resolved_part<'a, 'm>(msg: &'m Message<'a>, bytes: &[u8], path: &[usize]) -> Result<(u32, &'m MessagePart<'a>), MimeTextError> {
    let mut id = 0;
    let mut part = msg.parts.first().ok_or(MimeTextError::InvalidMessage)?;
    for index in path {
        if !valid_multipart(part, bytes) {
            return Err(MimeTextError::InvalidPart);
        }
        id = *part.sub_parts().and_then(|children| children.get(*index)).ok_or(MimeTextError::InvalidPart)?;
        part = msg.parts.get(id as usize).ok_or(MimeTextError::InvalidPart)?;
    }
    if part.is_encoding_problem || part.sub_parts().is_some() {
        return Err(MimeTextError::InvalidPart);
    }
    Ok((id, part))
}

fn decoded_transfer(raw: &[u8], encoding: &str) -> Result<Vec<u8>, MimeTextError> {
    if encoding.eq_ignore_ascii_case("base64") {
        let mut compact = Vec::with_capacity(raw.len());
        let mut padding = false;
        let mut trailing_space = false;
        for &byte in raw {
            if matches!(byte, b' ' | b'\t' | b'\r' | b'\n') {
                trailing_space |= padding;
            } else {
                if trailing_space {
                    return Err(MimeTextError::InvalidText);
                }
                padding |= byte == b'=';
                compact.push(byte);
            }
        }
        base64::engine::general_purpose::STANDARD.decode(compact).map_err(|_| MimeTextError::InvalidText)
    } else if encoding.eq_ignore_ascii_case("quoted-printable") {
        strict_quoted_printable(raw).ok_or(MimeTextError::InvalidText)
    } else if encoding.eq_ignore_ascii_case("7bit") || encoding.eq_ignore_ascii_case("8bit") || encoding.eq_ignore_ascii_case("binary") {
        if encoding.eq_ignore_ascii_case("7bit") && !raw.is_ascii() {
            return Err(MimeTextError::InvalidText);
        }
        Ok(raw.to_vec())
    } else {
        Err(MimeTextError::UnsupportedEncoding)
    }
}

/// Resolve losslessly transfer-decoded bytes at a parser-classified attachment
/// MIME path. This validates neither source identity, filename nor attachment
/// classification, and does not establish that enumeration is exhaustive.
/// It reparses the email on each call; callers must impose input and work limits.
/// Text parts return transfer-decoded source bytes, not charset-decoded text.
pub fn mime_attachment_bytes(bytes: &[u8], path: &[usize]) -> Result<Vec<u8>, MimeTextError> {
    if bytes.len() > u32::MAX as usize {
        return Err(MimeTextError::InvalidMessage);
    }
    let msg = parse(bytes).map_err(|_| MimeTextError::InvalidMessage)?;
    let (id, part) = resolved_part(&msg, bytes, path)?;
    if !msg.attachments.contains(&id)
        || part.headers.iter().filter(|h| h.name == HeaderName::ContentType).count() > 1
        || part.headers.iter().filter(|h| h.name == HeaderName::ContentDisposition).count() > 1
    {
        return Err(MimeTextError::InvalidPart);
    }
    let encoding = transfer_encoding(part)?;
    let raw = bytes.get(part.offset_body as usize..part.offset_end as usize).ok_or(MimeTextError::InvalidPart)?;
    let decoded = decoded_transfer(raw, encoding)?;
    // Text/HTML contents have already been charset-decoded by the parser.
    if !matches!(&part.body, mail_parser::PartType::Text(_) | mail_parser::PartType::Html(_)) && decoded != part.contents() {
        return Err(MimeTextError::InvalidText);
    }
    Ok(decoded)
}

/// Resolve a single, non-extended filename at a parser-classified attachment
/// path. This does not validate the full MIME parameter grammar, source
/// identity or attachment classification. Conservative checks may abstain.
pub fn mime_attachment_name(bytes: &[u8], path: &[usize]) -> Result<Option<String>, MimeTextError> {
    if bytes.len() > u32::MAX as usize {
        return Err(MimeTextError::InvalidMessage);
    }
    let msg = parse(bytes).map_err(|_| MimeTextError::InvalidMessage)?;
    let (id, part) = resolved_part(&msg, bytes, path)?;
    let dispositions = part.headers.iter().filter(|h| h.name == HeaderName::ContentDisposition).count();
    let types = part.headers.iter().filter(|h| h.name == HeaderName::ContentType).count();
    if !msg.attachments.contains(&id) || dispositions > 1 || types > 1 {
        return Err(MimeTextError::InvalidPart);
    }
    if extended_parameter(part, bytes, HeaderName::ContentDisposition, b"filename")
        || extended_parameter(part, bytes, HeaderName::ContentType, b"name")
    {
        return Err(MimeTextError::UnsupportedEncoding);
    }
    let disposition = part.content_disposition();
    let content_type = part.content_type();
    if (dispositions == 1 && disposition.is_none()) || (types == 1 && content_type.is_none()) {
        return Err(MimeTextError::InvalidPart);
    }
    let mut filenames =
        disposition.into_iter().flat_map(|value| value.attributes().into_iter().flatten()).filter(|a| a.name.eq_ignore_ascii_case("filename"));
    let filename = filenames.next().map(|attribute| attribute.value.to_string());
    if filenames.next().is_some() {
        return Err(MimeTextError::InvalidPart);
    }
    let mut names =
        content_type.into_iter().flat_map(|value| value.attributes().into_iter().flatten()).filter(|a| a.name.eq_ignore_ascii_case("name"));
    let name = names.next().map(|attribute| attribute.value.to_string());
    if names.next().is_some() {
        return Err(MimeTextError::InvalidPart);
    }
    if !parameter_mentions_match(part, bytes, HeaderName::ContentDisposition, b"filename", usize::from(filename.is_some()))
        || !parameter_mentions_match(part, bytes, HeaderName::ContentType, b"name", usize::from(name.is_some()))
    {
        return Err(MimeTextError::InvalidPart);
    }
    if filename.as_deref().zip(name.as_deref()).is_some_and(|(filename, name)| filename != name) {
        return Err(MimeTextError::InvalidPart);
    }
    Ok(filename.or(name))
}

/// Return the exact decoded text of an email's text/plain MIME part.
///
/// Only the exact US-ASCII and UTF-8 charset names are accepted; HTML and
/// other charsets abstain.
/// The transfer-decoded original must agree byte-for-byte with the parser's
/// part contents. This detects lossy text decoding, but does not verify the
/// source's identity or the meaning of the returned text.
pub fn mime_text_part(bytes: &[u8], path: &[usize]) -> Result<String, MimeTextError> {
    if bytes.len() > u32::MAX as usize {
        return Err(MimeTextError::InvalidMessage);
    }
    let msg = parse(bytes).map_err(|_| MimeTextError::InvalidMessage)?;
    let (_, part) = resolved_part(&msg, bytes, path)?;
    let mut content_headers = part.headers.iter().filter(|h| h.name == HeaderName::ContentType);
    let content_header = content_headers.next();
    if content_headers.next().is_some() {
        return Err(MimeTextError::InvalidPart);
    }
    if !matches!(part.body, mail_parser::PartType::Text(_)) {
        return Err(MimeTextError::UnsupportedEncoding);
    }
    let content_type = match content_header {
        Some(_) => Some(part.content_type().ok_or(MimeTextError::InvalidPart)?),
        None => None,
    };
    if content_type.is_some_and(|ct| !ct.ctype().eq_ignore_ascii_case("text") || !ct.subtype().is_some_and(|s| s.eq_ignore_ascii_case("plain"))) {
        return Err(MimeTextError::UnsupportedEncoding);
    }
    if extended_parameter(part, bytes, HeaderName::ContentType, b"charset") {
        return Err(MimeTextError::UnsupportedEncoding);
    }
    let mut charsets =
        content_type.into_iter().flat_map(|ct| ct.attributes().into_iter().flatten()).filter(|a| a.name.eq_ignore_ascii_case("charset"));
    let charset = charsets.next().map_or("us-ascii", |a| a.value.as_ref());
    if charsets.next().is_some() {
        return Err(MimeTextError::InvalidPart);
    }
    let ascii = charset.eq_ignore_ascii_case("us-ascii");
    if !ascii && !charset.eq_ignore_ascii_case("utf-8") {
        return Err(MimeTextError::UnsupportedEncoding);
    }
    let encoding = transfer_encoding(part)?;
    if encoding.eq_ignore_ascii_case("binary") {
        return Err(MimeTextError::UnsupportedEncoding);
    }
    let raw = bytes.get(part.offset_body as usize..part.offset_end as usize).ok_or(MimeTextError::InvalidPart)?;
    let decoded = decoded_transfer(raw, encoding)?;
    if (ascii && !decoded.is_ascii()) || decoded != part.contents() {
        return Err(MimeTextError::InvalidText);
    }
    String::from_utf8(decoded).map_err(|_| MimeTextError::InvalidText)
}

/// Resolve a half-open UTF-8 byte range in [`mime_text_part`]'s output.
pub fn mime_text_span(bytes: &[u8], path: &[usize], start: usize, end: usize) -> Result<String, MimeTextError> {
    let text = mime_text_part(bytes, path)?;
    if start >= end {
        return Err(MimeTextError::InvalidRange);
    }
    text.get(start..end).map(str::to_owned).ok_or(MimeTextError::InvalidRange)
}

/// One attachment occurrence in a parsed message, with its stable
/// position in the MIME tree. Feed `name` (when present), `bytes` and
/// `part` to [`crate::attachment::ingest_attachment`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmailAttachment {
    /// File name as cited on the part, verbatim: `Content-Disposition`
    /// `filename=` first, falling back to the `Content-Type` `name=`
    /// parameter. `None` when the part carries no file-name metadata;
    /// the part is still returned, with its absence explicit.
    pub name: Option<String>,
    /// Decoded attachment bytes. No conversion.
    pub bytes: Vec<u8>,
    /// Position in the parsed MIME tree: 0-based child indices from the
    /// root part, matching [`crate::Locator::MimePart`]. Distinct
    /// occurrences (even same-name) get distinct positions.
    pub part: Vec<usize>,
}

/// Map each part id in the parsed tree to its child-index path from the
/// root part (`msg.parts[0]`), following `sub_parts()` order.
fn part_paths(msg: &Message<'_>) -> std::collections::HashMap<u32, Vec<usize>> {
    fn walk(msg: &Message<'_>, id: u32, path: Vec<usize>, out: &mut std::collections::HashMap<u32, Vec<usize>>) {
        out.insert(id, path.clone());
        if let Some(children) = msg.parts.get(id as usize).and_then(|part| part.sub_parts()) {
            for (index, child) in children.iter().enumerate() {
                let mut child_path = path.clone();
                child_path.push(index);
                walk(msg, *child, child_path, out);
            }
        }
    }
    let mut out = std::collections::HashMap::new();
    walk(msg, 0, Vec::new(), &mut out);
    out
}

/// Strict base64: whitespace (line folding) is ignored, but the remaining
/// data must be whole quartets with padding only in the final quartet
/// (`xx==` or `xxx=`), no data after padding, and zero pad bits. Returns
/// `None` on any malformed input rather than a partial/empty decode.
fn decode_base64(raw: &[u8]) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u8> {
        match c {
            b'A'..=b'Z' => Some(c - b'A'),
            b'a'..=b'z' => Some(c - b'a' + 26),
            b'0'..=b'9' => Some(c - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let data: Vec<u8> = raw.iter().copied().filter(|c| !c.is_ascii_whitespace()).collect();
    if data.is_empty() || !data.len().is_multiple_of(4) {
        return None;
    }
    let pads = data.iter().rev().take_while(|c| **c == b'=').count();
    if pads > 2 || data[..data.len() - pads].contains(&b'=') {
        return None;
    }
    let mut out = Vec::with_capacity(data.len() / 4 * 3);
    let n_quartets = data.len() / 4;
    for (qi, quartet) in data.as_chunks::<4>().0.iter().enumerate() {
        let mut v = [0u8; 4];
        for (i, &c) in quartet.iter().enumerate() {
            v[i] = if c == b'=' { 0 } else { val(c)? };
        }
        let triple = ((v[0] as u32) << 18) | ((v[1] as u32) << 12) | ((v[2] as u32) << 6) | v[3] as u32;
        let is_last = qi + 1 == n_quartets;
        match quartet.iter().filter(|c| **c == b'=').count() {
            0 => out.extend_from_slice(&triple.to_be_bytes()[1..]),
            1 if is_last && v[2] & 0x03 == 0 => out.extend_from_slice(&triple.to_be_bytes()[1..3]),
            2 if is_last && v[1] & 0x0f == 0 => out.extend_from_slice(&triple.to_be_bytes()[1..2]),
            _ => return None,
        }
    }
    Some(out)
}

fn decode_quoted_printable(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'=' && i + 2 < raw.len() && raw[i + 1].is_ascii_hexdigit() && raw[i + 2].is_ascii_hexdigit() {
            let hi = (raw[i + 1] as char).to_digit(16).unwrap_or(0) as u8;
            let lo = (raw[i + 2] as char).to_digit(16).unwrap_or(0) as u8;
            out.push(hi << 4 | lo);
            i += 3;
            continue;
        }
        if raw[i] == b'=' && (raw[i + 1..].starts_with(b"\r\n") || raw[i + 1..].starts_with(b"\n")) {
            // Soft line break.
            i += if raw[i + 1..].starts_with(b"\r\n") { 3 } else { 2 };
            continue;
        }
        out.push(raw[i]);
        i += 1;
    }
    out
}

/// Transfer-decode the raw part body from the original message bytes.
/// `part.contents()` charset-decodes text parts to UTF-8, which would
/// change the octets used as source identity; the raw slice is decoded
/// only for its transfer encoding, preserving the original octets.
fn raw_part_bytes(msg: &Message<'_>, part: &mail_parser::MessagePart<'_>) -> Option<Vec<u8>> {
    // The parser marks undecodable parts as encoding problems (and may
    // fall back to raw bytes); never present those as decoded identity.
    if part.is_encoding_problem {
        return None;
    }
    let raw = msg.raw_message.get(part.offset_body as usize..part.offset_end as usize)?;
    match part.encoding {
        mail_parser::Encoding::Base64 => decode_base64(raw),
        mail_parser::Encoding::QuotedPrintable => Some(decode_quoted_printable(raw)),
        mail_parser::Encoding::None => Some(raw.to_vec()),
    }
}

/// Attachments in message order, each with its file name (or explicit
/// absence), decoded bytes and stable MIME-part position. No conversion.
/// A part whose transfer encoding is malformed (e.g. invalid base64) is
/// omitted rather than hashed as empty/fabricated bytes; this API has no
/// error channel, so omission is the explicit safe fallback.
pub fn attachments(bytes: &[u8]) -> Vec<EmailAttachment> {
    let Ok(msg) = parse(bytes) else { return Vec::new() };
    let paths = part_paths(&msg);
    msg.attachments()
        .enumerate()
        .filter_map(|(index, part)| {
            let id = *msg.attachments.get(index)?;
            let name = part
                .content_disposition()
                .and_then(|d| d.attribute("filename"))
                .or_else(|| part.content_type().and_then(|t| t.attribute("name")))
                .map(str::to_owned);
            Some(EmailAttachment { name, bytes: raw_part_bytes(&msg, part)?, part: paths.get(&id).cloned().unwrap_or_default() })
        })
        .collect()
}
