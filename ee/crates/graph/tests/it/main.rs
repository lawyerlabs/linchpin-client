//! Step 1 acceptance: data model rules and graph.json round trip.
//! All data is synthetic.

mod attachment;
mod build;
mod email;
mod resolve;
mod structured;
mod timeline;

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
fn same_day_events_with_different_times_stay_apart() {
    let (mut g, src) = graph_with_source();
    let at = |t: &str| When::Exact { at: t.parse().unwrap() };
    g.add_event("Email sent", at("2025-03-03T09:00:00+00:00"), vec![], mention(&src, "a")).unwrap();
    g.add_event("Email sent", at("2025-03-03T15:00:00+00:00"), vec![], mention(&src, "b")).unwrap();
    assert_eq!(g.events().len(), 2);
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
    assert!(json.contains("\"version\": 2"));
    assert_eq!(Graph::from_json(&json).unwrap(), g);
}

#[test]
fn mime_text_span_round_trips_and_invalid_spans_are_rejected() {
    let (mut graph, source) = graph_with_source();
    let cite = |start, end| {
        vec![Mention {
            source: source.clone(),
            locator: Locator::MimeText { path: vec![1], start, end },
            text: "Review by Friday".to_owned(),
            provenance: Provenance::Model,
            confidence: None,
        }]
    };
    assert_eq!(graph.add_entity("party", "Bob", cite(7, 7)), Err(GraphError::InvalidLocator));
    assert_eq!(graph.add_entity("party", "Bob", cite(9, 7)), Err(GraphError::InvalidLocator));
    assert_eq!(graph.add_entity("party", "Bob", cite(7, 8)), Err(GraphError::InvalidLocator));
    recorded(graph.add_entity("party", "Bob", cite(7, 23)).unwrap());
    let serialized = graph.to_json().unwrap();
    assert_eq!(Graph::from_json(&serialized).unwrap(), graph);
    let mut malformed: serde_json::Value = serde_json::from_str(&serialized).unwrap();
    let entity = malformed["entities"].as_object_mut().unwrap().values_mut().next().unwrap();
    entity["mentions"][0]["locator"]["end"] = serde_json::json!(7);
    assert_eq!(Graph::from_json(&malformed.to_string()), Err(GraphError::InvalidLocator));
}

#[test]
fn version_one_graphs_upgrade_but_cannot_claim_new_locators() {
    let (mut graph, source) = graph_with_source();
    recorded(graph.add_entity("party", "Alice", mention(&source, "Alice")).unwrap());
    let mut json: serde_json::Value = serde_json::from_str(&graph.to_json().unwrap()).unwrap();
    json["version"] = serde_json::json!(1);
    let upgraded = Graph::from_json(&json.to_string()).unwrap();
    assert_eq!(upgraded, graph);
    assert_eq!(upgraded.version(), 2);
    assert!(upgraded.to_json().unwrap().contains("\"version\": 2"));

    let entity = json["entities"].as_object_mut().unwrap().values_mut().next().unwrap();
    entity["mentions"][0]["locator"] = serde_json::json!({"at":"mime_text", "path":[], "start":0, "end":5});
    assert_eq!(Graph::from_json(&json.to_string()), Err(GraphError::InvalidLocator));
}

#[test]
fn mime_text_span_requires_email_source() {
    let mut graph = Graph::new();
    let source = graph.add_source(Source::new(SourceKind::Sheet, "sheet.xlsx", "hash")).unwrap();
    let mention = Mention {
        source,
        locator: Locator::MimeText { path: vec![], start: 0, end: 1 },
        text: "x".into(),
        provenance: Provenance::NativeText,
        confidence: None,
    };
    assert_eq!(graph.add_entity("party", "x", vec![mention]), Err(GraphError::InvalidLocator));
}

#[test]
fn cyclic_relative_dates_are_rejected_on_json_load() {
    let (mut g, src) = graph_with_source();
    recorded(g.add_event("A", When::Day { date: day(2025, 3, 1) }, vec![], mention(&src, "a")).unwrap());
    let mut g = Graph::from_json(&g.to_json().unwrap()).unwrap();
    // Inject a cycle A -> B -> A by rewriting B's anchor through JSON text
    // is not possible via add_event, so build the JSON by hand from the
    // serialised graph and point two relative events at each other.
    let mut json: serde_json::Value = serde_json::from_str(&g.to_json().unwrap()).unwrap();
    let mut events = serde_json::Map::new();
    for (label, anchor) in [("A", "evt_b"), ("B", "evt_a")] {
        events.insert(
            format!("evt_{}", label.to_lowercase()),
            serde_json::json!({
                "id": format!("evt_{}", label.to_lowercase()),
                "label": label,
                "when": { "kind": "relative", "days": 1, "anchor": anchor },
                "mentions": [{ "source": src.0, "locator": { "at": "header", "name": "From" }, "text": label, "provenance": "header" }]
            }),
        );
    }
    json["events"] = serde_json::Value::Object(events);
    let text = serde_json::to_string(&json).unwrap();
    assert!(Graph::from_json(&text).is_err(), "cyclic relative dates must not load");
    let _ = &mut g;
}

