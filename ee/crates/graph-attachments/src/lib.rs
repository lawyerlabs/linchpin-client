//! Converted-attachment caller: the only bridge between `doc-convert` and
//! `linchpin-graph`. `linchpin-graph` itself never depends on `doc-convert`.
//!
//! Preconditions (unknown source, wrong source kind, SHA-256 mismatch, or
//! unparseable bytes) are fatal and checked before any graph mutation.
//! Per-attachment failures are reported, never hidden: metadata is recorded
//! when the MIME part evidence allows it, and only actual page/region text
//! with its box, provenance and confidence becomes a `ConvertedPage`.
//! Markdown with no page regions (DOCX) is never fabricated into page
//! evidence; it is reported as uncitable text.

#![forbid(unsafe_code)]

use std::collections::HashSet;

use doc_convert::{Conversion, Options, Provenance as ConvertProvenance, convert};
use linchpin_graph::attachment::{ConvertedPage, ingest_attachment};
use linchpin_graph::email::{attachments, mime_attachment_bytes, mime_attachment_name};
use linchpin_graph::{Graph, GraphError, Id, Provenance, SourceKind};
use sha2::{Digest, Sha256};

const MAX_EMAIL_BYTES: usize = 64 << 20;
const MAX_MIME_PARTS: usize = 4_096;
const MAX_MIME_DEPTH: usize = 64;
const MAX_ATTACHMENTS: usize = 64;
/// Per decoded attachment; tighter than `doc-convert`'s 32 MiB default.
const MAX_ATTACHMENT_BYTES: usize = 16 << 20;
/// Aggregate decoded attachment bytes per email.
const MAX_TOTAL_ATTACHMENT_BYTES: usize = 32 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachmentStatus {
    /// Each converter-reported page yielded a region and no drops were reported.
    /// This does not establish coverage of all source content.
    Converted,
    /// Metadata recorded, but conversion was partial: dropped notes, blank
    /// regions, or a page with no regions.
    Incomplete,
    /// Conversion reported the input as unsupported; metadata only.
    Unsupported,
    /// Conversion failed; metadata only.
    Error,
    /// The same occurrence was already ingested; nothing was added.
    Duplicate,
    /// No file-name metadata on the part; nothing recorded, nothing invented.
    SkippedUnnamed,
    /// The MIME part or its transfer-decoded bytes could not be verified.
    Unverified,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AttachmentOutcome {
    /// Untrusted source metadata, not a safe filesystem path.
    pub name: Option<String>,
    pub part: Vec<usize>,
    pub content_hash: Option<String>,
    pub status: AttachmentStatus,
    pub source_id: Option<Id>,
    /// Number of region mentions recorded, which may exceed the page count.
    pub regions_ingested: usize,
    pub dropped: Vec<String>,
    /// Markdown existed and no regions were recorded; mixed coverage is unknown.
    pub markdown_without_regions: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CallerReport {
    pub email: Id,
    pub outcomes: Vec<AttachmentOutcome>,
}

impl CallerReport {
    /// Diagnostic only: enumeration and source-content coverage are not verified.
    pub fn all_enumerated_converted(&self) -> bool {
        !self.outcomes.is_empty() && self.outcomes.iter().all(|o| o.status == AttachmentStatus::Converted)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallerError {
    UnknownSource(Id),
    WrongKind { id: Id, kind: SourceKind },
    HashMismatch { expected: String, actual: String },
    Parse,
    Limit,
    InvalidMime,
    Graph(GraphError),
}

impl std::fmt::Display for CallerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownSource(id) => write!(f, "unknown source {}", id.0),
            Self::WrongKind { id, kind: _ } => write!(f, "source {} is not an email", id.0),
            Self::HashMismatch { expected, actual } => {
                write!(f, "email bytes hash mismatch: expected {expected}, got {actual}")
            }
            Self::Parse => f.write_str("email bytes do not parse as a message"),
            Self::Limit => f.write_str("email or MIME structure exceeds a limit"),
            Self::InvalidMime => f.write_str("email contains an invalid or incomplete MIME structure"),
            Self::Graph(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for CallerError {}

impl From<GraphError> for CallerError {
    fn from(e: GraphError) -> Self {
        Self::Graph(e)
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut digest = Sha256::new();
    digest.update(bytes);
    digest.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn map_provenance(p: ConvertProvenance) -> Provenance {
    match p {
        ConvertProvenance::NativeText => Provenance::NativeText,
        ConvertProvenance::Ocr => Provenance::Ocr,
        ConvertProvenance::Fallback => Provenance::Fallback,
    }
}

/// Map only actual regions. Returns pages plus whether any region was
/// dropped (blank) or a page had no regions at all.
fn map_pages(conversion: &Conversion) -> (Vec<ConvertedPage>, bool) {
    let mut pages = Vec::new();
    let mut incomplete = false;
    for page in &conversion.pages {
        if page.regions.is_empty() {
            incomplete = true;
            continue;
        }
        for region in &page.regions {
            if region.text.trim().is_empty() {
                incomplete = true;
                continue;
            }
            pages.push(ConvertedPage {
                index: page.index,
                text: region.text.clone(),
                bbox: region.bbox.as_ref().map(|b| linchpin_graph::Bbox { x: b.x, y: b.y, width: b.width, height: b.height }),
                provenance: map_provenance(region.provenance),
                confidence: region.confidence,
            });
        }
    }
    (pages, incomplete)
}

fn format_dropped(conversion: &Conversion) -> Vec<String> {
    conversion
        .dropped
        .iter()
        .map(|note| match note.page {
            Some(page) => format!("page {page}: {}", note.message),
            None => note.message.clone(),
        })
        .collect()
}

fn record(graph: &mut Graph, email: &Id, name: &str, hash: &str, part: &[usize], pages: &[ConvertedPage]) -> Result<Id, CallerError> {
    let mut staged = graph.clone();
    let source = ingest_attachment(&mut staged, email, name, hash, Some(part), pages)?;
    *graph = staged;
    Ok(source)
}

fn process_one(
    graph: &mut Graph,
    email: &Id,
    email_bytes: &[u8],
    att: &linchpin_graph::email::EmailAttachment,
    total_decoded: &mut usize,
) -> AttachmentOutcome {
    let mut hash = None;
    let checked = mime_attachment_bytes(email_bytes, &att.part);
    if let Ok(bytes) = &checked {
        hash = Some(sha256_hex(bytes));
    }
    let base = |status, source_id, regions_ingested, dropped, uncitable, error| AttachmentOutcome {
        name: att.name.clone(),
        part: att.part.clone(),
        content_hash: hash.clone(),
        status,
        source_id,
        regions_ingested,
        dropped,
        markdown_without_regions: uncitable,
        error,
    };
    let bytes = match checked {
        Ok(bytes) => bytes,
        Err(e) => return base(AttachmentStatus::Unverified, None, 0, Vec::new(), false, Some(e.to_string())),
    };
    let name = match mime_attachment_name(email_bytes, &att.part) {
        Ok(name) if name == att.name => name,
        Ok(_) => {
            return base(AttachmentStatus::Unverified, None, 0, Vec::new(), false, Some("attachment name disagrees with enumeration".to_owned()));
        }
        Err(e) => return base(AttachmentStatus::Unverified, None, 0, Vec::new(), false, Some(e.to_string())),
    };
    let Some(name) = name.as_ref().filter(|name| !name.trim().is_empty()) else {
        return base(AttachmentStatus::SkippedUnnamed, None, 0, Vec::new(), false, Some("attachment part has no file name".to_owned()));
    };
    let Some(hash) = hash.as_deref() else {
        return base(AttachmentStatus::Unverified, None, 0, Vec::new(), false, Some("attachment bytes are unavailable".to_owned()));
    };
    // Bound conversion input before invoking the converter; oversize
    // attachments are metadata-only errors, like other per-attachment failures.
    if bytes.len() > MAX_ATTACHMENT_BYTES || total_decoded.saturating_add(bytes.len()) > MAX_TOTAL_ATTACHMENT_BYTES {
        let error = format!(
            "attachment of {} bytes exceeds conversion size limits (per-attachment {}, aggregate {})",
            bytes.len(),
            MAX_ATTACHMENT_BYTES,
            MAX_TOTAL_ATTACHMENT_BYTES
        );
        return match record(graph, email, name, hash, &att.part, &[]) {
            Ok(id) => base(AttachmentStatus::Error, Some(id), 0, Vec::new(), false, Some(error)),
            Err(CallerError::Graph(GraphError::Duplicate(_))) => base(AttachmentStatus::Duplicate, None, 0, Vec::new(), false, Some(error)),
            Err(err) => base(AttachmentStatus::Error, None, 0, Vec::new(), false, Some(err.to_string())),
        };
    }
    *total_decoded = total_decoded.saturating_add(bytes.len());
    let conversion = convert(&bytes, None, &Options { max_input_bytes: MAX_ATTACHMENT_BYTES, ..Options::default() });
    match conversion {
        Err(e) => {
            let status =
                if matches!(e, doc_convert::ConvertError::Unsupported { .. }) { AttachmentStatus::Unsupported } else { AttachmentStatus::Error };
            // Metadata only: part evidence is citable even without pages.
            match record(graph, email, name, hash, &att.part, &[]) {
                Ok(id) => base(status, Some(id), 0, Vec::new(), false, Some(e.to_string())),
                Err(CallerError::Graph(GraphError::Duplicate(_))) => {
                    base(AttachmentStatus::Duplicate, None, 0, Vec::new(), false, Some(e.to_string()))
                }
                Err(err) => base(AttachmentStatus::Error, None, 0, Vec::new(), false, Some(err.to_string())),
            }
        }
        Ok(conversion) => {
            let dropped = format_dropped(&conversion);
            let (pages, incomplete) = map_pages(&conversion);
            // Text that exists only as unlocated markdown (DOCX) is uncitable.
            let uncitable = pages.is_empty() && !conversion.markdown.trim().is_empty();
            let incomplete = incomplete || !dropped.is_empty() || pages.is_empty();
            match record(graph, email, name, hash, &att.part, &pages) {
                Ok(id) => {
                    let status = if incomplete { AttachmentStatus::Incomplete } else { AttachmentStatus::Converted };
                    base(status, Some(id), pages.len(), dropped, uncitable, None)
                }
                Err(CallerError::Graph(GraphError::Duplicate(_))) => {
                    base(AttachmentStatus::Duplicate, None, 0, dropped, uncitable, Some("attachment occurrence already ingested".to_owned()))
                }
                Err(err) => base(AttachmentStatus::Error, None, 0, dropped, uncitable, Some(err.to_string())),
            }
        }
    }
}

fn validate_mime(bytes: &[u8]) -> Result<(), CallerError> {
    if bytes.len() > MAX_EMAIL_BYTES {
        return Err(CallerError::Limit);
    }
    let msg = mail_parser::MessageParser::default().parse(bytes).ok_or(CallerError::Parse)?;
    if msg.parts.len() > MAX_MIME_PARTS || msg.attachments.len() > MAX_ATTACHMENTS {
        return Err(CallerError::Limit);
    }
    let mut seen = HashSet::new();
    let mut stack = vec![(0u32, 0usize)];
    while let Some((id, depth)) = stack.pop() {
        if depth > MAX_MIME_DEPTH {
            return Err(CallerError::Limit);
        }
        if !seen.insert(id) {
            return Err(CallerError::InvalidMime);
        }
        let part = msg.parts.get(id as usize).ok_or(CallerError::InvalidMime)?;
        if part.is_encoding_problem {
            return Err(CallerError::InvalidMime);
        }
        if let Some(children) = part.sub_parts() {
            stack.extend(children.iter().map(|child| (*child, depth + 1)));
        }
    }
    if seen.len() != msg.parts.len() || msg.attachments.iter().any(|id| !seen.contains(id)) {
        return Err(CallerError::InvalidMime);
    }
    let mut attachment_ids = HashSet::new();
    if msg.attachments.iter().any(|id| !attachment_ids.insert(*id)) {
        return Err(CallerError::InvalidMime);
    }
    Ok(())
}

/// Convert parser-enumerated attachment occurrences of an already-ingested email.
/// Enumeration may omit parts; fatal preconditions return `Err` before mutation.
/// Outcomes are committed independently: a failed occurrence does not roll back
/// earlier successful occurrences. Conversion is synchronous and not qualified
/// for hostile inputs or firm workload performance.
pub fn convert_email_attachments(graph: &mut Graph, email: &Id, email_bytes: &[u8]) -> Result<CallerReport, CallerError> {
    if email_bytes.len() > MAX_EMAIL_BYTES {
        return Err(CallerError::Limit);
    }
    let Some(source) = graph.sources().get(email) else {
        return Err(CallerError::UnknownSource(email.clone()));
    };
    if source.kind != SourceKind::Email {
        return Err(CallerError::WrongKind { id: email.clone(), kind: source.kind });
    }
    let actual = sha256_hex(email_bytes);
    if actual != source.content_hash {
        return Err(CallerError::HashMismatch { expected: source.content_hash.clone(), actual });
    }
    validate_mime(email_bytes)?;
    let found = attachments(email_bytes);
    let mut total_decoded = 0usize;
    let outcomes = found.iter().map(|att| process_one(graph, email, email_bytes, att, &mut total_decoded)).collect();
    Ok(CallerReport { email: email.clone(), outcomes })
}

#[cfg(test)]
mod tests {
    use super::{CallerError, ConvertedPage, Graph, GraphError, Provenance, SourceKind, record};
    use linchpin_graph::{Bbox, Source};

    #[test]
    fn failed_attachment_recording_leaves_graph_unchanged() {
        let mut graph = Graph::new();
        let email = graph.add_source(Source::new(SourceKind::Email, "synthetic.eml", "synthetic-hash")).unwrap();
        let before = graph.clone();
        let pages = [ConvertedPage {
            index: 0,
            text: "synthetic".to_owned(),
            bbox: Some(Bbox { x: f32::NAN, y: 0.0, width: 1.0, height: 1.0 }),
            provenance: Provenance::NativeText,
            confidence: None,
        }];
        assert!(matches!(record(&mut graph, &email, "synthetic.pdf", "hash", &[1], &pages), Err(CallerError::Graph(GraphError::InvalidBbox))));
        assert_eq!(graph, before);
    }
}
