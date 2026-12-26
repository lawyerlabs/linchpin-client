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
fn ics_valarm_properties_do_not_leak_into_event() {
    let mut g = Graph::new();
    ingest_ics(
        &mut g,
        "alarm.ics",
        b"BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:20250310T100000Z\nSUMMARY:Real\nBEGIN:VALARM\nSUMMARY:Leaked\nDTSTART:20200101T000000Z\nATTENDEE:mailto:leak@example.com\nEND:VALARM\nEND:VEVENT\nEND:VCALENDAR\n",
    )
    .unwrap();
    assert_eq!(g.events().len(), 1);
    assert_eq!(g.events().values().next().unwrap().label, "Real");
    assert!(!g.entities().values().any(|e| e.name == "leak@example.com"));
}

#[test]
fn ics_timezone_subcomponents_do_not_supply_event_properties() {
    let mut g = Graph::new();
    let bytes = b"BEGIN:VCALENDAR\nBEGIN:VTIMEZONE\nTZID:Synthetic/Zone\nBEGIN:STANDARD\nDTSTART:20000101T000000\nEND:STANDARD\nEND:VTIMEZONE\nBEGIN:VEVENT\nDTSTART;TZID=Synthetic/Zone:20250310T100000\nSUMMARY:Zoned\nEND:VEVENT\nEND:VCALENDAR\n";
    ingest_ics(&mut g, "zoned.ics", bytes).unwrap();
    assert!(g.events().is_empty());
    assert!(g.abstentions().iter().any(|a| a.what == "Zoned" && a.reason == AbstentionReason::Unparseable));
}

#[test]
fn ics_malformed_boundaries_reject_without_mutation() {
    for bytes in [
        &b"BEGIN:VEVENT\nDTSTART:20250310T100000Z\nEND:VEVENT\n"[..], // no VCALENDAR
        b"BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:20250310T100000Z\nEND:VCALENDAR\n", // unclosed VEVENT / mismatched
        b"BEGIN:VCALENDAR\nBEGIN:VEVENT\nBEGIN:VEVENT\nEND:VEVENT\nEND:VEVENT\nEND:VCALENDAR\n", // nested VEVENT
        b"BEGIN:VCALENDAR\nBEGIN:VEVENT\nBEGIN:VTODO\nEND:VTODO\nEND:VEVENT\nEND:VCALENDAR\n", // unsupported nested component
        b"BEGIN:VCALENDAR\nEND:VEVENT\nEND:VCALENDAR\n", // stray END
        b"BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:20250310T100000Z\nEND:VEVENT\n", // unclosed VCALENDAR
        b"BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:20250310T100000Z\nEND:VEVENT\nEND:VCALENDAR\nBEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:20250311T100000Z\nEND:VEVENT\nEND:VCALENDAR\n", // second top-level calendar after close (stack validation still accepts? no: reject duplicate root)
    ] {
        let mut g = Graph::new();
        assert!(ingest_ics(&mut g, "bad.ics", bytes).is_err(), "{bytes:?}");
        assert!(g.sources().is_empty() && g.events().is_empty() && g.entities().is_empty() && g.abstentions().is_empty());
    }
}