#[test]
fn self_anchored_relative_date_is_rejected_on_json_load() {
    let (mut g, src) = graph_with_source();
    recorded(g.add_event("A", When::Day { date: day(2025, 3, 1) }, vec![], mention(&src, "a")).unwrap());
    let mut json: serde_json::Value = serde_json::from_str(&g.to_json().unwrap()).unwrap();
    json["events"] = serde_json::json!({
        "evt_self": {
            "id": "evt_self", "label": "Self",
            "when": { "kind": "relative", "days": 1, "anchor": "evt_self" },
            "mentions": [{ "source": src.0, "locator": { "at": "header", "name": "From" }, "text": "self", "provenance": "header" }]
        }
    });
    assert!(Graph::from_json(&serde_json::to_string(&json).unwrap()).is_err());
}

fn json_of(g: &Graph) -> serde_json::Value {
    serde_json::from_str(&g.to_json().unwrap()).unwrap()
}

fn relative_event_json(id: &str, anchor: &str, src: &Id) -> serde_json::Value {
    serde_json::json!({
        "id": id, "label": id,
        "when": { "kind": "relative", "days": 1, "anchor": anchor },
        "mentions": [{ "source": src.0, "locator": { "at": "header", "name": "From" }, "text": "x", "provenance": "header" }]
    })
}

#[test]
fn from_json_self_anchored_relative_is_cyclic_anchor() {
    let (g, src) = graph_with_source();
    let mut json = json_of(&g);
    json["events"] = serde_json::json!({ "evt_self": relative_event_json("evt_self", "evt_self", &src) });
    assert!(matches!(Graph::from_json(&serde_json::to_string(&json).unwrap()), Err(GraphError::CyclicAnchor(_))));
}

#[test]
fn from_json_anchor_cycle_length_two_is_cyclic_anchor() {
    let (g, src) = graph_with_source();
    let mut json = json_of(&g);
    json["events"] = serde_json::json!({
        "evt_a": relative_event_json("evt_a", "evt_b", &src),
        "evt_b": relative_event_json("evt_b", "evt_a", &src),
    });
    assert!(matches!(Graph::from_json(&serde_json::to_string(&json).unwrap()), Err(GraphError::CyclicAnchor(_))));
}

#[test]
fn from_json_dangling_anchor_is_rejected() {
    let (g, src) = graph_with_source();
    let mut json = json_of(&g);
    json["events"] = serde_json::json!({ "evt_a": relative_event_json("evt_a", "evt_missing", &src) });
    assert!(Graph::from_json(&serde_json::to_string(&json).unwrap()).is_err());
}

#[test]
fn rejects_invalid_intermediate_date_even_when_final_offset_cancels_it() {
    let (mut g, src) = graph_with_source();
    let base = recorded(g.add_event("base", When::Day { date: NaiveDate::MAX }, vec![], mention(&src, "base")).unwrap());
    let mut json = json_of(&g);
    json["events"]["overflow"] = relative_event_json("overflow", &base.0, &src);
    json["events"]["cancel"] = relative_event_json("cancel", "overflow", &src);
    json["events"]["cancel"]["when"]["days"] = serde_json::json!(-1);
    assert!(Graph::from_json(&json.to_string()).is_err());
}

#[test]
fn load_rejects_undeclared_types_and_dangling_relation_ends() {
    let (mut g, src) = graph_with_source();
    let party = recorded(g.add_entity("party", "Alice", mention(&src, "Alice")).unwrap());
    let relation = recorded(g.add_relation(&party, "sent", &src, mention(&src, "sent")).unwrap());
    let mut json = json_of(&g);
    json["entities"][&party.0]["type"] = serde_json::json!("missing");
    assert_eq!(Graph::from_json(&json.to_string()), Err(GraphError::UnusableType("missing".to_owned())));
    let mut json = json_of(&g);
    json["relations"][&relation.0]["object"] = serde_json::json!("missing");
    assert_eq!(Graph::from_json(&json.to_string()), Err(GraphError::UnknownEntity(Id("missing".to_owned()))));
}

#[test]
fn proposed_predicate_cannot_become_core_or_be_demoted_in_use() {
    let (mut g, src) = graph_with_source();
    let party = recorded(g.add_entity("party", "Alice", mention(&src, "Alice")).unwrap());
    g.set_type("custom", TypeStatus::Proposed);
    g.set_type("custom", TypeStatus::Core);
    assert_eq!(g.add_relation(&party, "custom", &src, mention(&src, "custom")).unwrap(), Added::Held(AbstentionReason::UnknownType));
    g.set_type("custom", TypeStatus::Approved);
    recorded(g.add_relation(&party, "custom", &src, mention(&src, "custom")).unwrap());
    g.set_type("custom", TypeStatus::Rejected);
    assert!(Graph::from_json(&g.to_json().unwrap()).is_ok());
}

