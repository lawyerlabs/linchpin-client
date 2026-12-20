//! Step 3 acceptance: attachment adapter for caller-converted pages.
//! All data is synthetic.

use linchpin_graph::attachment::{ConvertedPage, ingest_attachment, page_mentions};
use linchpin_graph::{Bbox, Graph, GraphError, Id, Locator, Provenance, Source, SourceKind};

fn graph_with_email() -> (Graph, Id) {
    let mut g = Graph::new();
    let id = g.add_source(Source::new(SourceKind::Email, "thread/1.eml", "email-hash")).unwrap();
    (g, id)
}

fn page(index: usize, text: &str, bbox: Option<Bbox>, provenance: Provenance, confidence: Option<f32>) -> ConvertedPage {
    ConvertedPage { index, text: text.to_owned(), bbox, provenance, confidence }
}

fn bbox() -> Bbox {
    Bbox { x: 10.0, y: 20.0, width: 100.0, height: 30.0 }
}

#[test]
fn known_email_gains_attachment_source_document_and_relation() {
    let (mut g, email) = graph_with_email();
    let pages = vec![page(0, "Signed SPA", Some(bbox()), Provenance::NativeText, None)];
    let attachment = ingest_attachment(&mut g, &email, "SPA-final.pdf", "attachment-hash", Some(&[1]), &pages).unwrap();

    let source = &g.sources()[&attachment];
    assert_eq!(source.kind, SourceKind::Attachment);
    assert_eq!(source.path, "SPA-final.pdf");
    assert_eq!(source.parent, Some(email.clone()));
    assert_eq!(source.content_hash, "attachment-hash");

    let document = g.entities().values().find(|e| e.type_name == "document" && e.name == "SPA-final.pdf").expect("document entity");
    assert!(document.mentions.iter().any(|m| m.source == email
        && m.locator == Locator::MimePart { path: vec![1] }
        && m.text == "SPA-final.pdf"
        && m.provenance == Provenance::Header));
    assert!(document.mentions.iter().any(|m| m.locator == Locator::Page { page: 0, bbox: Some(bbox()) } && m.text == "Signed SPA"));

    assert!(g.relations().values().any(|r| r.subject == document.id && r.predicate == "attached_to" && r.object == email));
}

#[test]
fn unknown_email_is_rejected() {
    let mut g = Graph::new();
    let ghost = Id("src_missing".to_owned());
    assert_eq!(ingest_attachment(&mut g, &ghost, "SPA-final.pdf", "attachment-hash", Some(&[1]), &[]), Err(GraphError::UnknownSource(ghost)));
    assert!(g.sources().is_empty());
    assert!(g.entities().is_empty());
}

#[test]
fn page_mentions_keep_index_bbox_provenance_and_confidence_and_skip_blank() {
    let source = Id("src_attachment".to_owned());
    let pages = vec![
        page(2, "Completion payment due", Some(bbox()), Provenance::Ocr, Some(0.87)),
        page(3, "No layout", None, Provenance::NativeText, None),
        page(4, "   ", Some(bbox()), Provenance::Ocr, Some(0.5)),
    ];
    let mentions = page_mentions(&source, &pages);
    assert_eq!(mentions.len(), 2);
    assert_eq!(mentions[0].source, source);
    assert_eq!(mentions[0].locator, Locator::Page { page: 2, bbox: Some(bbox()) });
    assert_eq!(mentions[0].text, "Completion payment due");
    assert_eq!(mentions[0].provenance, Provenance::Ocr);
    assert_eq!(mentions[0].confidence, Some(0.87));
    assert_eq!(mentions[1].locator, Locator::Page { page: 3, bbox: None });
    assert_eq!(mentions[1].provenance, Provenance::NativeText);
    assert_eq!(mentions[1].confidence, None);
}

#[test]
fn same_file_attached_to_two_emails_gives_two_sources() {
    let mut g = linchpin_graph::Graph::new();
    let a = g.add_source(linchpin_graph::Source::new(linchpin_graph::SourceKind::Email, "a.eml", "ha")).unwrap();
    let b = g.add_source(linchpin_graph::Source::new(linchpin_graph::SourceKind::Email, "b.eml", "hb")).unwrap();
    let x = linchpin_graph::attachment::ingest_attachment(&mut g, &a, "SPA.pdf", "same", Some(&[1]), &[]).unwrap();
    let y = linchpin_graph::attachment::ingest_attachment(&mut g, &b, "SPA.pdf", "same", Some(&[1]), &[]).unwrap();
    assert_ne!(x, y);
}

