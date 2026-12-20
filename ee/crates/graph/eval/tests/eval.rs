//! Step 11 acceptance: corpus shape, gold internal consistency, and the
//! harness scoring deterministic graph outputs. All fixtures synthetic.
//! These tests verify the harness and corpus; they are not a model spike.

use std::path::PathBuf;
use std::time::Duration;

use chrono::NaiveDate;
use linchpin_graph::{Added, Entity, Event, Graph, Id, Locator, Mention, Provenance, Source, SourceKind, When};
use linchpin_graph_eval::{build_matter, load_corpus, p95_ms, resolve_gold_body_facts, score};

fn corpus_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures").join("corpus")
}

fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

#[test]
fn corpus_has_ten_matters_with_attachments_and_gold() {
    let corpus = load_corpus(&corpus_dir()).unwrap();
    assert_eq!(corpus.len(), 10);
    assert!(
        corpus
            .iter()
            .any(|(dir, _)| { std::fs::read_dir(dir).unwrap().filter_map(Result::ok).any(|e| e.path().extension().is_some_and(|x| x == "eml")) })
    );
    // At least half the matters carry an attachment in their gold.
    let with_docs = corpus.iter().filter(|(_, g)| g.entities.iter().any(|e| e.r#type == "document")).count();
    assert!(with_docs >= 5, "matters with documents: {with_docs}");
    // Every matter has header gold to score.
    assert!(corpus.iter().all(|(_, g)| !g.entities.is_empty() && !g.relations.is_empty() && !g.events.is_empty()));
}

#[test]
fn gold_relative_dates_resolve_from_anchors_and_no_anchor_stays_unresolved() {
    let corpus = load_corpus(&corpus_dir()).unwrap();
    let by_name = |name: &str| corpus.iter().find(|(_, g)| g.matter == name).map(|(_, g)| g).unwrap();
    let (resolved, unresolved) = resolve_gold_body_facts(by_name("matter-01-spa"));
    assert_eq!(resolved.get("SPA signed"), Some(&day(2025, 3, 1)));
    assert_eq!(resolved.get("Completion payment due"), Some(&day(2025, 3, 31)));
    assert!(unresolved.is_empty());
    // matter-04: anchor has no known date, so the relative fact is an
    // expected NoAnchor abstention, not a guessed date.
    let (resolved, unresolved) = resolve_gold_body_facts(by_name("matter-04-no-anchor"));
    assert!(resolved.is_empty());
    assert_eq!(unresolved, vec!["Payment due".to_owned()]);
    assert!(by_name("matter-04-no-anchor").body_abstentions.iter().any(|a| a.reason == "no_anchor"));
}

#[test]
fn deterministic_candidate_scores_header_gold_and_keeps_body_facts_pending() {
    for (dir, gold) in load_corpus(&corpus_dir()).unwrap() {
        let (graph, latencies) = build_matter(&dir).unwrap();
        let report = score(&gold, &graph, &latencies);
        assert_eq!(report.entity_f1, 1.0, "{} entities: {report:?}", gold.matter);
        assert_eq!(report.relation_f1, 1.0, "{} relations: {report:?}", gold.matter);
        assert_eq!(report.event_date_accuracy, 1.0, "{} dates: {report:?}", gold.matter);
        assert_eq!(report.event_participant_accuracy, 1.0, "{} participants: {report:?}", gold.matter);
        assert_eq!(report.unsupported_rate, 0.0, "{} unsupported: {report:?}", gold.matter);
        assert_eq!(report.abstention_recall, 1.0, "{} abstentions: {report:?}", gold.matter);
        assert_eq!(report.pending_body_facts, gold.body_facts.len());
        // Body facts are pending model integration, so no gate claim.
        assert!(!report.gate_applicable, "baseline mention text is not independently verified evidence");
        assert!(!report.meets_gates());
        assert!(!report.meets_gates() || gold.body_facts.is_empty(), "{}: gate claimed with pending facts", gold.matter);
    }
}

#[test]
fn build_matter_preserves_exact_mime_part_provenance() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures").join("corpus").join("matter-01-spa");
    let (graph, _latencies) = build_matter(&dir).unwrap();
    let document = graph.entities().values().find(|e| e.type_name == "document" && e.name == "SPA-final.txt").expect("document entity");
    assert!(
        document.mentions.iter().any(|m| m.locator == Locator::MimePart { path: vec![1] }
            && m.text == "SPA-final.txt"
            && m.provenance == Provenance::Header
            && graph.sources().get(&m.source).is_some_and(|s| s.kind == SourceKind::Email)),
        "document header evidence cites the parent email at its MIME part: {:?}",
        document.mentions
    );
    assert!(
        !document.mentions.iter().any(|m| matches!(&m.locator, Locator::Header { .. })),
        "attachment file name must not be presented as a top-level header: {:?}",
        document.mentions
    );
    assert!(
        graph
            .relations()
            .values()
            .any(|r| r.predicate == "attached_to" && r.mentions.iter().any(|m| matches!(&m.locator, Locator::MimePart { path } if path == &[1])))
    );
}

#[test]
fn score_detects_missing_extra_and_unsupported_facts() {
    let corpus = load_corpus(&corpus_dir()).unwrap();
    let gold = corpus.iter().find(|(_, g)| g.matter == "matter-07-lease").map(|(_, g)| g).unwrap();
    // A graph with one party only: entity/relation/date recall must drop.
    let mut g = Graph::new();
    let src = g.add_source(Source::new(SourceKind::Email, "1-root.eml", "hash-1")).unwrap();
    let mention = Mention {
        source: src.clone(),
        locator: Locator::Header { name: "From".to_owned() },
        text: "dave@vendor.example".to_owned(),
        provenance: Provenance::Header,
        confidence: None,
    };
    let added = g.add_entity("party", "dave@vendor.example", vec![mention]).unwrap();
    assert!(matches!(added, Added::Recorded(_)));
    let report = score(gold, &g, &[]);
    assert!(report.entity_f1 < 1.0, "{report:?}");
    assert_eq!(report.relation_f1, 0.0);
    assert_eq!(report.event_date_accuracy, 0.0);
    assert_eq!(report.counts.predicted_entities, 1);
    assert_eq!(report.counts.predicted_events, 0);
}

fn lease_gold() -> linchpin_graph_eval::Gold {
    load_corpus(&corpus_dir()).unwrap().into_iter().find(|(_, g)| g.matter == "matter-07-lease").map(|(_, g)| g).unwrap()
}

fn mention_for(g: &mut Graph, text: &str) -> Mention {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let hash = format!("adv-{}-{}", text, COUNTER.fetch_add(1, Ordering::Relaxed));
    let src = g.add_source(Source::new(SourceKind::Email, "adv.eml", &hash)).unwrap();
    Mention {
        source: src,
        locator: Locator::Header { name: "From".to_owned() },
        text: text.to_owned(),
        provenance: Provenance::Header,
        confidence: None,
    }
}

fn insert_entity(g: &mut Graph, id: &str, type_name: &str, name: &str, mentions: Vec<Mention>) {
    let id = Id(id.to_owned());
    insert_fact(
        g,
        "entities",
        &id,
        &Entity { id: id.clone(), type_name: type_name.to_owned(), name: name.to_owned(), aliases: Vec::new(), mentions },
    );
}

fn insert_fact(g: &mut Graph, collection: &str, id: &Id, fact: &impl serde::Serialize) {
    let mut json: serde_json::Value = serde_json::from_str(&g.to_json().unwrap()).unwrap();
    json[collection][&id.0] = serde_json::to_value(fact).unwrap();
    *g = Graph::from_json(&json.to_string()).unwrap();
}

#[test]
fn duplicate_predicted_entity_is_not_collapsed_by_set_f1() {
    let gold = lease_gold();
    let mut g = Graph::new();
    let m1 = mention_for(&mut g, "dave@vendor.example");
    let m2 = mention_for(&mut g, "dave@vendor.example");
    insert_entity(&mut g, "ent_a", "party", "dave@vendor.example", vec![m1]);
    insert_entity(&mut g, "ent_b", "party", "dave@vendor.example", vec![m2]);
    let report = score(&gold, &g, &[]);
    // One-to-one: one duplicate is a false positive; precision 1/2, recall 1/2.
    assert_eq!(report.entity_f1, 0.5, "{report:?}");
    assert_eq!(report.counts.unassessed_facts, 1, "duplicate must be unassessed, not matched twice: {report:?}");
}

#[test]
fn duplicate_event_cannot_inflate_date_accuracy_above_one() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures").join("corpus").join("matter-07-lease");
    let (mut g, latencies) = build_matter(&dir).unwrap();
    let gold = lease_gold();
    let original = g.events().values().next().unwrap().clone();
    let dup = Event {
        id: Id("evt_dup".to_owned()),
        label: original.label.clone(),
        when: original.when.clone(),
        participants: original.participants.clone(),
        mentions: original.mentions.clone(),
    };
    insert_fact(&mut g, "events", &dup.id, &dup);
    let report = score(&gold, &g, &latencies);
    assert!(report.event_date_accuracy <= 1.0, "bounded: {report:?}");
    assert!((report.event_date_accuracy - 2.0 / 3.0).abs() < 1e-9, "extra event penalised via max(gold,predicted): {report:?}");
    assert_eq!(report.counts.unassessed_facts, 1, "{report:?}");
}