#[test]
fn from_json_empty_mentions_rejected() {
    let (mut g, src) = graph_with_source();
    recorded(g.add_entity("party", "Alice", mention(&src, "Alice")).unwrap());
    let mut json = json_of(&g);
    let first = json["entities"].as_object_mut().unwrap().values_mut().next().unwrap();
    first["mentions"] = serde_json::json!([]);
    assert!(matches!(Graph::from_json(&serde_json::to_string(&json).unwrap()), Err(GraphError::NoMention)));
}

#[test]
fn from_json_unknown_source_rejected() {
    let (mut g, src) = graph_with_source();
    recorded(g.add_entity("party", "Alice", mention(&src, "Alice")).unwrap());
    let mut json = json_of(&g);
    let first = json["entities"].as_object_mut().unwrap().values_mut().next().unwrap();
    first["mentions"][0]["source"] = serde_json::json!("src_missing");
    assert!(matches!(Graph::from_json(&serde_json::to_string(&json).unwrap()), Err(GraphError::UnknownSource(_))));
}

fn source_json(id: &str, parent: Option<&str>) -> serde_json::Value {
    let mut v = serde_json::json!({ "id": id, "kind": "email", "path": format!("{id}.eml"), "content_hash": id });
    if let Some(p) = parent {
        v["parent"] = serde_json::json!(p);
    }
    v
}

#[test]
fn from_json_self_parent_source_is_rejected() {
    let (g, _) = graph_with_source();
    let mut json = json_of(&g);
    json["sources"] = serde_json::json!({ "src_self": source_json("src_self", Some("src_self")) });
    assert!(Graph::from_json(&serde_json::to_string(&json).unwrap()).is_err(), "self-parent source must not load");
}

#[test]
fn from_json_multi_source_parent_cycle_is_rejected() {
    let (g, _) = graph_with_source();
    let mut json = json_of(&g);
    json["sources"] = serde_json::json!({
        "src_a": source_json("src_a", Some("src_b")),
        "src_b": source_json("src_b", Some("src_a")),
    });
    assert!(Graph::from_json(&serde_json::to_string(&json).unwrap()).is_err(), "cyclic source parents must not load");
}

#[test]
fn from_json_missing_indirect_source_parent_is_rejected() {
    let (g, _) = graph_with_source();
    let mut json = json_of(&g);
    json["sources"] = serde_json::json!({
        "src_a": source_json("src_a", Some("src_b")),
        "src_b": source_json("src_b", Some("src_missing")),
    });
    assert!(Graph::from_json(&serde_json::to_string(&json).unwrap()).is_err());
}

#[test]
fn from_json_valid_source_chain_loads() {
    let (g, _) = graph_with_source();
    let mut json = json_of(&g);
    json["sources"] = serde_json::json!({
        "src_root": source_json("src_root", None),
        "src_child": source_json("src_child", Some("src_root")),
    });
    assert!(Graph::from_json(&serde_json::to_string(&json).unwrap()).is_ok());
}

#[test]
fn from_json_proposed_type_rejected() {
    let (mut g, src) = graph_with_source();
    recorded(g.add_entity("party", "Alice", mention(&src, "Alice")).unwrap());
    let mut json = json_of(&g);
    for t in json["types"].as_array_mut().unwrap() {
        if t["name"] == "party" {
            t["status"] = serde_json::json!("proposed");
        }
    }
    assert!(matches!(Graph::from_json(&serde_json::to_string(&json).unwrap()), Err(GraphError::UnusableType(_))));
}

#[test]
fn from_json_wrong_version_rejected() {
    let (g, _) = graph_with_source();
    let mut json = json_of(&g);
    json["version"] = serde_json::json!(99);
    assert!(matches!(Graph::from_json(&serde_json::to_string(&json).unwrap()), Err(GraphError::UnsupportedVersion(99))));
}

#[test]
fn from_json_malformed_is_invalid_json() {
    assert!(matches!(Graph::from_json("{not json"), Err(GraphError::InvalidJson(_))));
}

#[test]
fn from_json_confidence_above_one_rejected() {
    let (mut g, src) = graph_with_source();
    recorded(g.add_entity("party", "Alice", mention(&src, "Alice")).unwrap());
    let mut json = json_of(&g);
    let first = json["entities"].as_object_mut().unwrap().values_mut().next().unwrap();
    first["mentions"][0]["confidence"] = serde_json::json!(1.5);
    assert!(matches!(Graph::from_json(&serde_json::to_string(&json).unwrap()), Err(GraphError::NonFiniteConfidence)));
}