#[test]
fn same_name_attachments_with_different_hashes_stay_distinct() {
    let (mut g, email) = graph_with_email();
    let a = ingest_attachment(&mut g, &email, "notes.txt", "hash-a", Some(&[1]), &[]).unwrap();
    let b = ingest_attachment(&mut g, &email, "notes.txt", "hash-b", Some(&[2]), &[]).unwrap();
    assert_ne!(a, b);
    let docs: Vec<_> = g.entities().values().filter(|e| e.type_name == "document" && e.name == "notes.txt").collect();
    assert_eq!(docs.len(), 2, "same-name attachments must not merge into one document");
    assert_eq!(g.relations().values().filter(|r| r.predicate == "attached_to" && r.object == email).count(), 2);
}

#[test]
fn attachment_metadata_cites_parent_mime_part_not_a_top_level_header() {
    let (mut g, email) = graph_with_email();
    let attachment = ingest_attachment(&mut g, &email, "notes.txt", "hash-a", Some(&[1]), &[]).unwrap();
    let document = g.entities().values().find(|e| e.type_name == "document").expect("document");
    assert!(document.mentions.iter().any(|m| {
        m.source == email && m.locator == Locator::MimePart { path: vec![1] } && m.text == "notes.txt" && m.provenance == Provenance::Header
    }));
    assert!(
        !document.mentions.iter().any(|m| matches!(m.locator, Locator::Header { .. })),
        "a part header must not be presented as a top-level header"
    );
    assert!(
        !document.mentions.iter().any(|m| m.source == attachment && matches!(m.locator, Locator::Page { .. })),
        "metadata must not be cited at a page the attachment does not have"
    );
    assert!(g.relations().values().any(|r| r.predicate == "attached_to"
        && r.object == email
        && r.mentions.iter().any(|m| m.source == email && matches!(m.locator, Locator::MimePart { .. }))));
}

#[test]
fn same_name_same_hash_at_different_part_positions_stay_distinct() {
    let (mut g, email) = graph_with_email();
    let a = ingest_attachment(&mut g, &email, "notes.txt", "same-hash", Some(&[0, 1]), &[]).unwrap();
    let b = ingest_attachment(&mut g, &email, "notes.txt", "same-hash", Some(&[0, 2]), &[]).unwrap();
    assert_ne!(a, b, "occurrence identity is the MIME part position, not name or hash alone");
    assert_eq!(g.entities().values().filter(|e| e.type_name == "document" && e.name == "notes.txt").count(), 2);
    assert_eq!(g.relations().values().filter(|r| r.predicate == "attached_to" && r.object == email).count(), 2);
}

#[test]
fn raw_cited_name_is_preserved_verbatim() {
    let (mut g, email) = graph_with_email();
    ingest_attachment(&mut g, &email, "My Notes (Final).TXT", "hash-raw", Some(&[3]), &[]).unwrap();
    let document = g.entities().values().find(|e| e.type_name == "document").expect("document");
    assert_eq!(document.name, "My Notes (Final).TXT");
    assert!(
        document.mentions.iter().any(|m| m.text == "My Notes (Final).TXT" && matches!(m.locator, Locator::MimePart { ref path } if path == &[3]))
    );
}

#[test]
fn caller_supplied_evidence_absent_is_explicit_and_fabricates_nothing() {
    let (mut g, email) = graph_with_email();
    let pages = vec![page(0, "Signed SPA", None, Provenance::NativeText, None)];
    let attachment = ingest_attachment(&mut g, &email, "SPA-final.pdf", "hash-a", None, &pages).unwrap();
    let document = g.entities().values().find(|e| e.type_name == "document").expect("document");
    assert!(document.mentions.iter().any(|m| m.source == attachment && matches!(m.locator, Locator::Page { page: 0, .. })));
    assert!(
        !document.mentions.iter().any(|m| matches!(m.locator, Locator::MimePart { .. } | Locator::Header { .. })),
        "no MIME-part or header evidence was supplied, so none may be invented"
    );
    // No pages and no part evidence: refuse rather than invent a citation.
    let (mut g2, email2) = graph_with_email();
    assert_eq!(ingest_attachment(&mut g2, &email2, "SPA-final.pdf", "hash-a", None, &[]), Err(GraphError::NoMention));
    assert!(g2.sources().len() == 1 && g2.entities().is_empty(), "refused ingest leaves no orphan source or entity");
}
