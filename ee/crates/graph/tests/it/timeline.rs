//! Step 5 acceptance: timeline view.
//! All data is synthetic.

use chrono::NaiveDate;
use linchpin_graph::email::ingest_eml;
use linchpin_graph::timeline::{timeline, to_markdown};
use linchpin_graph::{Added, Graph, Id, Locator, Mention, Provenance, Source, SourceKind, When};

fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/it/fixtures/thread/{name}", env!("CARGO_MANIFEST_DIR"))).expect(name)
}

fn mention(source: &Id, text: &str) -> Vec<Mention> {
    vec![Mention {
        source: source.clone(),
        locator: Locator::Header { name: "Date".to_owned() },
        text: text.to_owned(),
        provenance: Provenance::Header,
        confidence: None,
    }]
}

fn recorded(added: Added) -> Id {
    match added {
        Added::Recorded(id) => id,
        Added::Held(reason) => panic!("held: {reason:?}"),
    }
}

#[test]
fn email_thread_timeline_has_three_entries_sorted_by_time() {
    let mut g = Graph::new();
    for name in ["1-root.eml", "2-reply.eml", "3-reply-to-reply.eml"] {
        ingest_eml(&mut g, &format!("thread/{name}"), &fixture(name)).unwrap();
    }
    let entries = timeline(&g);
    assert_eq!(entries.len(), 3);
    assert_eq!(entries.iter().map(|e| e.day).collect::<Vec<_>>(), vec![day(2025, 3, 3), day(2025, 3, 4), day(2025, 3, 5)]);
    assert!(entries.iter().all(|e| e.label == "Email sent"));
    assert_eq!(entries[0].participants, vec!["alice@example.com".to_owned()]);
    assert_eq!(entries[0].sources, vec!["thread/1-root.eml".to_owned()]);
    assert_eq!(entries[2].participants, vec!["carol@example.org".to_owned()]);
    assert!(entries[0].event != entries[1].event);
}

#[test]
fn relative_date_with_anchor_resolves_and_without_anchor_is_held() {
    let mut g = Graph::new();
    let src = g.add_source(Source::new(SourceKind::Email, "thread/1.eml", "hash-1")).unwrap();
    let signed = recorded(g.add_event("SPA signed", When::Day { date: day(2025, 3, 1) }, vec![], mention(&src, "signed")).unwrap());
    recorded(
        g.add_event("Completion payment due", When::Relative { days: 30, anchor: signed }, vec![], mention(&src, "30 days after signing")).unwrap(),
    );
    let missing = Id("evt_missing".to_owned());
    assert_eq!(
        g.add_event("Other payment due", When::Relative { days: 10, anchor: missing }, vec![], mention(&src, "10 days after signing")),
        Ok(Added::Held(linchpin_graph::AbstentionReason::NoAnchor))
    );

    let entries = timeline(&g);
    assert_eq!(entries.len(), 2);
    let due = entries.iter().find(|e| e.label == "Completion payment due").expect("resolved relative event");
    assert_eq!(due.day, day(2025, 3, 31));
    assert!(!entries.iter().any(|e| e.label == "Other payment due"));

    let md = to_markdown(&g);
    assert!(md.contains("- **2025-03-31** Completion payment due"), "{md}");
    assert!(md.contains("- no_anchor: Other payment due"), "{md}");
    assert!(!md.contains("Other payment due \u{2014}"), "{md}");
}

#[test]
fn two_mentions_of_same_event_give_one_entry_with_both_sources() {
    let mut g = Graph::new();
    let a = g.add_source(Source::new(SourceKind::Email, "a.eml", "hash-a")).unwrap();
    let b = g.add_source(Source::new(SourceKind::Email, "b.eml", "hash-b")).unwrap();
    let when = When::Day { date: day(2025, 3, 31) };
    recorded(g.add_event("Payment due", when.clone(), vec![], mention(&a, "due 31 March")).unwrap());
    recorded(g.add_event("Payment due", when, vec![], mention(&b, "deadline")).unwrap());

    let entries = timeline(&g);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].sources, vec!["a.eml".to_owned(), "b.eml".to_owned()]);
    assert_eq!(entries[0].day, day(2025, 3, 31));
}

#[test]
fn markdown_has_all_section_headings() {
    let mut g = Graph::new();
    let src = g.add_source(Source::new(SourceKind::Email, "a.eml", "hash-a")).unwrap();
    recorded(g.add_event("Payment due", When::Day { date: day(2025, 3, 31) }, vec![], mention(&src, "due")).unwrap());
    let md = to_markdown(&g);
    assert!(md.starts_with("# Matter timeline"), "{md}");
    assert!(md.contains("## Held for review"), "{md}");
    assert!(md.contains("## Ambiguous names"), "{md}");
    assert!(md.contains("- **2025-03-31** Payment due"), "{md}");
}