#[test]
fn add_entity_rejects_non_finite_or_out_of_range_confidence() {
    for confidence in [f32::NAN, f32::INFINITY, -0.1, 1.5] {
        let (mut g, src) = graph_with_source();
        let mut m = mention(&src, "Alice");
        m[0].confidence = Some(confidence);
        assert!(matches!(g.add_entity("party", "Alice", m), Err(GraphError::NonFiniteConfidence)), "confidence {confidence}");
    }
}

#[test]
fn add_entity_rejects_non_finite_bbox() {
    let (mut g, src) = graph_with_source();
    let mut m = mention(&src, "Alice");
    m[0].locator = Locator::Page { page: 1, bbox: Some(linchpin_graph::Bbox { x: f32::NAN, y: 0.0, width: 1.0, height: 1.0 }) };
    assert!(matches!(g.add_entity("party", "Alice", m), Err(GraphError::InvalidBbox)));
}

#[test]
fn abstention_reasons_have_one_canonical_label() {
    use std::collections::BTreeSet;
    let labels: BTreeSet<&str> = [
        AbstentionReason::NotFound,
        AbstentionReason::Unparseable,
        AbstentionReason::Conflict,
        AbstentionReason::NoAnchor,
        AbstentionReason::UnknownType,
        AbstentionReason::BelowConfidence,
    ]
    .iter()
    .map(|r| r.label())
    .collect();
    assert_eq!(labels.len(), 6);
    assert_eq!(AbstentionReason::NoAnchor.label(), "no_anchor");
    assert!(AbstentionReason::NotFound.label().contains('_') || AbstentionReason::NotFound.label() == "not_found");
}

#[test]
fn rejected_type_cannot_be_revived() {
    let (mut g, src) = graph_with_source();
    g.set_type("court", TypeStatus::Proposed);
    g.set_type("court", TypeStatus::Rejected);
    g.set_type("court", TypeStatus::Approved);
    assert_eq!(g.types().iter().find(|t| t.name == "court").unwrap().status, TypeStatus::Rejected);
    assert_eq!(g.add_entity("court", "High Court", mention(&src, "High Court")).unwrap(), Added::Held(AbstentionReason::UnknownType));
    assert!(g.entities().is_empty());
}

#[test]
fn new_type_cannot_be_created_directly_approved() {
    let (mut g, src) = graph_with_source();
    g.set_type("court", TypeStatus::Approved);
    assert_eq!(g.types().iter().find(|t| t.name == "court").unwrap().status, TypeStatus::Proposed);
    assert_eq!(g.add_entity("court", "High Court", mention(&src, "High Court")).unwrap(), Added::Held(AbstentionReason::UnknownType));
}

#[test]
fn usable_type_with_recorded_facts_cannot_be_demoted() {
    let (mut g, src) = graph_with_source();
    g.set_type("court", TypeStatus::Proposed);
    g.set_type("court", TypeStatus::Approved);
    recorded(g.add_entity("court", "High Court", mention(&src, "High Court")).unwrap());
    g.set_type("court", TypeStatus::Rejected);
    assert_eq!(g.types().iter().find(|t| t.name == "court").unwrap().status, TypeStatus::Approved);
    assert_eq!(g.entities().len(), 1);
}

#[test]
fn unequal_event_ranges_stay_distinct_in_either_order() {
    let build = |order: bool| {
        let (mut g, src) = graph_with_source();
        let r1 = When::Range { start: day(2025, 3, 12), end: day(2025, 3, 13) };
        let r2 = When::Range { start: day(2025, 3, 12), end: day(2025, 3, 15) };
        if order {
            g.add_event("Visit", r1, vec![], mention(&src, "12-13")).unwrap();
            g.add_event("Visit", r2, vec![], mention(&src, "12-15")).unwrap();
        } else {
            g.add_event("Visit", r2, vec![], mention(&src, "12-15")).unwrap();
            g.add_event("Visit", r1, vec![], mention(&src, "12-13")).unwrap();
        }
        g
    };
    let forward = build(true);
    let reverse = build(false);
    assert_eq!(forward.events().len(), 2);
    assert_eq!(reverse.events().len(), 2);
    let ends: Vec<_> = forward
        .events()
        .values()
        .filter_map(|e| match &e.when {
            When::Range { end, .. } => Some(*end),
            _ => None,
        })
        .collect();
    assert!(ends.contains(&day(2025, 3, 13)) && ends.contains(&day(2025, 3, 15)), "no endpoint discarded: {ends:?}");
    assert_eq!(forward.events().keys().collect::<Vec<_>>(), reverse.events().keys().collect::<Vec<_>>(), "order-independent ids");
}
