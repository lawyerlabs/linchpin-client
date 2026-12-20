//! Step 1 acceptance: data model rules and graph.json round trip.
//! All data is synthetic.

mod attachment;
mod email;

use chrono::NaiveDate;
use linchpin_graph::{AbstentionReason, Added, Graph, GraphError, Id, Locator, Mention, Provenance, Source, SourceKind, TypeStatus, When};

fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

fn graph_with_source() -> (Graph, Id) {
    let mut g = Graph::new();
    let id = g.add_source(Source::new(SourceKind::Email, "thread/1.eml", "hash-1")).unwrap();
    (g, id)
}

fn mention(source: &Id, text: &str) -> Vec<Mention> {
    vec![Mention {
        source: source.clone(),
        locator: Locator::Header { name: "From".to_owned() },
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
fn fact_without_mention_is_rejected() {
    let (mut g, _) = graph_with_source();
    assert_eq!(g.add_entity("party", "Alice", vec![]), Err(GraphError::NoMention));
}

#[test]
fn mention_of_unknown_source_is_rejected() {
    let (mut g, _) = graph_with_source();
    let bad = Id("src_missing".to_owned());
    assert_eq!(g.add_entity("party", "Alice", mention(&bad, "Alice")), Err(GraphError::UnknownSource(bad)));
}

#[test]
fn same_entity_merges_mentions() {
    let (mut g, src) = graph_with_source();
    let a = recorded(g.add_entity("party", "Alice", mention(&src, "Alice")).unwrap());
    let b = recorded(g.add_entity("party", "Alice", mention(&src, "alice@firm.example")).unwrap());
    assert_eq!(a, b);
    assert_eq!(g.entities[&a].mentions.len(), 2);
}

#[test]
fn proposed_type_is_held_until_approved() {
    let (mut g, src) = graph_with_source();
    g.set_type("court", TypeStatus::Proposed);
    let held = g.add_entity("court", "High Court", mention(&src, "High Court")).unwrap();
    assert_eq!(held, Added::Held(AbstentionReason::UnknownType));
    assert!(g.entities.is_empty());
    assert_eq!(g.abstentions.len(), 1);

    g.set_type("court", TypeStatus::Approved);
    recorded(g.add_entity("court", "High Court", mention(&src, "High Court")).unwrap());
}

#[test]
fn core_type_cannot_be_demoted() {
    let (mut g, src) = graph_with_source();
    g.set_type("party", TypeStatus::Rejected);
    recorded(g.add_entity("party", "Alice", mention(&src, "Alice")).unwrap());
}

#[test]
fn relation_needs_known_ends() {
    let (mut g, src) = graph_with_source();
    let alice = recorded(g.add_entity("party", "Alice", mention(&src, "Alice")).unwrap());
    let ghost = Id("ent_ghost".to_owned());
    assert_eq!(g.add_relation(&alice, "sent", &ghost, mention(&src, "x")), Err(GraphError::UnknownEntity(ghost)));
    recorded(g.add_relation(&alice, "sent", &src, mention(&src, "From: Alice")).unwrap());
}

#[test]
fn relative_date_resolves_from_anchor() {
    let (mut g, src) = graph_with_source();
    let signed = recorded(g.add_event("SPA signed", When::Day { date: day(2025, 3, 1) }, vec![], mention(&src, "signed 1 March 2025")).unwrap());
    let due = recorded(
        g.add_event("Completion payment due", When::Relative { days: 30, anchor: signed }, vec![], mention(&src, "30 days after signing")).unwrap(),
    );
    assert_eq!(g.resolve(&g.events[&due].when), Some(day(2025, 3, 31)));
}

#[test]
fn missing_anchor_is_held_not_guessed() {
    let (mut g, src) = graph_with_source();
    let missing = Id("evt_missing".to_owned());
    assert_eq!(
        g.add_event("Payment due", When::Relative { days: 30, anchor: missing }, vec![], mention(&src, "30 days after signing")),
        Ok(Added::Held(AbstentionReason::NoAnchor))
    );
    assert!(g.events.is_empty());
    assert_eq!(g.abstentions[0].reason, AbstentionReason::NoAnchor);
}

#[test]
fn same_event_from_two_mentions_merges() {
    let (mut g, src) = graph_with_source();
    let when = When::Day { date: day(2025, 3, 31) };
    let a = recorded(g.add_event("Payment due", when.clone(), vec![], mention(&src, "due 31 March")).unwrap());
    let b = recorded(g.add_event("Payment due", when, vec![], mention(&src, "deadline 31/03/2025")).unwrap());
    assert_eq!(a, b);
    assert_eq!(g.events.len(), 1);
    assert_eq!(g.events[&a].mentions.len(), 2);
}

#[test]
fn same_day_events_with_different_times_stay_apart() {
    let (mut g, src) = graph_with_source();
    let at = |t: &str| When::Exact { at: t.parse().unwrap() };
    g.add_event("Email sent", at("2025-03-03T09:00:00+00:00"), vec![], mention(&src, "a")).unwrap();
    g.add_event("Email sent", at("2025-03-03T15:00:00+00:00"), vec![], mention(&src, "b")).unwrap();
    assert_eq!(g.events.len(), 2);
}

#[test]
fn ids_are_stable_across_rebuilds() {
    let build = || {
        let (mut g, src) = graph_with_source();
        recorded(g.add_entity("party", "Alice", mention(&src, "Alice")).unwrap())
    };
    assert_eq!(build(), build());
}

#[test]
fn graph_json_round_trips() {
    let (mut g, src) = graph_with_source();
    let alice = recorded(g.add_entity("party", "Alice", mention(&src, "Alice")).unwrap());
    recorded(g.add_relation(&alice, "sent", &src, mention(&src, "From: Alice")).unwrap());
    g.add_event(
        "Email sent",
        When::Exact { at: "2025-03-03T09:15:00+00:00".parse().unwrap() },
        vec![alice],
        mention(&src, "Date: Mon, 3 Mar 2025 09:15:00 +0000"),
    )
    .unwrap();
    let json = g.to_json();
    assert!(json.contains("\"version\": 1"));
    assert_eq!(Graph::from_json(&json).unwrap(), g);
}
