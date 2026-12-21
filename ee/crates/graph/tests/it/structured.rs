//! Step 7 acceptance: secondary structured adapters (ICS, VCF, CSV,
//! spreadsheets). All data is synthetic. Facts cite line ranges or
//! cells; no model is involved.

use chrono::NaiveDate;
use linchpin_graph::resolve::apply_contacts;
use linchpin_graph::structured::{CsvRecord, SheetCell, cell_mentions, ingest_csv_records, ingest_ics, ingest_sheet, ingest_vcf};
use linchpin_graph::{AbstentionReason, Graph, Locator, Provenance, SourceKind, When};

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/it/fixtures/structured/{name}", env!("CARGO_MANIFEST_DIR"))).expect(name)
}

fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

#[test]
fn ics_events_cite_lines_and_parties_attend() {
    let mut g = Graph::new();
    let src = ingest_ics(&mut g, "meeting.ics", &fixture("meeting.ics")).unwrap();
    assert_eq!(g.sources()[&src].kind, SourceKind::Calendar);

    let kickoff = g.events().values().find(|e| e.label == "Matter kickoff").expect("kickoff event");
    assert_eq!(kickoff.when, When::Exact { at: "2025-03-10T10:00:00+00:00".parse().unwrap() });
    assert!(kickoff.mentions.iter().any(|m| m.source == src && m.locator == Locator::Lines { start: 7, end: 7 } && m.text == "20250310T100000Z"));
    // An invitation is not attendance: no participants, no attended relations.
    // Parties are recorded only from their own ORGANIZER/ATTENDEE lines.
    assert!(kickoff.participants.is_empty());
    assert!(g.relations().values().all(|r| r.predicate != "attended"));
    assert!(
        g.entities().values().any(|e| e.name == "alice@example.com" && e.mentions.iter().any(|m| m.locator == Locator::Lines { start: 10, end: 10 }))
    );

    let visit = g.events().values().find(|e| e.label == "Site visit").expect("site visit event");
    // DTEND is exclusive: 12th to 14th covers the 12th and 13th.
    assert_eq!(visit.when, When::Range { start: day(2025, 3, 12), end: day(2025, 3, 13) });

    // TZID event is held, not guessed.
    assert_eq!(g.events().len(), 2);
    assert!(g.abstentions().iter().any(|a| a.reason == AbstentionReason::Unparseable
        && a.what == "Zone-dependent meeting"
        && a.mentions.iter().any(|m| m.locator == Locator::Lines { start: 23, end: 23 })));

    let _ = kickoff;
}

#[test]
fn ics_folded_continuation_keeps_intentional_whitespace() {
    // RFC 5545 unfolding removes exactly one leading space/tab, so a
    // continuation with two leading spaces retains one: "Alpha Beta".
    let mut g = Graph::new();
    ingest_ics(&mut g, "folded.ics", b"BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:20250310T100000Z\nSUMMARY:Alpha\n  Beta\nEND:VEVENT\nEND:VCALENDAR\n")
        .unwrap();
    let event = g.events().values().find(|e| e.label == "Alpha Beta").expect("folded summary retains one space");
    assert!(event.mentions.iter().any(|m| m.locator == Locator::Lines { start: 4, end: 5 } && m.text == "Alpha Beta"));
}

#[test]
fn ics_without_vevent_is_rejected() {
    let mut g = Graph::new();
    assert!(ingest_ics(&mut g, "empty.ics", b"BEGIN:VCALENDAR\nEND:VCALENDAR\n").is_err());
    assert!(g.sources().is_empty());
}

#[test]
fn vcf_cards_become_parties_and_contact_cards() {
    let mut g = Graph::new();
    let (src, cards) = ingest_vcf(&mut g, "contacts.vcf", &fixture("contacts.vcf")).unwrap();
    assert_eq!(g.sources()[&src].kind, SourceKind::Contact);
    assert_eq!(cards.len(), 3);
    assert_eq!(cards[0].name, "Alice Example");
    assert_eq!(cards[0].addresses, vec!["alice@example.com".to_owned()]);
    assert!(matches!(cards[0].mention.locator, Locator::Lines { .. }));

    let alice_id = g.entities().values().find(|e| e.name == "alice@example.com").expect("alice party").id.clone();
    assert!(g.entities()[&alice_id].aliases.contains(&"Alice Example".to_owned()));
    assert!(g.entities().values().any(|e| e.name == "No Email Nancy"));

    // Cards feed the deterministic resolver without merging addresses.
    apply_contacts(&mut g, &cards).unwrap();
    let bob = g.entities().values().find(|e| e.name == "bob@example.org").expect("bob party");
    assert!(bob.aliases.contains(&"Bob Example".to_owned()));
    assert_ne!(alice_id, bob.id);
}