#[test]
fn unmatched_predictions_do_not_dilute_unsupported_rate() {
    let gold = lease_gold();
    let mut g = Graph::new();
    // One assessed, unsupported entity (mention lacks the gold evidence).
    let m = mention_for(&mut g, "unrelated text");
    insert_entity(&mut g, "ent_bad", "party", "dave@vendor.example", vec![m]);
    // Nine unassessed extras must not dilute the rate.
    for i in 0..9 {
        let m = mention_for(&mut g, &format!("extra{i}"));
        insert_entity(&mut g, &format!("ent_extra{i}"), "party", &format!("extra{i}@x.example"), vec![m]);
    }
    let report = score(&gold, &g, &[]);
    assert_eq!(report.counts.assessed_facts, 1, "{report:?}");
    assert_eq!(report.counts.unassessed_facts, 9, "{report:?}");
    assert_eq!(report.unsupported_rate, 1.0, "unsupported over assessed only: {report:?}");
    assert_eq!(report.counts.unsupported_facts, 1);
}

#[test]
fn unsupported_matched_fact_counts_once() {
    let gold = lease_gold();
    let mut g = Graph::new();
    let m = mention_for(&mut g, "unrelated text");
    insert_entity(&mut g, "ent_bad", "party", "dave@vendor.example", vec![m]);
    let report = score(&gold, &g, &[]);
    assert_eq!(report.counts.unsupported_facts, 1, "one fact, one count: {report:?}");
    assert_eq!(report.unsupported_rate, 1.0, "{report:?}");
}

