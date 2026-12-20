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
pub fn ingest_attachment(graph: &mut Graph, email: &Id, name: &str, content_hash: &str, pages: &[ConvertedPage]) -> Result<Id, GraphError> {
    if !graph.sources.contains_key(email) {
        return Err(GraphError::UnknownSource(email.clone()));
    }
    let mut source = Source::new(SourceKind::Attachment, name, content_hash);
    source.parent = Some(email.clone());
    let source_id = graph.add_source(source)?;

    let header_mention = Mention {
        source: source_id.clone(),
        locator: Locator::Page { page: 0, bbox: None },
        text: name.to_owned(),
        provenance: Provenance::Header,
        confidence: None,
    };
    let mut mentions = vec![header_mention.clone()];
    mentions.extend(page_mentions(&source_id, pages));

    let document = match graph.add_entity("document", name, mentions)? {
        Added::Recorded(id) => id,
        // `document` is a core type, so this is unreachable in practice.
        Added::Held(_) => return Err(GraphError::NoMention),
    };
    match graph.add_relation(&document, "attached_to", email, vec![header_mention])? {
        Added::Recorded(_) => Ok(source_id),
        // `attached_to` is a core predicate, so this is unreachable in practice.
        Added::Held(_) => Err(GraphError::NoMention),
    }
}