#[test]
fn vcf_nested_and_unclosed_reject_without_mutation() {
    for bytes in [
        &b"BEGIN:VCARD\nFN:Alice\nBEGIN:VCARD\nFN:Leaked\nEND:VCARD\nEND:VCARD\n"[..],
        b"BEGIN:VCARD\nFN:Alice\n",                        // unclosed
        b"END:VCARD\n",                                    // stray
        b"FN:Outside\nBEGIN:VCARD\nFN:Alice\nEND:VCARD\n", // property outside card
    ] {
        let mut g = Graph::new();
        assert!(ingest_vcf(&mut g, "bad.vcf", bytes).is_err(), "{bytes:?}");
        assert!(g.sources().is_empty() && g.entities().is_empty());
    }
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

#[test]
fn malformed_colonless_line_after_valid_component_fails_closed() {
    let mut g = Graph::new();
    ingest_ics(&mut g, "seed.ics", b"BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:20250310T100000Z\nSUMMARY:Seed\nEND:VEVENT\nEND:VCALENDAR\n").unwrap();
    let before = g.clone();
    assert!(
        ingest_ics(
            &mut g,
            "bad.ics",
            b"BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:20250311T100000Z\nSUMMARY:Ok\nEND:VEVENT\nGARBAGE LINE\nEND:VCALENDAR\n"
        )
        .is_err()
    );
    assert_eq!(g, before);
    // vCard variant
    assert!(ingest_vcf(&mut g, "bad.vcf", b"BEGIN:VCARD\nFN:Alice\nEMAIL:alice@example.com\nNO COLON\nEND:VCARD\n").is_err());
    assert_eq!(g, before);
}

#[test]
fn duplicate_singletons_rejected_and_graph_unchanged() {
    let mut g = Graph::new();
    ingest_ics(&mut g, "seed.ics", b"BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:20250310T100000Z\nSUMMARY:Seed\nEND:VEVENT\nEND:VCALENDAR\n").unwrap();
    let before = g.clone();
    for bytes in [
        b"BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:20250310T100000Z\nDTSTART:20250310T100000Z\nEND:VEVENT\nEND:VCALENDAR\n".as_slice(),
        b"BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:20250310T100000Z\nDTEND:20250311T100000Z\nDTEND:20250312T100000Z\nEND:VEVENT\nEND:VCALENDAR\n",
        b"BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:20250310T100000Z\nSUMMARY:One\nSUMMARY:Two\nEND:VEVENT\nEND:VCALENDAR\n",
        b"BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:20250310T100000Z\nORGANIZER:mailto:a@example.com\nORGANIZER:mailto:b@example.com\nEND:VEVENT\nEND:VCALENDAR\n",
    ] {
        assert!(ingest_ics(&mut g, "dup.ics", bytes).is_err(), "{bytes:?}");
        assert_eq!(g, before);
    }
    assert!(ingest_vcf(&mut g, "dup.vcf", b"BEGIN:VCARD\nFN:Alice\nFN:Alice Again\nEMAIL:alice@example.com\nEND:VCARD\n").is_err());
    assert_eq!(g, before);
}

#[test]
fn malformed_tzid_and_quoted_attendee_headers_rejected_graph_unchanged() {
    let mut g = Graph::new();
    ingest_ics(&mut g, "seed.ics", b"BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:20250310T100000Z\nSUMMARY:Seed\nEND:VEVENT\nEND:VCALENDAR\n").unwrap();
    let before = g.clone();
    // Each would evade the TZID abstention or mis-split if the header
    // were split naively at the first `:`/`;`.
    for bad in [
        b"DTSTART;TZID =Synthetic/Zone:20250310T100000".as_slice(),
        b"DTSTART; TZID=Synthetic/Zone:20250310T100000",
        b"DTSTART;TZID=:20250310T100000",
        b"DTSTART;TZID=\"Synthetic/Zone:20250310T100000",
        b"DTSTART;TZID=Synthetic\"/Zone\":20250310T100000",
        b"DTSTART;=Synthetic/Zone:20250310T100000",
        b"DTSTART :20250310T100000Z",
    ] {
        let bytes = [&b"BEGIN:VCALENDAR\nBEGIN:VEVENT\n"[..], bad, b"\nSUMMARY:Zoned\nEND:VEVENT\nEND:VCALENDAR\n"].concat();
        assert!(ingest_ics(&mut g, "bad.ics", &bytes).is_err(), "{bad:?}");
        assert_eq!(g, before);
    }
    // Text outside the quotes of a quoted parameter value is ambiguous.
    for bad in [b"ATTENDEE;CN=\"a\"b:mailto:a@example.com".as_slice(), b"ATTENDEE;CN=\"Alice:mailto:a@example.com"] {
        let bytes = [&b"BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:20250310T100000Z\n"[..], bad, b"\nEND:VEVENT\nEND:VCALENDAR\n"].concat();
        assert!(ingest_ics(&mut g, "bad.ics", &bytes).is_err(), "{bad:?}");
        assert_eq!(g, before);
    }
    let ambiguous = b"BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:20250310T100000Z\nATTENDEE;CN=a:b:mailto:a@example.com\nEND:VEVENT\nEND:VCALENDAR\n";
    // The value is not a `mailto:` address: held, and no party is made of it.
    let mut held = before.clone();
    ingest_ics(&mut held, "ambiguous.ics", ambiguous).unwrap();
    assert_eq!(held.entities(), before.entities());
    assert!(held.abstentions().iter().any(|a| a.what == "ATTENDEE address"));
    let boundary_params = b"BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:20250310T100000Z\nEND;X=1:VEVENT\nEND:VCALENDAR\n";
    assert!(ingest_ics(&mut g, "boundary.ics", boundary_params).is_err());
    assert_eq!(g, before);
    let ambiguous_summary =
        b"BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:20250310T100000Z\nSUMMARY;X-URL=http://host:8080/path:Text\nEND:VEVENT\nEND:VCALENDAR\n";
    assert!(ingest_ics(&mut g, "summary.ics", ambiguous_summary).is_err());
    assert_eq!(g, before);
    // Grouped fields are unsupported rather than silently omitted, even
    // when a separate ungrouped property would otherwise anchor the card.
    assert!(ingest_vcf(&mut g, "grouped.vcf", b"BEGIN:VCARD\nitem1.FN:Alice\nitem1.EMAIL:alice@example.com\nEND:VCARD\n").is_err());
    assert_eq!(g, before);
    assert!(ingest_vcf(&mut g, "mixed.vcf", b"BEGIN:VCARD\nFN:Alice\nitem1.EMAIL:alice@example.com\nEND:VCARD\n").is_err());
    assert_eq!(g, before);
    for bytes in [
        b"BEGIN:VCARD\nFN;ENCODING=QUOTED-PRINTABLE:Alice=20Example\nEND:VCARD\n".as_slice(),
        b"BEGIN:VCARD\nFN;CHARSET=ISO-8859-1:Alice\nEND:VCARD\n",
        b"BEGIN:VCARD\nFN:Alice\\qExample\nEND:VCARD\n",
    ] {
        assert!(ingest_vcf(&mut g, "unsupported.vcf", bytes).is_err());
        assert_eq!(g, before);
    }
    let (_, cards) = ingest_vcf(&mut g, "b.vcf", b"BEGIN:VCARD\nFN:Alice\nEMAIL:b:mailto:a@example.com\nEND:VCARD\n").unwrap();
    assert!(cards[0].addresses.is_empty());
    assert!(!g.entities().values().any(|e| e.name.contains('@')));
}

#[test]
fn mismatched_date_value_type_is_held_instead_of_guessed() {
    for line in ["DTSTART;VALUE=DATE:20250310T100000Z", "DTSTART;VALUE=DATE-TIME:20250310"] {
        let mut g = Graph::new();
        let input = format!("BEGIN:VCALENDAR\nBEGIN:VEVENT\n{line}\nSUMMARY:Synthetic\nEND:VEVENT\nEND:VCALENDAR\n");
        ingest_ics(&mut g, "mismatch.ics", input.as_bytes()).unwrap();
        assert!(g.events().is_empty());
        assert!(g.abstentions().iter().any(|a| a.reason == AbstentionReason::Unparseable));
    }
}

#[test]
fn invalid_or_incompatible_end_is_held() {
    for (start, end) in [
        ("20250310", "20250309"),
        ("20250310", "20250311T100000Z"),
        ("20250310T100000Z", "20250310"),
        ("20250310T100000Z", "20250310T090000Z"),
        ("20250310T100000Z", "20250310T110000"),
        ("20250310", "not-a-date"),
    ] {
        let mut g = Graph::new();
        let input = format!("BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:{start}\nDTEND:{end}\nSUMMARY:Synthetic\nEND:VEVENT\nEND:VCALENDAR\n");
        ingest_ics(&mut g, "invalid-end.ics", input.as_bytes()).unwrap();
        assert!(g.events().is_empty());
        assert!(g.abstentions().iter().any(|a| a.reason == AbstentionReason::Unparseable));
    }
}

#[test]
fn vcard_without_usable_fn_or_email_rejected() {
    let mut g = Graph::new();
    for bytes in [b"BEGIN:VCARD\nTEL:+1\nEND:VCARD\n".as_slice(), b"BEGIN:VCARD\nFN:\nEND:VCARD\n"] {
        assert!(ingest_vcf(&mut g, "noanchor.vcf", bytes).is_err(), "{bytes:?}");
        assert!(g.sources().is_empty() && g.entities().is_empty());
    }
    // Email-only card anchors on the EMAIL line, not line 1.
    let (_, cards) = ingest_vcf(&mut g, "emailonly.vcf", b"BEGIN:VCARD\nEMAIL:solo@example.com\nEND:VCARD\n").unwrap();
    assert_eq!(cards[0].mention.locator, Locator::Lines { start: 2, end: 2 });
}

#[test]
fn oversized_input_rejected() {
    let mut g = Graph::new();
    let mut bytes = b"BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:20250310T100000Z\nSUMMARY:".to_vec();
    bytes.extend(std::iter::repeat_n(b'x', 1024 * 1024));
    bytes.extend_from_slice(b"\nEND:VEVENT\nEND:VCALENDAR\n");
    assert!(ingest_ics(&mut g, "big.ics", &bytes).is_err());
    assert!(g.sources().is_empty());
}

#[test]
fn multiple_emails_and_attendees_preserved() {
    let mut g = Graph::new();
    ingest_ics(&mut g, "multi.ics", b"BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:20250310T100000Z\nSUMMARY:Multi\nATTENDEE:mailto:a@example.com\nATTENDEE:mailto:b@example.com\nEND:VEVENT\nEND:VCALENDAR\n").unwrap();
    assert!(g.entities().values().any(|e| e.name == "a@example.com"));
    assert!(g.entities().values().any(|e| e.name == "b@example.com"));
    let (_, cards) = ingest_vcf(&mut g, "multi.vcf", b"BEGIN:VCARD\nFN:Multi\nEMAIL:a@example.com\nEMAIL:b@example.com\nEND:VCARD\n").unwrap();
    assert_eq!(cards[0].addresses, vec!["a@example.com".to_owned(), "b@example.com".to_owned()]);
}

#[test]
fn unsupported_calendar_component_rejected() {
    let mut g = Graph::new();
    assert!(
        ingest_ics(
            &mut g,
            "todo.ics",
            b"BEGIN:VCALENDAR\nBEGIN:VTODO\nSUMMARY:Todo\nEND:VTODO\nBEGIN:VEVENT\nDTSTART:20250310T100000Z\nEND:VEVENT\nEND:VCALENDAR\n"
        )
        .is_err()
    );
    assert!(g.sources().is_empty());
}

/// One synthetic event holding `lines`.
fn event_ics(lines: &str) -> String {
    format!("BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:20250310T100000Z\n{lines}\nEND:VEVENT\nEND:VCALENDAR\n")
}

fn parties(g: &Graph) -> Vec<&str> {
    g.entities().values().map(|e| e.name.as_str()).collect()
}

#[test]
fn fold_before_the_colon_is_joined_before_the_header_is_split() {
    let mut g = Graph::new();
    ingest_ics(&mut g, "fold.ics", event_ics("ATTENDEE;CN=\"Jane Smith\";ROLE=REQ-\n PARTICIPANT\n :mailto:jane@example.com").as_bytes()).unwrap();
    assert_eq!(parties(&g), ["jane@example.com"]);
    let lines: Vec<_> = g.entities().values().flat_map(|e| e.mentions.iter().map(|m| m.locator.clone())).collect();
    assert_eq!(lines, [Locator::Lines { start: 4, end: 6 }]);
}

#[test]
fn unquoted_space_in_a_parameter_value_is_accepted() {
    let mut g = Graph::new();
    ingest_ics(&mut g, "cn.ics", event_ics("ATTENDEE;CN=Jane Smith:mailto:jane@example.com").as_bytes()).unwrap();
    assert_eq!(parties(&g), ["jane@example.com"]);
}

#[test]
fn encoding_on_a_property_that_is_not_read_is_accepted() {
    let mut g = Graph::new();
    let vcf = b"BEGIN:VCARD\nFN:Alice\nPHOTO;ENCODING=b;TYPE=JPEG:AAAA\n AAA=\nNOTE;CHARSET=ISO-8859-1:x\nEMAIL:alice@example.com\nEND:VCARD\n";
    ingest_vcf(&mut g, "photo.vcf", vcf).unwrap();
    assert_eq!(parties(&g), ["alice@example.com"]);
}

/// A quoted-printable soft line break continues the value on a line with
/// no leading space. That line must not become a fact of its own, however
/// the encoding is spelled.
#[test]
fn quoted_printable_soft_break_does_not_fabricate_a_property() {
    for encoding in
        ["QUOTED-PRINTABLE", "quoted-printable", "\"QUOTED-PRINTABLE\"", " QUOTED-PRINTABLE", "QUOTED-PRINTABLE ", "b,QUOTED-PRINTABLE", "Q"]
    {
        let mut g = Graph::new();
        let vcf = format!("BEGIN:VCARD\nFN:Alice\nNOTE;ENCODING={encoding}:see=\nEMAIL:hidden@example.com\nEND:VCARD\n");
        assert!(ingest_vcf(&mut g, "qp.vcf", vcf.as_bytes()).is_err(), "{encoding:?}");
        assert_eq!(g, Graph::new());
    }
}

#[test]
fn utf8_charset_and_quoted_altrep_on_read_text_are_accepted() {
    let mut g = Graph::new();
    let (_, cards) = ingest_vcf(&mut g, "cs.vcf", b"BEGIN:VCARD\nFN;LANGUAGE=en;CHARSET=UTF-8:Zo\xc3\xab\nEND:VCARD\n").unwrap();
    assert_eq!(cards[0].name, "Zo\u{eb}");
    for summary in ["SUMMARY;CHARSET=UTF-8:Review", "SUMMARY;ALTREP=\"cid:part1@example.com\":Review"] {
        let mut g = Graph::new();
        ingest_ics(&mut g, "s.ics", event_ics(summary).as_bytes()).unwrap();
        assert_eq!(g.events().values().next().unwrap().label, "Review", "{summary}");
    }
    // An unquoted URI would split the value at its own colon.
    let mut g = Graph::new();
    assert!(ingest_ics(&mut g, "s.ics", event_ics("SUMMARY;ALTREP=cid:part1:Review").as_bytes()).is_err());
}

#[test]
fn unsupported_calendar_address_is_held_and_the_file_is_kept() {
    for line in ["ORGANIZER:invalid:nomail", "ATTENDEE:urn:uuid:00000000-0000-0000-0000-000000000000", "ATTENDEE:mailto:pat.o'brien@example.com"] {
        let mut g = Graph::new();
        let input = event_ics(&format!("{line}\nATTENDEE:mailto:ok@example.com"));
        ingest_ics(&mut g, "a.ics", input.as_bytes()).unwrap();
        assert_eq!(parties(&g), ["ok@example.com"], "{line}");
        assert_eq!(g.events().len(), 1, "{line}");
        assert!(
            g.abstentions()
                .iter()
                .any(|a| a.reason == AbstentionReason::Unparseable && a.mentions.iter().any(|m| m.locator == Locator::Lines { start: 4, end: 4 })),
            "{line}"
        );
    }
}

#[test]
fn unsupported_contact_address_is_held_and_the_card_is_kept() {
    for line in ["EMAIL:", "EMAIL:pat.o'brien@example.com"] {
        let mut g = Graph::new();
        let vcf = format!("BEGIN:VCARD\nFN:Pat\n{line}\nEMAIL:ok@example.com\nEND:VCARD\n");
        let (_, cards) = ingest_vcf(&mut g, "e.vcf", vcf.as_bytes()).unwrap();
        assert_eq!(cards[0].addresses, ["ok@example.com"], "{line}");
        assert_eq!(parties(&g), ["ok@example.com"], "{line}");
        assert!(g.abstentions().iter().any(|a| a.reason == AbstentionReason::Unparseable), "{line}");
        // The held line survives a save and load.
        assert_eq!(Graph::from_json(&g.to_json().unwrap()).unwrap(), g);
    }
}

#[test]
fn card_with_only_an_unsupported_address_does_not_reject_the_other_cards() {
    for card in ["EMAIL:pat.o'brien@example.com", "EMAIL:", "FN:  \nEMAIL:"] {
        let mut g = Graph::new();
        let vcf = format!("BEGIN:VCARD\n{card}\nEND:VCARD\nBEGIN:VCARD\nEMAIL:ok@example.com\nEND:VCARD\n");
        let (_, cards) = ingest_vcf(&mut g, "two.vcf", vcf.as_bytes()).unwrap();
        assert_eq!(cards.len(), 1, "{card:?}");
        assert_eq!(parties(&g), ["ok@example.com"], "{card:?}");
        assert!(g.abstentions().iter().any(|a| a.reason == AbstentionReason::Unparseable), "{card:?}");
    }
}

#[test]
fn leading_byte_order_mark_is_ignored() {
    let mut g = Graph::new();
    ingest_vcf(&mut g, "bom.vcf", b"\xef\xbb\xbfBEGIN:VCARD\nEMAIL:a@example.com\nEND:VCARD\n").unwrap();
    ingest_ics(&mut g, "bom.ics", format!("\u{feff}{}", event_ics("SUMMARY:Bom")).as_bytes()).unwrap();
    assert_eq!(g.events().len(), 1);
}