#[test]
fn wrong_date_event_is_assessed_not_unmatched_and_blocks_accuracy() {
    let gold = lease_gold();
    let mut g = Graph::new();
    let m = mention_for(&mut g, "Wed, 19 Mar 2025 09:00:00 +0000");
    let _added = g.add_entity("party", "dave@vendor.example", vec![m.clone()]).unwrap();
    let ent_id = g.entities().values().next().unwrap().id.clone();
    g.add_event("Email sent", When::Day { date: day(2025, 3, 25) }, vec![ent_id], vec![m]).unwrap();
    let report = score(&gold, &g, &[]);
    assert_eq!(report.event_date_accuracy, 0.0, "label-matched but wrong date: {report:?}");
    assert_eq!(report.counts.unassessed_facts, 0, "date-mismatched event is still assessed: {report:?}");
    assert_eq!(report.counts.assessed_facts, 2, "{report:?}");
}

#[test]
fn gate_fails_when_unassessed_predictions_exist_even_if_f1_passes() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures").join("corpus").join("matter-07-lease");
    let (mut g, latencies) = build_matter(&dir).unwrap();
    let gold = lease_gold();
    let m = mention_for(&mut g, "intruder@x.example");
    insert_entity(&mut g, "ent_intruder", "party", "intruder@x.example", vec![m]);
    let report = score(&gold, &g, &latencies);
    assert!(report.entity_f1 >= 0.80, "F1 alone would pass: {report:?}");
    assert_eq!(report.counts.unassessed_facts, 1, "{report:?}");
    assert!(!report.meets_gates(), "unassessed prediction must block the gate: {report:?}");
}