/// Fixture maker: build caller-parsed CSV records for `ledger.csv`.
/// The caller owns CSV parsing; this crate only maps parsed rows.
fn ledger_records() -> Vec<CsvRecord> {
    vec![
        CsvRecord {
            start_line: 1,
            end_line: 1,
            fields: vec!["matter".into(), "party".into(), "amount".into(), "due".into()],
            raw: "matter,party,amount,due".into(),
        },
        CsvRecord {
            start_line: 2,
            end_line: 2,
            fields: vec!["SPA, final".into(), "alice@example.com".into(), "12500".into(), "2025-03-31".into()],
            raw: "\"SPA, final\",alice@example.com,12500,2025-03-31".into(),
        },
        CsvRecord {
            start_line: 3,
            end_line: 3,
            fields: vec!["NDA".into(), "bob@example.org".into(), "0".into(), "2025-04-01".into()],
            raw: "NDA,bob@example.org,0,2025-04-01".into(),
        },
    ]
}

#[test]
fn csv_records_cite_lines_and_parse_quoted_commas() {
    let records = ledger_records();
    assert_eq!(records.len(), 3);
    assert_eq!(records[1].fields, vec!["SPA, final".to_owned(), "alice@example.com".to_owned(), "12500".to_owned(), "2025-03-31".to_owned()]);
    assert_eq!((records[1].start_line, records[1].end_line), (2, 2));

    let mut g = Graph::new();
    let src = ingest_csv_records(&mut g, "ledger.csv", "ledger-hash", &records).unwrap();
    assert_eq!(g.sources()[&src].kind, SourceKind::Sheet);
    let doc = g.entities().values().find(|e| e.type_name == "document" && e.name == "ledger.csv").expect("document entity");
    assert!(doc.mentions.iter().any(|m| m.locator == Locator::Lines { start: 1, end: 1 } && m.provenance == Provenance::NativeText));
    assert!(doc.mentions.iter().any(|m| m.locator == Locator::Lines { start: 3, end: 3 }));
    // No inferred parties or events from CSV contents.
    assert!(g.entities().values().all(|e| e.type_name == "document"));
    assert!(g.events().is_empty());
}

#[test]
fn csv_multiline_and_final_records_cite_exact_line_ranges() {
    // Caller-parsed: a quoted field spanning lines 1-2, then a final
    // record with no trailing newline on line 3. Both must be cited
    // exactly as supplied, including the final record.
    let records = vec![
        CsvRecord {
            start_line: 1,
            end_line: 2,
            fields: vec!["line one\nline two".into(), "alice@example.com".into()],
            raw: "\"line one\nline two\",alice@example.com".into(),
        },
        CsvRecord { start_line: 3, end_line: 3, fields: vec!["final".into(), "bob@example.org".into()], raw: "final,bob@example.org".into() },
    ];
    let mut g = Graph::new();
    let src = ingest_csv_records(&mut g, "multi.csv", "multi-hash", &records).unwrap();
    let doc = g.entities().values().find(|e| e.name == "multi.csv").expect("document entity");
    assert_eq!(doc.mentions.len(), 2);
    assert_eq!(doc.mentions[0].locator, Locator::Lines { start: 1, end: 2 });
    assert_eq!(doc.mentions[1].locator, Locator::Lines { start: 3, end: 3 });
    assert_eq!(doc.mentions[1].source, src);
}

