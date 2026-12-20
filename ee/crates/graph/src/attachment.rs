//! Attachment adapter for pages the caller already converted.
//!
//! Conversion (PDF, DOCX, image to text with layout facts) belongs to
//! `doc-convert`; this crate does not depend on it. The caller supplies
//! [`ConvertedPage`]s and this adapter records the attachment source, a
//! `document` entity and its `attached_to` relation, each citing the new
//! source. Page-level text is cited through [`page_mentions`].

use crate::{Added, Bbox, Graph, GraphError, Id, Locator, Mention, Provenance, Source, SourceKind};

/// One region or page of already-converted attachment text.
/// `index` is the 0-based page number.
#[derive(Debug, Clone, PartialEq)]
pub struct ConvertedPage {
    pub index: usize,
    pub text: String,
    pub bbox: Option<Bbox>,
    pub provenance: Provenance,
    pub confidence: Option<f32>,
}

/// One [`Mention`] per non-blank page entry, citing `source` at the
/// entry's page (and bbox, when present). Provenance, confidence and
/// text are copied from the entry.
pub fn page_mentions(source: &Id, pages: &[ConvertedPage]) -> Vec<Mention> {
    pages
        .iter()
        .filter(|page| !page.text.trim().is_empty())
        .map(|page| Mention {
            source: source.clone(),
            locator: Locator::Page { page: page.index, bbox: page.bbox },
            text: page.text.clone(),
            provenance: page.provenance,
            confidence: page.confidence,
        })
        .collect()
}

/// Record an attachment of a known email source. Returns the new
/// attachment source id. The email must already be in the graph.
///
/// `part` is the attachment's position in the parent's parsed MIME tree
/// (see [`Locator::MimePart`]), as returned by [`crate::email::attachments`].
/// When `Some`, the raw cited `name` is cited on the parent email at that
/// part; the position also makes the source occurrence distinct, so two
/// same-name, same-hash attachments at different positions stay separate.
/// When `None`, no MIME-part evidence was supplied: nothing is fabricated
/// (no header or part mention), and the fact is supported only by the
/// converted `pages`. With neither part evidence nor pages there is no
/// honest citation, so the ingest is refused with [`GraphError::NoMention`]
/// before any source or entity is recorded.
pub fn ingest_attachment(
    graph: &mut Graph,
    email: &Id,
    name: &str,
    content_hash: &str,
    part: Option<&[usize]>,
    pages: &[ConvertedPage],
) -> Result<Id, GraphError> {
    if !graph.sources.contains_key(email) {
        return Err(GraphError::UnknownSource(email.clone()));
    }
    // Refuse before mutating: absence of evidence is explicit, not papered over.
    if part.is_none() && !pages.iter().any(|page| !page.text.trim().is_empty()) {
        return Err(GraphError::NoMention);
    }
    let source = match part {
        Some(position) => Source::child_at(SourceKind::Attachment, name, content_hash, email, position),
        None => Source::child(SourceKind::Attachment, name, content_hash, email),
    };
    let source_id = graph.add_source(source)?;
    let pages_mentions = page_mentions(&source_id, pages);

    let mut mentions = Vec::new();
    if let Some(position) = part {
        mentions.push(Mention {
            source: email.clone(),
            locator: Locator::MimePart { path: position.to_vec() },
            text: name.to_owned(),
            provenance: Provenance::Header,
            confidence: None,
        });
    }
    mentions.extend(pages_mentions.iter().cloned());

    let document = match graph.add_entity_unique("document", name, &source_id, mentions)? {
        Added::Recorded(id) => id,
        // `document` is a core type, so this is unreachable in practice.
        Added::Held(_) => return Err(GraphError::NoMention),
    };
    // Cite the relation with the part mention when present, else the first page.
    let relation_mention = part
        .map(|position| Mention {
            source: email.clone(),
            locator: Locator::MimePart { path: position.to_vec() },
            text: name.to_owned(),
            provenance: Provenance::Header,
            confidence: None,
        })
        .or_else(|| pages_mentions.first().cloned());
    match relation_mention {
        Some(mention) => match graph.add_relation(&document, "attached_to", email, vec![mention])? {
            Added::Recorded(_) => Ok(source_id),
            // `attached_to` is a core predicate, so this is unreachable in practice.
            Added::Held(_) => Err(GraphError::NoMention),
        },
        None => Err(GraphError::NoMention),
    }
}
