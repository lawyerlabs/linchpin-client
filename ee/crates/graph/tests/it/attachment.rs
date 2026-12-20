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
    let attachment = ingest_attachment(&mut g, &email, "SPA-final.pdf", "attachment-hash", &pages).unwrap();

    let source = &g.sources[&attachment];
    assert_eq!(source.kind, SourceKind::Attachment);
    assert_eq!(source.path, "SPA-final.pdf");
    assert_eq!(source.parent, Some(email.clone()));
    assert_eq!(source.content_hash, "attachment-hash");

    let document = g.entities.values().find(|e| e.type_name == "document" && e.name == "SPA-final.pdf").expect("document entity");
    assert!(document.mentions.iter().any(|m| m.source == attachment
        && m.locator == Locator::Page { page: 0, bbox: None }
        && m.text == "SPA-final.pdf"
        && m.provenance == Provenance::Header));
    assert!(document.mentions.iter().any(|m| m.locator == Locator::Page { page: 0, bbox: Some(bbox()) } && m.text == "Signed SPA"));

    assert!(g.relations.values().any(|r| r.subject == document.id && r.predicate == "attached_to" && r.object == email));
}

#[test]
fn unknown_email_is_rejected() {
    let mut g = Graph::new();
    let ghost = Id("src_missing".to_owned());
    assert_eq!(ingest_attachment(&mut g, &ghost, "SPA-final.pdf", "attachment-hash", &[]), Err(GraphError::UnknownSource(ghost)));
    assert!(g.sources.is_empty());
    assert!(g.entities.is_empty());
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
    let x = linchpin_graph::attachment::ingest_attachment(&mut g, &a, "SPA.pdf", "same", &[]).unwrap();
    let y = linchpin_graph::attachment::ingest_attachment(&mut g, &b, "SPA.pdf", "same", &[]).unwrap();
    assert_ne!(x, y);
}