#[test]
fn ambiguous_event_does_not_steal_later_exact_match() {
    // Synthetic, adversarial: an ambiguous prediction (date matches gold 1,
    // participants match neither) sorts before an exact prediction for gold 1.
    // Greedy per-event matching pairs the ambiguous prediction with gold 1
    // and leaves the exact prediction with gold 2. Global one-to-one
    // matching within the label must give gold 1 to the exact prediction
    // and gold 2 to the ambiguous one, preserving evidence assessment.
    let gold = linchpin_graph_eval::Gold {
        matter: "synthetic-steal".to_owned(),
        entities: Vec::new(),
        relations: Vec::new(),
        events: vec![
            linchpin_graph_eval::GoldEvent {
                label: "Email sent".to_owned(),
                date: day(2025, 3, 19),
                participants: vec!["alice@example".to_owned()],
                evidence: "alice evidence".to_owned(),
            },
            linchpin_graph_eval::GoldEvent {
                label: "Email sent".to_owned(),
                date: day(2025, 3, 20),
                participants: vec!["bob@example".to_owned()],
                evidence: "bob evidence".to_owned(),
            },
        ],
        body_facts: Vec::new(),
        body_abstentions: Vec::new(),
        abstentions: Vec::new(),
    };
    let mut g = Graph::new();
    let ma = mention_for(&mut g, "alice@example");
    insert_entity(&mut g, "ent_alice", "party", "alice@example", vec![ma]);
    let mb = mention_for(&mut g, "bob@example");
    insert_entity(&mut g, "ent_bob", "party", "bob@example", vec![mb]);
    let ambiguous = Event {
        id: Id("evt_a_ambiguous".to_owned()),
        label: "Email sent".to_owned(),
        when: When::Day { date: day(2025, 3, 19) },
        participants: vec![Id("ent_alice".to_owned()), Id("ent_bob".to_owned())],
        mentions: vec![mention_for(&mut g, "bob evidence")],
    };
    let exact = Event {
        id: Id("evt_b_exact".to_owned()),
        label: "Email sent".to_owned(),
        when: When::Day { date: day(2025, 3, 19) },
        participants: vec![Id("ent_alice".to_owned())],
        mentions: vec![mention_for(&mut g, "alice evidence")],
    };
    insert_fact(&mut g, "events", &ambiguous.id, &ambiguous);
    insert_fact(&mut g, "events", &exact.id, &exact);
    let report = score(&gold, &g, &[]);
    // Only the exact prediction can be date- and participant-correct.
    assert_eq!(report.event_date_accuracy, 0.5, "{report:?}");
    assert_eq!(report.event_participant_accuracy, 0.5, "{report:?}");
    assert_eq!(report.counts.assessed_facts, 2, "both events assessed: {report:?}");
    // The two events are assessed; the two entities have no gold entries.
    assert_eq!(report.counts.unassessed_facts, 2, "entities only: {report:?}");
    assert_eq!(report.unsupported_rate, 0.0, "global pairing preserves evidence support: {report:?}");
}

#[test]
fn p95_uses_nearest_rank() {
    let durations: Vec<Duration> = (1..=20).map(Duration::from_millis).collect();
    assert_eq!(p95_ms(&durations), 19.0);
    assert_eq!(p95_ms(&[]), 0.0);
}