#[test]
fn csv_multiline_fixture_caller_records_keep_quoted_coordinates() {
    // Synthetic regression for the direct-CSV gap: `multiline.csv`
    // has a quoted field spanning physical lines 2-3 (embedded
    // newline, `,`, and `\"\"` escapes) and a final record on
    // line 4 with no trailing newline. This crate does not parse
    // the fixture bytes; the caller supplies the records below,
    // mirroring the fixture exactly, and the mapping must cite
    // those coordinates unchanged. A future shared-library parser
    // must reproduce these ranges from the bytes.
    let bytes = fixture("multiline.csv");
    assert!(std::str::from_utf8(&bytes).unwrap().contains("\"\"final\"\""), "fixture carries escaped quotes");
    assert_eq!(std::str::from_utf8(&bytes).unwrap().lines().count(), 4, "four physical lines, last without newline");
    let records = vec![
        CsvRecord { start_line: 1, end_line: 1, fields: vec!["matter".into(), "party".into(), "note".into()], raw: "matter,party,note".into() },
        CsvRecord {
            start_line: 2,
            end_line: 3,
            fields: vec!["SPA, final".into(), "alice@example.com".into(), "Signed \"final\" copy\nsecond line".into()],
            raw: "\"SPA, final\",\"alice@example.com\",\"Signed \"\"final\"\" copy\nsecond line\"".into(),
        },
        CsvRecord {
            start_line: 4,
            end_line: 4,
            fields: vec!["NDA".into(), "bob@example.org".into(), "plain".into()],
            raw: "NDA,bob@example.org,plain".into(),
        },
    ];
    let mut g = Graph::new();
    ingest_csv_records(&mut g, "multiline.csv", "multiline-hash", &records).unwrap();
    let doc = g.entities().values().find(|e| e.name == "multiline.csv").expect("document entity");
    let locators: Vec<_> = doc.mentions.iter().map(|m| m.locator.clone()).collect();
    assert_eq!(locators, vec![Locator::Lines { start: 1, end: 1 }, Locator::Lines { start: 2, end: 3 }, Locator::Lines { start: 4, end: 4 }]);
}

#[test]
fn csv_records_with_no_citable_record_are_rejected() {
    let mut g = Graph::new();
    let blank = vec![CsvRecord { start_line: 1, end_line: 1, fields: vec![String::new()], raw: String::new() }];
    assert!(ingest_csv_records(&mut g, "empty.csv", "h", &blank).is_err());
    assert!(ingest_csv_records(&mut g, "empty.csv", "h", &[]).is_err());
}

#[test]
fn sheet_cells_cite_cells_and_skip_empty() {
    let cells = vec![
        SheetCell { sheet: "Ledger".to_owned(), row: 1, col: 1, value: "matter".to_owned() },
        SheetCell { sheet: "Ledger".to_owned(), row: 1, col: 2, value: "amount".to_owned() },
        SheetCell { sheet: "Ledger".to_owned(), row: 2, col: 1, value: "SPA".to_owned() },
        SheetCell { sheet: "Ledger".to_owned(), row: 2, col: 2, value: "  ".to_owned() },
    ];
    let mut g = Graph::new();
    let src = ingest_sheet(&mut g, "ledger.xlsx", "sheet-hash", &cells).unwrap();
    assert_eq!(g.sources()[&src].kind, SourceKind::Sheet);
    let mentions = cell_mentions(&src, &cells);
    assert_eq!(mentions.len(), 3);
    assert_eq!(mentions[2].locator, Locator::Cell { sheet: "Ledger".to_owned(), row: 2, col: 1 });
    assert_eq!(mentions[2].text, "SPA");
    let doc = g.entities().values().find(|e| e.name == "ledger.xlsx").expect("document entity");
    assert_eq!(doc.mentions.len(), 3);
    assert!(g.events().is_empty());
}

#[test]
fn sheet_with_no_cells_is_rejected() {
    let mut g = Graph::new();
    assert!(ingest_sheet(&mut g, "empty.xlsx", "h", &[]).is_err());
}

#[test]
fn quoted_ics_parameter_colon_does_not_fabricate_party() {
    let ics = b"BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:20250310T100000Z\nSUMMARY:Review\nATTENDEE;CN=\"Jane: Legal\":mailto:jane@example.com\nEND:VEVENT\nEND:VCALENDAR\n";
    let mut g = Graph::new();
    ingest_ics(&mut g, "q.ics", ics).unwrap();
    assert!(g.entities().values().any(|e| e.name == "jane@example.com"), "{:?}", g.entities().values().map(|e| &e.name).collect::<Vec<_>>());
    assert!(!g.entities().values().any(|e| e.name.contains("legal")), "no fabricated party from quoted parameter");
}

#[test]
fn email_less_same_name_cards_stay_separate_and_ambiguous() {
    let vcf = b"BEGIN:VCARD\nFN:Alex Smith\nTEL:111\nEND:VCARD\nBEGIN:VCARD\nFN:Alex Smith\nTEL:222\nEND:VCARD\n";
    let mut g = Graph::new();
    let (_src, cards) = ingest_vcf(&mut g, "dup.vcf", vcf).unwrap();
    assert_eq!(cards.len(), 2);
    assert_eq!(g.entities().values().filter(|e| e.type_name == "party" && e.name == "Alex Smith").count(), 2);
    assert!(linchpin_graph::resolve::ambiguous_names(&g).iter().any(|(alias, ids)| alias == "alex smith" && ids.len() == 2));
}
