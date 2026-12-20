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
    g.entities.values().find(|e| e.name == name).expect(name)
}

#[test]
fn thread_gives_three_sent_events_and_one_root() {
    let (g, ids) = ingest_thread();
    assert_eq!(g.events.values().filter(|e| e.label == "Email sent").count(), 3);
    for id in &ids {
        assert_eq!(thread_of(&g, id), ids[0]);
    }
    // Sender / recipient relations.
    assert!(g.relations.values().any(|r| r.predicate == "sent" && r.object == ids[0] && r.subject == party_by_name(&g, "alice@example.com").id));
    assert!(g.relations.values().any(|r| r.predicate == "received" && r.object == ids[0] && r.subject == party_by_name(&g, "bob@example.org").id));
    assert!(g.relations.values().any(|r| r.predicate == "received" && r.object == ids[2] && r.subject == party_by_name(&g, "alice@example.com").id));
}

#[test]
fn same_address_merges_with_alias_and_many_mentions() {
    let (g, _) = ingest_thread();
    let alice = party_by_name(&g, "alice@example.com");
    assert!(alice.mentions.len() >= 2, "mentions: {}", alice.mentions.len());
    assert!(alice.aliases.contains(&"Alice Example".to_owned()), "aliases: {:?}", alice.aliases);
    assert_eq!(g.entities.values().filter(|e| e.type_name == "party").count(), 3);
}

#[test]
fn quoted_text_adds_no_events_and_is_absent_from_body() {
    let (g, _) = ingest_thread();
    let before = g.events.len();
    let body = body_text(&fixture("2-reply.eml")).unwrap();
    assert!(body.contains("prepare the papers"));
    assert!(!body.contains("signing date is confirmed"));
    assert!(!body.contains('>'));
    assert_eq!(g.events.len(), before);
}

#[test]
fn missing_date_is_abstention_not_event() {
    let mut g = Graph::new();
    ingest_eml(&mut g, "thread/no-date.eml", &fixture("no-date.eml")).unwrap();
    assert!(g.events.is_empty());
    assert!(g.abstentions.iter().any(|a| a.reason == AbstentionReason::NotFound && a.what == "Email sent"));
}

#[test]
fn attachments_return_name_and_bytes() {
    let found = attachments(&fixture("with-attachment.eml"));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].0, "notes.txt");
    assert_eq!(found[0].1, b"hello attachment\n");
}
