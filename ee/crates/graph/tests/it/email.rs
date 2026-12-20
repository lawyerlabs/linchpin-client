//! Step 2 acceptance: `.eml` adapter, threading, quotes, abstentions.
//! All fixtures are synthetic.

use linchpin_graph::email::{attachments, body_text, ingest_eml, thread_of};
use linchpin_graph::{AbstentionReason, Graph, Id};

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/it/fixtures/thread/{name}", env!("CARGO_MANIFEST_DIR"))).expect(name)
}

fn ingest_thread() -> (Graph, Vec<Id>) {
    let mut g = Graph::new();
    let ids: Vec<Id> = ["1-root.eml", "2-reply.eml", "3-reply-to-reply.eml"]
        .iter()
        .map(|name| ingest_eml(&mut g, &format!("thread/{name}"), &fixture(name)).unwrap())
        .collect();
    (g, ids)
}

fn party_by_name<'g>(g: &'g Graph, name: &str) -> &'g linchpin_graph::Entity {
    g.entities().values().find(|e| e.name == name).expect(name)
}

#[test]
fn thread_gives_three_sent_events_and_one_root() {
    let (g, ids) = ingest_thread();
    assert_eq!(g.events().values().filter(|e| e.label == "Email sent").count(), 3);
    for id in &ids {
        assert_eq!(thread_of(&g, id), ids[0]);
    }
    // Sender / recipient relations.
    assert!(g.relations().values().any(|r| r.predicate == "sent" && r.object == ids[0] && r.subject == party_by_name(&g, "alice@example.com").id));
    assert!(g.relations().values().any(|r| r.predicate == "received" && r.object == ids[0] && r.subject == party_by_name(&g, "bob@example.org").id));
    assert!(
        g.relations().values().any(|r| r.predicate == "received" && r.object == ids[2] && r.subject == party_by_name(&g, "alice@example.com").id)
    );
}

#[test]
fn same_address_merges_with_alias_and_many_mentions() {
    let (g, _) = ingest_thread();
    let alice = party_by_name(&g, "alice@example.com");
    assert!(alice.mentions.len() >= 2, "mentions: {}", alice.mentions.len());
    assert!(alice.aliases.contains(&"Alice Example".to_owned()), "aliases: {:?}", alice.aliases);
    assert_eq!(g.entities().values().filter(|e| e.type_name == "party").count(), 3);
}

#[test]
fn quoted_text_adds_no_events_and_is_absent_from_body() {
    let (g, _) = ingest_thread();
    let before = g.events().len();
    let body = body_text(&fixture("2-reply.eml")).unwrap();
    assert!(body.contains("prepare the papers"));
    assert!(!body.contains("signing date is confirmed"));
    assert!(!body.contains('>'));
    assert_eq!(g.events().len(), before);
}

#[test]
fn missing_date_is_abstention_not_event() {
    let mut g = Graph::new();
    ingest_eml(&mut g, "thread/no-date.eml", &fixture("no-date.eml")).unwrap();
    assert!(g.events().is_empty());
    assert!(g.abstentions().iter().any(|a| a.reason == AbstentionReason::NotFound && a.what == "Email sent"));
}

#[test]
fn attachments_return_name_bytes_and_stable_part_position() {
    let found = attachments(&fixture("with-attachment.eml"));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name.as_deref(), Some("notes.txt"));
    assert_eq!(found[0].bytes, b"hello attachment\n");
    assert_eq!(found[0].part, vec![1], "second child of the root multipart");
}

#[test]
fn nested_attachments_keep_positions_and_content_type_name_fallback() {
    let found = attachments(&fixture("nested-attachments.eml"));
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].name.as_deref(), Some("notes.txt"), "Content-Type name= fallback when no disposition filename");
    assert_eq!(found[0].bytes, b"first\n");
    assert_eq!(found[0].part, vec![0, 1]);
    assert_eq!(found[1].name.as_deref(), Some("notes.txt"));
    assert_eq!(found[1].bytes, b"second\n");
    assert_eq!(found[1].part, vec![0, 2]);
    assert_ne!(found[0].part, found[1].part, "same-name occurrences stay distinct by position");
}

