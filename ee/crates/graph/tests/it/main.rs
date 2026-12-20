//! Step 1 acceptance: data model rules and graph.json round trip.
//! All data is synthetic.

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
    assert_eq!(g.entities()[&a].mentions.len(), 2);
}

#[test]
fn proposed_type_is_held_until_approved() {
    let (mut g, src) = graph_with_source();
    g.set_type("court", TypeStatus::Proposed);
    let held = g.add_entity("court", "High Court", mention(&src, "High Court")).unwrap();
    assert_eq!(held, Added::Held(AbstentionReason::UnknownType));
    assert!(g.entities().is_empty());
    assert_eq!(g.abstentions().len(), 1);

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
    assert_eq!(g.resolve(&g.events()[&due].when), Some(day(2025, 3, 31)));
}

#[test]
fn missing_anchor_is_held_not_guessed() {
    let (mut g, src) = graph_with_source();
    let missing = Id("evt_missing".to_owned());
    assert_eq!(
        g.add_event("Payment due", When::Relative { days: 30, anchor: missing }, vec![], mention(&src, "30 days after signing")),
        Ok(Added::Held(AbstentionReason::NoAnchor))
    );
    assert!(g.events().is_empty());
    assert_eq!(g.abstentions()[0].reason, AbstentionReason::NoAnchor);
}

#[test]
fn same_event_from_two_mentions_merges() {
    let (mut g, src) = graph_with_source();
    let when = When::Day { date: day(2025, 3, 31) };
    let a = recorded(g.add_event("Payment due", when.clone(), vec![], mention(&src, "due 31 March")).unwrap());
    let b = recorded(g.add_event("Payment due", when, vec![], mention(&src, "deadline 31/03/2025")).unwrap());
    assert_eq!(a, b);
    assert_eq!(g.events().len(), 1);
    assert_eq!(g.events()[&a].mentions.len(), 2);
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
    let json = g.to_json().unwrap();
    assert!(json.contains("\"version\": 1"));
    assert_eq!(Graph::from_json(&json).unwrap(), g);
}

fn minimal_json() -> (String, Id) {
    let (_g, src) = graph_with_source();
    let json = format!(
        r#"{{"version":1,"types":[{{"name":"party","status":"core"}}],"sources":{{"{s}":{{"id":"{s}","kind":"email","path":"thread/1.eml","content_hash":"hash-1"}}}},"entities":{{"ent_1":{{"id":"ent_1","type":"party","name":"Alice","mentions":[{{"source":"{s}","locator":{{"at":"header","name":"From"}},"text":"Alice","provenance":"header"}}]}}}},"relations":{{}},"events":{{}},"abstentions":[]}}"#,
        s = src.0
    );
    (json, src)
}
fn event_json(id: &str, anchor: &str, src: &Id) -> String {
    format!(
        r#"{{"id":"{id}","label":"{id}","when":{{"kind":"relative","days":1,"anchor":"{anchor}"}},"mentions":[{{"source":"{s}","locator":{{"at":"header","name":"From"}},"text":"x","provenance":"header"}}]}}"#,
        s = src.0
    )
}
#[test]
fn from_json_self_anchored_relative_is_err() {
    let (mut json, src) = minimal_json();
    json = json.replacen(r#""events":{}"#, &format!(r#""events":{{"evt_self":{}}}"#, event_json("evt_self", "evt_self", &src)), 1);
    assert!(matches!(Graph::from_json(&json), Err(GraphError::CyclicAnchor(_))));
}
#[test]
fn from_json_anchor_cycle_length_two_is_err() {
    let (mut json, src) = minimal_json();
    let evs = format!(r#""events":{{"evt_a":{},"evt_b":{}}}"#, event_json("evt_a", "evt_b", &src), event_json("evt_b", "evt_a", &src));
    json = json.replacen(r#""events":{}"#, &evs, 1);
    assert!(matches!(Graph::from_json(&json), Err(GraphError::CyclicAnchor(_))));
}
#[test]
fn from_json_empty_mentions_rejected() {
    let (mut json, _) = minimal_json();
    // drop the sole mention array content by replacing mentions array
    json = json.replacen(r#""mentions":[{"source""#, r#""mentions":[] /*,{"source"#, 1);
    // Simpler: rebuild with empty mentions via string surgery on the mention object is fragile; use direct check below
    let _ = json;
    let (json, _) = minimal_json();
    let start = json.find(r#""mentions":["#).unwrap();
    let end = json[start..].find("]}").unwrap() + start;
    let trimmed = format!("{}{}{}", &json[..start], r#""mentions":[]"#, &json[end + 1..]);
    assert!(matches!(Graph::from_json(&trimmed), Err(GraphError::NoMention)));
}
#[test]
fn from_json_unknown_source_rejected() {
    let (json, src) = minimal_json();
    let bad = json.replacen(&format!(r#""mentions":[{{"source":"{}""#, src.0), r#""mentions":[{"source":"src_missing""#, 1);
    assert!(matches!(Graph::from_json(&bad), Err(GraphError::UnknownSource(_))));
}
#[test]
fn from_json_proposed_type_rejected() {
    let (json, _) = minimal_json();
    let bad = json.replacen(r#"{"name":"party","status":"core"}"#, r#"{"name":"party","status":"proposed"}"#, 1);
    assert!(matches!(Graph::from_json(&bad), Err(GraphError::UnusableType(_))));
}
#[test]
fn from_json_wrong_version_rejected() {
    let (json, _) = minimal_json();
    let bad = json.replacen(r#""version":1"#, r#""version":99"#, 1);
    assert!(matches!(Graph::from_json(&bad), Err(GraphError::UnsupportedVersion(_))));
}
#[test]
fn from_json_nan_confidence_rejected() {
    let (mut g, src) = graph_with_source();
    let mut m = mention(&src, "Alice");
    m[0].confidence = Some(f32::NAN);
    assert!(matches!(g.add_entity("party", "Alice", m), Err(GraphError::NonFiniteConfidence)));
}
#[test]
fn from_json_confidence_above_one_rejected() {
    let (mut g, src) = graph_with_source();
    let mut m = mention(&src, "Alice");
    m[0].confidence = Some(1.5);
    assert!(matches!(g.add_entity("party", "Alice", m), Err(GraphError::NonFiniteConfidence)));
}