#[test]
fn same_second_messages_from_same_sender_stay_distinct() {
    let mut g = Graph::new();
    let a = ingest_eml(&mut g, "thread/same-second-a.eml", &fixture("same-second-a.eml")).unwrap();
    let b = ingest_eml(&mut g, "thread/same-second-b.eml", &fixture("same-second-b.eml")).unwrap();
    assert_ne!(a, b);
    assert_eq!(g.events().values().filter(|e| e.label == "Email sent").count(), 2);
}

fn eml_with_date(date: &str) -> Vec<u8> {
    format!("From: a@example.com\nTo: b@example.com\nDate: {date}\nMessage-ID: <m1@example.com>\nSubject: x\n\nbody\n").into_bytes()
}

#[test]
fn malformed_zones_are_unparseable_not_exact() {
    for date in ["Mon, 3 Mar 2025 09:15:00 +2561", "Mon, 3 Mar 2025 09:15:00 XYZ", "Mon, 3 Mar 2025 09:15:00 "] {
        let mut g = Graph::new();
        ingest_eml(&mut g, "bad-date.eml", &eml_with_date(date)).unwrap();
        assert!(g.events().is_empty(), "date {date:?} must not become an exact fact");
        assert!(g.abstentions().iter().any(|a| a.reason == AbstentionReason::Unparseable), "{date:?}");
    }
}

#[test]
fn cyclic_thread_references_resolve_to_one_canonical_root() {
    let mk = |id: &str, parent: &str| {
        format!("From: a@example.com\nDate: Mon, 3 Mar 2025 09:00:00 +0000\nMessage-ID: <{id}@example.com>\nIn-Reply-To: <{parent}@example.com>\nSubject: x\n\nb\n").into_bytes()
    };
    let mut g = Graph::new();
    let a = ingest_eml(&mut g, "a.eml", &mk("a", "b")).unwrap();
    let b = ingest_eml(&mut g, "b.eml", &mk("b", "a")).unwrap();
    let c = ingest_eml(&mut g, "c.eml", &mk("c", "a")).unwrap();
    assert_eq!(thread_of(&g, &a), thread_of(&g, &b));
    assert_eq!(thread_of(&g, &c), thread_of(&g, &a));
}

#[test]
fn non_utf8_base64_attachment_keeps_original_octets() {
    let bytes = b"From: a@example.com\nDate: Mon, 3 Mar 2025 09:00:00 +0000\nMessage-ID: <att@example.com>\nContent-Type: multipart/mixed; boundary=\"b\"\n\n--b\nContent-Type: text/plain; charset=iso-8859-1; name=\"caf.txt\"\nContent-Disposition: attachment; filename=\"caf.txt\"\nContent-Transfer-Encoding: base64\n\nY2Fm6Q==\n--b--\n";
    let found = attachments(bytes);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].bytes, b"caf\xe9", "transfer-decoded original octets, not charset-reencoded UTF-8");
}

fn attachment_eml(encoding: &str, payload: &str) -> Vec<u8> {
    format!(
        "From: a@example.com\nDate: Mon, 3 Mar 2025 09:00:00 +0000\nMessage-ID: <att@example.com>\nContent-Type: multipart/mixed; boundary=\"b\"\n\n--b\nContent-Type: text/plain; name=\"x.txt\"\nContent-Disposition: attachment; filename=\"x.txt\"\nContent-Transfer-Encoding: {encoding}\n\n{payload}\n--b--\n"
    )
    .into_bytes()
}

#[test]
fn malformed_base64_attachments_are_omitted_not_hashed_as_empty() {
    // Malformed padding, truncated input, data after padding, invalid char.
    for payload in ["Y2Fm6Q=", "Y2Fm6", "Y2Fm6Q==Y2Fm", "Y2Fm6Q==!", "Y2Fm6Q==YQ=="] {
        assert!(attachments(&attachment_eml("base64", payload)).is_empty(), "payload {payload:?} must be omitted");
    }
    // Well-formed still decodes.
    let found = attachments(&attachment_eml("base64", "Y2Fm6Q=="));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].bytes, b"caf\xe9");
}

#[test]
fn quoted_printable_trailing_equals_does_not_panic() {
    let found = attachments(&attachment_eml("quoted-printable", "hello="));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].bytes, b"hello=");
}
