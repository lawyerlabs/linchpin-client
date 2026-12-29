//! Step 11 acceptance: corpus shape, gold internal consistency, and the
//! harness scoring deterministic graph outputs. All fixtures synthetic.
//! These tests verify the harness and corpus; they are not a model spike.

use std::path::PathBuf;
use std::time::Duration;

use chrono::NaiveDate;
use linchpin_graph::{Added, Entity, Event, Graph, Id, Locator, Mention, Provenance, Source, SourceKind, When};
use linchpin_graph_eval::{
    build_matter, load_corpus, p95_ms, resolve_gold_body_facts, score, score_body_candidates, score_body_events, score_with_root,
};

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
fn body_gold_quotes_identify_actual_decoded_mime_spans() {
    let mut annotated = 0;
    for (dir, gold) in load_corpus(&corpus_dir()).unwrap() {
        for fact in gold.body_facts {
            let span = fact.source_span.expect("every corpus body fact needs a source span");
            assert!(!fact.evidence.trim().is_empty(), "{}: empty evidence", fact.label);
            assert!(matches!(std::path::Path::new(&span.email).components().collect::<Vec<_>>().as_slice(), [std::path::Component::Normal(_)]));
            let bytes = std::fs::read(dir.join(&span.email)).unwrap();
            use sha2::{Digest, Sha256};
            let hash: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
            assert_eq!(span.sha256.as_deref(), Some(hash.as_str()), "{}: {}", gold.matter, fact.label);
            let message = mail_parser::MessageParser::default().parse(&bytes).expect("source email parses");
            let mut id = 0;
            for child in &span.mime_part {
                id = *message.parts[id].sub_parts().expect("path enters a multipart").get(*child).expect("part exists") as usize;
            }
            let text = message.parts[id].contents();
            assert_eq!(text.get(span.start..span.end), Some(fact.evidence.as_bytes()), "{}: {}", gold.matter, fact.label);
            annotated += 1;
        }
    }
    assert!(annotated > 0);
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
fn gold_relative_chains_resolve_independently_of_annotation_order() {
    let mut gold = adv_gold();
    let fact = |label: &str, date, relative| linchpin_graph_eval::GoldBodyFact {
        label: label.into(),
        participants: Vec::new(),
        evidence: "fixture".into(),
        source_span: None,
        date,
        relative,
    };
    let relative = |anchor: &str, days| Some(linchpin_graph_eval::GoldRelative { anchor: anchor.into(), days });
    gold.body_facts =
        vec![fact("last", None, relative("middle", 2)), fact("middle", None, relative("first", 1)), fact("first", Some(day(2025, 3, 1)), None)];
    let (resolved, unresolved) = resolve_gold_body_facts(&gold);
    assert_eq!(resolved.get("last"), Some(&day(2025, 3, 4)));
    assert!(unresolved.is_empty());
    gold.body_facts.reverse();
    assert_eq!(resolve_gold_body_facts(&gold), (resolved, unresolved));
}

#[test]
fn gold_ambiguous_or_invalid_anchors_never_resolve_dependents() {
    let mut gold = adv_gold();
    let fact = |label: &str, date, relative| linchpin_graph_eval::GoldBodyFact {
        label: label.into(),
        participants: Vec::new(),
        evidence: "fixture".into(),
        source_span: None,
        date,
        relative,
    };
    let relative = |anchor: &str, days| Some(linchpin_graph_eval::GoldRelative { anchor: anchor.into(), days });
    gold.body_facts = vec![
        fact("duplicate", Some(day(2025, 3, 1)), None),
        fact("duplicate", Some(day(2025, 3, 2)), None),
        fact("dependent", None, relative("duplicate", 1)),
        fact("cycle-a", None, relative("cycle-b", 1)),
        fact("cycle-b", None, relative("cycle-a", 1)),
        fact("cycle-dependent", None, relative("cycle-a", 1)),
        fact("self-cycle", None, relative("self-cycle", 1)),
        fact("blank-anchor", None, relative(" ", 1)),
        fact(" ", Some(day(2025, 3, 1)), None),
        fact("conflict", Some(day(2025, 3, 1)), relative("duplicate", 1)),
        fact("undated", None, None),
        fact("missing-anchor", None, relative("absent", 1)),
        fact("overflow", None, relative("maximum", 1)),
        fact("after-overflow", None, relative("overflow", -1)),
        fact("extreme", None, relative("maximum", i64::MIN)),
        fact("maximum", Some(chrono::NaiveDate::MAX), None),
        fact("minimum", Some(chrono::NaiveDate::MIN), None),
        fact("underflow", None, relative("minimum", -1)),
    ];
    let (resolved, unresolved) = resolve_gold_body_facts(&gold);
    assert_eq!(resolved.len(), 2);
    assert!(resolved.contains_key("maximum"));
    for label in [
        "duplicate",
        "dependent",
        "cycle-a",
        "cycle-b",
        "cycle-dependent",
        "self-cycle",
        "blank-anchor",
        " ",
        "conflict",
        "undated",
        "missing-anchor",
        "overflow",
        "after-overflow",
        "extreme",
        "underflow",
    ] {
        assert!(unresolved.iter().any(|item| item == label), "{label}: {unresolved:?}");
    }
}

#[test]
fn gold_body_date_can_use_a_unique_header_event_anchor() {
    let mut gold = adv_gold();
    gold.events.push(linchpin_graph_eval::GoldEvent {
        label: "Notice sent".into(),
        date: day(2025, 3, 1),
        participants: Vec::new(),
        evidence: "fixture".into(),
    });
    gold.body_facts.push(linchpin_graph_eval::GoldBodyFact {
        label: "Response due".into(),
        participants: Vec::new(),
        evidence: "fixture".into(),
        source_span: None,
        date: None,
        relative: Some(linchpin_graph_eval::GoldRelative { anchor: "Notice sent".into(), days: 14 }),
    });
    let (resolved, unresolved) = resolve_gold_body_facts(&gold);
    assert_eq!(resolved.get("Response due"), Some(&day(2025, 3, 15)));
    assert!(!resolved.contains_key("Notice sent"));
    assert!(unresolved.is_empty());

    gold.events.push(gold.events[0].clone());
    let (resolved, unresolved) = resolve_gold_body_facts(&gold);
    assert!(resolved.is_empty());
    assert_eq!(unresolved, vec!["Response due"]);
}

#[test]
fn body_event_diagnostics_require_verified_gold_and_exact_cited_text() {
    use sha2::{Digest, Sha256};
    let (dir, gold) = load_corpus(&corpus_dir()).unwrap().into_iter().find(|(_, g)| g.matter == "matter-02-cc-alias").unwrap();
    let fact = &gold.body_facts[0];
    let span = fact.source_span.as_ref().unwrap();
    let bytes = std::fs::read(dir.join(&span.email)).unwrap();
    let hash: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    let mut graph = Graph::new();
    let src = graph.add_source(Source::new(SourceKind::Email, &span.email, &hash)).unwrap();
    let mention = Mention {
        source: src,
        locator: Locator::MimeText { path: span.mime_part.clone(), start: span.start, end: span.end },
        text: fact.evidence.clone(),
        provenance: Provenance::Model,
        confidence: None,
    };
    let good = match graph.add_event(&fact.label, When::Day { date: fact.date.unwrap() }, vec![], vec![mention.clone()]).unwrap() {
        Added::Recorded(id) => id,
        other => panic!("unexpected {other:?}"),
    };
    let wrong = match graph.add_event(&fact.label, When::Day { date: day(2025, 3, 13) }, vec![], vec![mention]).unwrap() {
        Added::Recorded(id) => id,
        other => panic!("unexpected {other:?}"),
    };
    let report = score_body_events(&gold, &graph, &[wrong, good.clone()], Some(&dir)).unwrap();
    assert_eq!(report.gold_events, 2);
    assert_eq!(report.unverified_gold_events, 0);
    assert_eq!(report.matched_events, 1);
    assert_eq!(report.supported_events, 1);
    assert_eq!(report.date_correct, 1);
    assert_eq!(report.unmatched_events, 1);
    assert_eq!(report.date_accuracy, Some(0.5));
    assert!(score_body_events(&gold, &graph, &[good.clone(), good.clone()], Some(&dir)).is_err());
    assert!(score_body_events(&gold, &graph, &[Id("missing".into())], Some(&dir)).is_err());
    let no_root = score_body_events(&gold, &graph, &[], None).unwrap();
    assert_eq!(no_root.unverified_gold_events, 2);
    assert_eq!(no_root.date_correct, 0);
    assert_eq!(no_root.date_accuracy, None);
    let mut bad_gold = gold.clone();
    bad_gold.body_facts[0].source_span.as_mut().unwrap().email = "../outside.eml".into();
    let report = score_body_events(&bad_gold, &graph, std::slice::from_ref(&good), Some(&dir)).unwrap();
    assert_eq!(report.unverified_gold_events, 1);
    assert_eq!(report.unmatched_events, 1);
    assert_eq!(report.date_accuracy, None);
    bad_gold = gold.clone();
    bad_gold.body_facts[0].source_span.as_mut().unwrap().sha256 = Some("wrong".into());
    assert_eq!(score_body_events(&bad_gold, &graph, std::slice::from_ref(&good), Some(&dir)).unwrap().date_accuracy, None);
    let mut unresolved_gold = gold.clone();
    let mut unresolved = unresolved_gold.body_facts[0].clone();
    unresolved.label = "Unresolved deadline".into();
    unresolved.date = None;
    unresolved.relative = Some(linchpin_graph_eval::GoldRelative { anchor: "Missing anchor".into(), days: 1 });
    unresolved_gold.body_facts.push(unresolved);
    let report = score_body_events(&unresolved_gold, &graph, std::slice::from_ref(&good), Some(&dir)).unwrap();
    assert_eq!(report.unresolved_gold_events, 1);
    assert_eq!(report.date_correct, 1);
    assert_eq!(report.date_accuracy, None);
    let mut duplicate_gold = gold.clone();
    duplicate_gold.body_facts.push(duplicate_gold.body_facts[0].clone());
    let report = score_body_events(&duplicate_gold, &graph, &[good], Some(&dir)).unwrap();
    assert_eq!(report.unresolved_gold_events, 2);
    assert_eq!(report.matched_events, 0);
    assert_eq!(report.date_accuracy, None);
}

#[test]
fn body_diagnostics_suppress_unverified_predicted_relative_dates() {
    use sha2::{Digest, Sha256};
    let (dir, gold) = load_corpus(&corpus_dir()).unwrap().into_iter().find(|(_, g)| g.matter == "matter-02-cc-alias").unwrap();
    let fact = &gold.body_facts[0];
    let span = fact.source_span.as_ref().unwrap();
    let bytes = std::fs::read(dir.join(&span.email)).unwrap();
    let hash: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    let mut relative_graph = Graph::new();
    let source = relative_graph.add_source(Source::new(SourceKind::Email, &span.email, &hash)).unwrap();
    let mention = Mention {
        source,
        locator: Locator::MimeText { path: span.mime_part.clone(), start: span.start, end: span.end },
        text: fact.evidence.clone(),
        provenance: Provenance::Model,
        confidence: None,
    };
    let anchor = match relative_graph.add_event("anchor", When::Day { date: day(2025, 3, 10) }, vec![], vec![mention.clone()]).unwrap() {
        Added::Recorded(id) => id,
        other => panic!("unexpected {other:?}"),
    };
    let relative = match relative_graph.add_event(&fact.label, When::Relative { days: 2, anchor }, vec![], vec![mention]).unwrap() {
        Added::Recorded(id) => id,
        other => panic!("unexpected {other:?}"),
    };
    let report = score_body_events(&gold, &relative_graph, &[relative], Some(&dir)).unwrap();
    assert_eq!(report.unverified_relative_predictions, 1);
    assert_eq!(report.date_accuracy, None);
}

#[test]
fn body_event_diagnostics_distinguish_wrong_and_fabricated_quotes() {
    use sha2::{Digest, Sha256};
    let (dir, gold) = load_corpus(&corpus_dir()).unwrap().into_iter().find(|(_, g)| g.matter == "matter-02-cc-alias").unwrap();
    let fact = &gold.body_facts[0];
    let span = fact.source_span.as_ref().unwrap();
    let bytes = std::fs::read(dir.join(&span.email)).unwrap();
    let hash: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    for (quote, expected_unverified, expected_unsupported) in [("by 13 March 2025", 1, 0), ("by 12 March", 0, 1)] {
        let mut graph = Graph::new();
        let src = graph.add_source(Source::new(SourceKind::Email, &span.email, &hash)).unwrap();
        let mention = Mention {
            source: src,
            locator: Locator::MimeText { path: span.mime_part.clone(), start: span.start, end: span.start + quote.len() },
            text: quote.into(),
            provenance: Provenance::Model,
            confidence: None,
        };
        let event = match graph.add_event(&fact.label, When::Day { date: fact.date.unwrap() }, vec![], vec![mention]).unwrap() {
            Added::Recorded(id) => id,
            other => panic!("unexpected {other:?}"),
        };
        let report = score_body_events(&gold, &graph, &[event], Some(&dir)).unwrap();
        assert_eq!(report.unverified_events, expected_unverified, "{report:?}");
        assert_eq!(report.unsupported_events, expected_unsupported, "{report:?}");
        assert_eq!(report.date_correct, 0);
        if expected_unverified > 0 {
            assert_eq!(report.date_accuracy, None);
        }
    }
}

#[test]
fn empty_body_diagnostics_have_no_date_accuracy() {
    let report = score_body_events(&adv_gold(), &Graph::new(), &[], None).unwrap();
    assert_eq!(report.date_accuracy, None);
    assert_eq!(report.predicted_events, 0);
}

#[test]
fn raw_body_candidates_preserve_duplicate_occurrences_without_graph_insertion() {
    use sha2::{Digest, Sha256};
    let (dir, mut gold) = load_corpus(&corpus_dir()).unwrap().into_iter().find(|(_, g)| g.matter == "matter-02-cc-alias").unwrap();
    gold.body_facts.truncate(1);
    let fact = &gold.body_facts[0];
    let span = fact.source_span.as_ref().unwrap();
    let bytes = std::fs::read(dir.join(&span.email)).unwrap();
    let hash: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    let mut graph = Graph::new();
    let source = graph.add_source(Source::new(SourceKind::Email, &span.email, &hash)).unwrap();
    let mention = Mention {
        source,
        locator: Locator::MimeText { path: span.mime_part.clone(), start: span.start, end: span.end },
        text: fact.evidence.clone(),
        provenance: Provenance::Model,
        confidence: None,
    };
    let candidate = Event {
        id: Id("candidate-1".into()),
        label: fact.label.clone(),
        when: When::Day { date: fact.date.unwrap() },
        participants: Vec::new(),
        mentions: vec![mention],
    };
    let mut duplicate = candidate.clone();
    duplicate.id = Id("candidate-2".into());
    assert_eq!(score_body_candidates(&gold, &graph, std::slice::from_ref(&candidate), Some(&dir)).unwrap().date_accuracy, Some(1.0));
    let report = score_body_candidates(&gold, &graph, &[candidate.clone(), duplicate], Some(&dir)).unwrap();
    assert_eq!(report.predicted_events, 2);
    assert_eq!(report.matched_events, 1);
    assert_eq!(report.unmatched_events, 1);
    assert_eq!(report.date_accuracy, Some(0.5));
    assert!(graph.events().is_empty(), "diagnostics must not insert candidate facts");
    assert!(score_body_candidates(&gold, &graph, &[candidate.clone(), candidate], Some(&dir)).is_err());
}

#[test]
fn raw_body_candidates_reject_dangling_references_and_graph_id_collisions() {
    let dir = adv_dir("candidate-refs");
    let gold = adv_gold();
    let mut graph = adv_graph("1-root.eml", &adv_hash(), "alice@firm.example", Locator::Header { name: "From".into() });
    let mention = graph.entities().values().next().unwrap().mentions[0].clone();
    let mut candidate = Event {
        id: Id("raw".into()),
        label: "body".into(),
        when: When::Day { date: day(2025, 3, 1) },
        participants: Vec::new(),
        mentions: vec![mention.clone()],
    };
    candidate.mentions[0].source = Id("missing-source".into());
    assert!(score_body_candidates(&gold, &graph, std::slice::from_ref(&candidate), Some(&dir)).is_err());
    candidate.mentions[0] = mention.clone();
    candidate.when = When::Relative { days: 1, anchor: Id("missing-anchor".into()) };
    assert!(score_body_candidates(&gold, &graph, std::slice::from_ref(&candidate), Some(&dir)).is_err());
    let event = match graph.add_event("existing", When::Day { date: day(2025, 3, 1) }, vec![], vec![mention]).unwrap() {
        Added::Recorded(id) => id,
        other => panic!("unexpected {other:?}"),
    };
    candidate.when = When::Day { date: day(2025, 3, 1) };
    candidate.id = event.clone();
    assert!(score_body_candidates(&gold, &graph, &[candidate], Some(&dir)).is_err());
    assert!(score_body_events(&gold, &graph, &[event], Some(&dir)).is_ok());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn body_diagnostics_do_not_credit_unverified_relative_anchors() {
    use sha2::{Digest, Sha256};
    let (dir, gold) = load_corpus(&corpus_dir()).unwrap().into_iter().find(|(_, g)| g.matter == "matter-01-spa").unwrap();
    let fact = gold.body_facts.iter().find(|fact| fact.label == "Completion payment due").unwrap();
    let span = fact.source_span.as_ref().unwrap();
    let bytes = std::fs::read(dir.join(&span.email)).unwrap();
    let hash: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    let mut graph = Graph::new();
    let source = graph.add_source(Source::new(SourceKind::Email, &span.email, &hash)).unwrap();
    let mention = Mention {
        source,
        locator: Locator::MimeText { path: span.mime_part.clone(), start: span.start, end: span.end },
        text: fact.evidence.clone(),
        provenance: Provenance::Model,
        confidence: None,
    };
    let event = match graph.add_event(&fact.label, When::Day { date: day(2025, 3, 31) }, vec![], vec![mention]).unwrap() {
        Added::Recorded(id) => id,
        other => panic!("unexpected {other:?}"),
    };
    let report = score_body_events(&gold, &graph, &[event], Some(&dir)).unwrap();
    assert_eq!(report.supported_events, 1, "{report:?}");
    assert_eq!(report.unverified_relative_gold_events, 1, "{report:?}");
    assert_eq!(report.date_correct, 0);
    assert_eq!(report.date_accuracy, None);
    let no_predictions = score_body_events(&gold, &graph, &[], Some(&dir)).unwrap();
    assert_eq!(no_predictions.unverified_relative_gold_events, 1);
    assert_eq!(no_predictions.date_accuracy, None);
}

#[test]
fn deterministic_candidate_scores_header_gold_and_keeps_body_facts_pending() {
    for (dir, gold) in load_corpus(&corpus_dir()).unwrap() {
        let (graph, latencies) = build_matter(&dir).unwrap();
        let report = score_with_root(&gold, &graph, &latencies, Some(&dir));
        assert_eq!(report.counts.unverified_facts, 0, "{} unverified: {report:?}", gold.matter);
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
    let dir = adv_dir("duplicate");
    let mut gold = adv_gold();
    gold.entities.push(linchpin_graph_eval::GoldEntity { r#type: "party".into(), key: "missing@example".into(), evidence: "missing@example".into() });
    let mut g = adv_graph("1-root.eml", &adv_hash(), "alice@firm.example", Locator::Header { name: "From".into() });
    let mention = g.entities().values().next().unwrap().mentions[0].clone();
    insert_entity(&mut g, "ent_duplicate", "party", "alice@firm.example", vec![mention]);
    let report = score_with_root(&gold, &g, &[], Some(&dir));
    // One-to-one: one duplicate is a false positive; precision 1/2, recall 1/2.
    assert_eq!(report.entity_f1, 0.5, "{report:?}");
    assert_eq!(report.counts.unassessed_facts, 1, "duplicate must be unassessed, not matched twice: {report:?}");
    std::fs::remove_dir_all(&dir).unwrap();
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
    let report = score_with_root(&gold, &g, &latencies, Some(&dir));
    assert!(report.event_date_accuracy <= 1.0, "bounded: {report:?}");
    assert!((report.event_date_accuracy - 2.0 / 3.0).abs() < 1e-9, "extra event penalised via max(gold,predicted): {report:?}");
    assert_eq!(report.counts.unassessed_facts, 1, "{report:?}");
}

#[test]
fn unmatched_predictions_do_not_dilute_unsupported_rate() {
    let dir = adv_dir("unsupported-extra");
    let mut gold = adv_gold();
    gold.entities[0].evidence = "absent evidence".into();
    let mut g = adv_graph("1-root.eml", &adv_hash(), "alice@firm.example", Locator::Header { name: "From".into() });
    // Nine unassessed extras must not dilute the rate.
    for i in 0..9 {
        let m = mention_for(&mut g, &format!("extra{i}"));
        insert_entity(&mut g, &format!("ent_extra{i}"), "party", &format!("extra{i}@x.example"), vec![m]);
    }
    let report = score_with_root(&gold, &g, &[], Some(&dir));
    assert_eq!(report.counts.assessed_facts, 1, "{report:?}");
    assert_eq!(report.counts.unassessed_facts, 9, "{report:?}");
    assert_eq!(report.unsupported_rate, 1.0, "unsupported over assessed only: {report:?}");
    assert_eq!(report.counts.unsupported_facts, 1);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn unsupported_matched_fact_counts_once() {
    let dir = adv_dir("unsupported");
    let mut gold = adv_gold();
    gold.entities[0].evidence = "absent evidence".into();
    let g = adv_graph("1-root.eml", &adv_hash(), "alice@firm.example", Locator::Header { name: "From".into() });
    let report = score_with_root(&gold, &g, &[], Some(&dir));
    assert_eq!(report.counts.unsupported_facts, 1, "one fact, one count: {report:?}");
    assert_eq!(report.unsupported_rate, 1.0, "{report:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn wrong_date_event_is_assessed_not_unmatched_and_blocks_accuracy() {
    let dir = adv_dir("wrong-date");
    let mut gold = adv_gold();
    gold.events.push(linchpin_graph_eval::GoldEvent {
        label: "Email sent".into(),
        date: day(2025, 3, 3),
        participants: vec!["alice@firm.example".into()],
        evidence: "Mon, 3 Mar 2025".into(),
    });
    let mut g = adv_graph("1-root.eml", &adv_hash(), "alice@firm.example", Locator::Header { name: "From".into() });
    let source = g.sources().keys().next().unwrap().clone();
    let m = Mention {
        source,
        locator: Locator::Header { name: "Date".into() },
        text: "Mon, 3 Mar 2025".into(),
        provenance: Provenance::Header,
        confidence: None,
    };
    let ent_id = g.entities().values().next().unwrap().id.clone();
    g.add_event("Email sent", When::Day { date: day(2025, 3, 25) }, vec![ent_id], vec![m]).unwrap();
    let report = score_with_root(&gold, &g, &[], Some(&dir));
    assert_eq!(report.event_date_accuracy, 0.0, "label-matched but wrong date: {report:?}");
    assert_eq!(report.counts.unassessed_facts, 0, "date-mismatched event is still assessed: {report:?}");
    assert_eq!(report.counts.assessed_facts, 2, "{report:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn gate_fails_when_unassessed_predictions_exist_even_if_f1_passes() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures").join("corpus").join("matter-07-lease");
    let (mut g, latencies) = build_matter(&dir).unwrap();
    let gold = lease_gold();
    let m = mention_for(&mut g, "intruder@x.example");
    insert_entity(&mut g, "ent_intruder", "party", "intruder@x.example", vec![m]);
    let report = score_with_root(&gold, &g, &latencies, Some(&dir));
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
    let dir = adv_dir("matching");
    let contents = b"From: Alice <alice@example>\nTo: Bob <bob@example>\nSubject: alice evidence\nX-Evidence: bob evidence\n\n";
    std::fs::write(dir.join("matching.eml"), contents).unwrap();
    use sha2::{Digest, Sha256};
    let hash: String = Sha256::digest(contents).iter().map(|b| format!("{b:02x}")).collect();
    let mut g = Graph::new();
    let source = g.add_source(Source::new(SourceKind::Email, "matching.eml", &hash)).unwrap();
    let mention = |name: &str, text: &str| Mention {
        source: source.clone(),
        locator: Locator::Header { name: name.into() },
        text: text.into(),
        provenance: Provenance::Header,
        confidence: None,
    };
    let ma = mention("From", "alice@example");
    insert_entity(&mut g, "ent_alice", "party", "alice@example", vec![ma]);
    let mb = mention("To", "bob@example");
    insert_entity(&mut g, "ent_bob", "party", "bob@example", vec![mb]);
    let ambiguous = Event {
        id: Id("evt_a_ambiguous".to_owned()),
        label: "Email sent".to_owned(),
        when: When::Day { date: day(2025, 3, 19) },
        participants: vec![Id("ent_alice".to_owned()), Id("ent_bob".to_owned())],
        mentions: vec![mention("X-Evidence", "bob evidence")],
    };
    let exact = Event {
        id: Id("evt_b_exact".to_owned()),
        label: "Email sent".to_owned(),
        when: When::Day { date: day(2025, 3, 19) },
        participants: vec![Id("ent_alice".to_owned())],
        mentions: vec![mention("Subject", "alice evidence")],
    };
    insert_fact(&mut g, "events", &ambiguous.id, &ambiguous);
    insert_fact(&mut g, "events", &exact.id, &exact);
    let report = score_with_root(&gold, &g, &[], Some(&dir));
    // Only the exact prediction can be date- and participant-correct.
    assert_eq!(report.event_date_accuracy, 0.5, "{report:?}");
    assert_eq!(report.event_participant_accuracy, 0.5, "{report:?}");
    assert_eq!(report.counts.assessed_facts, 2, "both events assessed: {report:?}");
    assert_eq!(report.counts.unassessed_facts, 2, "entities only: {report:?}");
    assert_eq!(report.unsupported_rate, 0.0, "global pairing preserves evidence support: {report:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}

const ADV_EML: &str = "From: Alice Example <alice@firm.example>\nTo: Bob Example <bob@client.example>\nDate: Mon, 3 Mar 2025 09:15:00 +0000\nSubject: x\nContent-Type: multipart/mixed; boundary=\"b\"\n\n--b\nContent-Type: text/plain\n\nhello\n--b\nContent-Type: text/plain; name=\"Doc.txt\"\nContent-Disposition: attachment; filename=\"Doc.txt\"\nContent-Transfer-Encoding: base64\n\naGk=\n--b--\n";

fn adv_dir(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    loop {
        let dir = std::env::temp_dir().join(format!("graph-eval-adv-{tag}-{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed)));
        match std::fs::create_dir(&dir) {
            Ok(()) => {
                std::fs::write(dir.join("1-root.eml"), ADV_EML).unwrap();
                return dir;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => panic!("cannot create synthetic test directory: {error}"),
        }
    }
}

fn adv_hash() -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(ADV_EML.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn adv_gold() -> linchpin_graph_eval::Gold {
    linchpin_graph_eval::Gold {
        matter: "adv".into(),
        entities: vec![linchpin_graph_eval::GoldEntity {
            r#type: "party".into(),
            key: "alice@firm.example".into(),
            evidence: "alice@firm.example".into(),
        }],
        relations: Vec::new(),
        events: Vec::new(),
        body_facts: Vec::new(),
        body_abstentions: Vec::new(),
        abstentions: Vec::new(),
    }
}

fn adv_graph(path: &str, hash: &str, text: &str, locator: Locator) -> Graph {
    let mut g = Graph::new();
    let src = g.add_source(Source::new(SourceKind::Email, path, hash)).unwrap();
    insert_entity(
        &mut g,
        "ent",
        "party",
        "alice@firm.example",
        vec![Mention { source: src, locator, text: text.into(), provenance: Provenance::Header, confidence: None }],
    );
    g
}

#[test]
fn verified_header_support_requires_actual_source_bytes() {
    let dir = adv_dir("good");
    let g = adv_graph("1-root.eml", &adv_hash(), "alice@firm.example", Locator::Header { name: "From".into() });
    let r = score_with_root(&adv_gold(), &g, &[], Some(&dir));
    assert_eq!(r.counts.assessed_facts, 1, "{r:?}");
    assert_eq!(r.counts.unverified_facts, 0, "{r:?}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn gold_evidence_elsewhere_in_header_does_not_support_unrelated_mention() {
    let dir = adv_dir("unrelated-mention");
    let graph = adv_graph("1-root.eml", &adv_hash(), "Alice Example", Locator::Header { name: "From".into() });
    let report = score_with_root(&adv_gold(), &graph, &[], Some(&dir));
    assert_eq!(report.counts.unsupported_facts, 1, "{report:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn address_prefix_and_display_text_do_not_verify_a_different_address() {
    let dir = adv_dir("address-prefix");
    for header in [
        "From: Mallory <alice@firm.example.evil>\n\n",
        "From: alice@firm.example fan <other@example>\n\n",
        "From: alice@firm.example <other@example>\n\n",
    ] {
        std::fs::write(dir.join("1-root.eml"), header).unwrap();
        use sha2::{Digest, Sha256};
        let hash: String = Sha256::digest(header.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
        let graph = adv_graph("1-root.eml", &hash, "alice@firm.example", Locator::Header { name: "From".into() });
        let report = score_with_root(&adv_gold(), &graph, &[], Some(&dir));
        assert_eq!(report.counts.unverified_facts, 1, "{report:?}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn missing_root_never_verifies_or_qualifies_evidence() {
    let graph = adv_graph("1-root.eml", &adv_hash(), "alice@firm.example", Locator::Header { name: "From".into() });
    let report = score(&adv_gold(), &graph, &[]);
    assert_eq!(report.counts.unverified_facts, 1);
    assert!(!report.meets_gates());
}

#[test]
fn missing_gold_evidence_is_unverified() {
    let dir = adv_dir("empty-gold");
    let mut gold = adv_gold();
    gold.entities[0].evidence.clear();
    let graph = adv_graph("1-root.eml", &adv_hash(), "alice@firm.example", Locator::Header { name: "From".into() });
    let report = score_with_root(&gold, &graph, &[], Some(&dir));
    assert_eq!(report.counts.unverified_facts, 1, "{report:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn no_assessed_facts_cannot_qualify() {
    let mut gold = adv_gold();
    gold.entities.clear();
    let mut report = score(&gold, &Graph::new(), &[]);
    report.gate_applicable = true;
    assert!(!report.meets_gates());
}

#[test]
fn fabricated_mention_text_and_changed_source_are_unverified() {
    let dir = adv_dir("fabricated");
    // Mention text matches gold but is not in the actual From header.
    let g = adv_graph("1-root.eml", &adv_hash(), "alice@firm.example <spoofed@x.example>", Locator::Header { name: "From".into() });
    let r = score_with_root(&adv_gold(), &g, &[], Some(&dir));
    assert_eq!(r.counts.unverified_facts, 1, "fabricated text: {r:?}");
    // Source changed after hashing.
    std::fs::write(dir.join("1-root.eml"), ADV_EML.replace("alice@firm.example", "mallory@x.example")).unwrap();
    let g = adv_graph("1-root.eml", &adv_hash(), "alice@firm.example", Locator::Header { name: "From".into() });
    let r = score_with_root(&adv_gold(), &g, &[], Some(&dir));
    assert_eq!(r.counts.unverified_facts, 1, "hash mismatch: {r:?}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn duplicate_headers_are_ambiguous_without_an_occurrence_locator() {
    let dir = adv_dir("duplicate-header");
    let content = format!("From: Other <other@example>\n{ADV_EML}");
    std::fs::write(dir.join("1-root.eml"), &content).unwrap();
    use sha2::{Digest, Sha256};
    let hash: String = Sha256::digest(content.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    let graph = adv_graph("1-root.eml", &hash, "alice@firm.example", Locator::Header { name: "From".into() });
    let report = score_with_root(&adv_gold(), &graph, &[], Some(&dir));
    assert_eq!(report.counts.unverified_facts, 1, "{report:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn escaping_missing_and_unsupported_locators_are_unverified() {
    let dir = adv_dir("escape");
    let g = adv_graph("../1-root.eml", &adv_hash(), "alice@firm.example", Locator::Header { name: "From".into() });
    assert_eq!(score_with_root(&adv_gold(), &g, &[], Some(&dir)).counts.unverified_facts, 1);
    let g = adv_graph("missing.eml", &adv_hash(), "alice@firm.example", Locator::Header { name: "From".into() });
    assert_eq!(score_with_root(&adv_gold(), &g, &[], Some(&dir)).counts.unverified_facts, 1);
    let g = adv_graph("1-root.eml", &adv_hash(), "alice@firm.example", Locator::Page { page: 0, bbox: None });
    assert_eq!(score_with_root(&adv_gold(), &g, &[], Some(&dir)).counts.unverified_facts, 1);
    std::fs::remove_dir_all(&dir).ok();
}

#[cfg(unix)]
#[test]
fn symlink_outside_the_matter_root_is_unverified() {
    let dir = adv_dir("symlink-root");
    let outside = adv_dir("symlink-outside");
    std::os::unix::fs::symlink(outside.join("1-root.eml"), dir.join("link.eml")).unwrap();
    let graph = adv_graph("link.eml", &adv_hash(), "alice@firm.example", Locator::Header { name: "From".into() });
    let report = score_with_root(&adv_gold(), &graph, &[], Some(&dir));
    assert_eq!(report.counts.unverified_facts, 1, "{report:?}");
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&outside).unwrap();
}

#[test]
fn mime_part_verification_checks_actual_attachment_name() {
    let dir = adv_dir("mime");
    let mut gold = adv_gold();
    gold.entities = vec![linchpin_graph_eval::GoldEntity { r#type: "document".into(), key: "Doc.txt".into(), evidence: "Doc.txt".into() }];
    let mut g = Graph::new();
    let src = g.add_source(Source::new(SourceKind::Email, "1-root.eml", &adv_hash())).unwrap();
    insert_entity(
        &mut g,
        "doc",
        "document",
        "Doc.txt",
        vec![Mention {
            source: src,
            locator: Locator::MimePart { path: vec![1] },
            text: "Doc.txt".into(),
            provenance: Provenance::Header,
            confidence: None,
        }],
    );
    assert_eq!(score_with_root(&gold, &g, &[], Some(&dir)).counts.assessed_facts, 1);
    // Wrong part position and forged name both unverified.
    let mut g2 = Graph::new();
    let src = g2.add_source(Source::new(SourceKind::Email, "1-root.eml", &adv_hash())).unwrap();
    insert_entity(
        &mut g2,
        "doc",
        "document",
        "Doc.txt",
        vec![Mention {
            source: src,
            locator: Locator::MimePart { path: vec![0] },
            text: "Doc.txt".into(),
            provenance: Provenance::Header,
            confidence: None,
        }],
    );
    assert_eq!(score_with_root(&gold, &g2, &[], Some(&dir)).counts.unverified_facts, 1);
    std::fs::remove_dir_all(&dir).ok();
}

fn score_mime_name(dir: &std::path::Path, content: &str, text: &str, path: Vec<usize>) -> linchpin_graph_eval::Counts {
    use sha2::{Digest, Sha256};
    std::fs::write(dir.join("1-root.eml"), content).unwrap();
    let hash: String = Sha256::digest(content.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    let mut gold = adv_gold();
    gold.entities = vec![linchpin_graph_eval::GoldEntity { r#type: "document".into(), key: text.into(), evidence: text.into() }];
    let mut g = Graph::new();
    let src = g.add_source(Source::new(SourceKind::Email, "1-root.eml", &hash)).unwrap();
    insert_entity(
        &mut g,
        "doc",
        "document",
        text,
        vec![Mention { source: src, locator: Locator::MimePart { path }, text: text.into(), provenance: Provenance::Header, confidence: None }],
    );
    score_with_root(&gold, &g, &[], Some(dir)).counts
}

#[test]
fn mime_part_root_attachment_name_is_verified() {
    let dir = adv_dir("mime-root");
    let valid = "Content-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=\"note.txt\"\r\n\r\nhello";
    let counts = score_mime_name(&dir, valid, "note.txt", vec![]);
    assert_eq!(counts.assessed_facts, 1, "{counts:?}");
    assert_eq!(counts.unverified_facts, 0);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn ambiguous_attachment_names_are_unverified() {
    let dir = adv_dir("mime-ambiguous-name");
    // Duplicate/conflicting filename metadata is ambiguous: unverified, not supported.
    for headers in [
        "Content-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=a; filename=b",
        "Content-Type: application/octet-stream; name=b\r\nContent-Disposition: attachment; filename=a",
        "Content-Type: application/octet-stream\r\nContent-Disposition: attachment; filename*=UTF-8''note.txt",
    ] {
        let content = format!(
            "Content-Type: multipart/mixed; boundary=x\r\n\r\n--x\r\nContent-Type: text/plain\r\n\r\nbody\r\n--x\r\n{headers}\r\n\r\nhello\r\n--x--\r\n"
        );
        // Match the name the old lenient enumerator would have trusted.
        let attachment = linchpin_graph::email::attachments(content.as_bytes()).into_iter().next().unwrap();
        let name = attachment.name.unwrap();
        let counts = score_mime_name(&dir, &content, &name, attachment.part);
        assert_eq!(counts.assessed_facts, 0, "{counts:?}");
        assert_eq!(counts.unverified_facts, 1, "{counts:?}");
        assert_eq!(counts.unsupported_facts, 0, "{counts:?}");
    }
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn mime_text_support_requires_exact_quote_in_hash_checked_part() {
    let dir = adv_dir("mime-text");
    let mut gold = adv_gold();
    gold.entities[0].evidence = "hello".into();
    let cite = |text: &str, path, start, end, hash: &str| adv_graph("1-root.eml", hash, text, Locator::MimeText { path, start, end });
    let good = cite("hello", vec![0], 0, 5, &adv_hash());
    let report = score_with_root(&gold, &good, &[], Some(&dir));
    assert_eq!(report.counts.assessed_facts, 1, "{report:?}");
    assert_eq!(report.counts.unsupported_facts, 0, "{report:?}");
    assert!(!report.meets_gates());

    for bad in [
        cite("jello", vec![0], 0, 5, &adv_hash()),
        cite("hello", vec![1], 0, 5, &adv_hash()),
        cite("hello", vec![8], 0, 5, &adv_hash()),
        cite("hello", vec![0], 0, 5, "wrong-hash"),
    ] {
        let report = score_with_root(&gold, &bad, &[], Some(&dir));
        assert_eq!(report.counts.unverified_facts, 1, "{report:?}");
        assert!(!report.meets_gates());
    }
    let short = cite("hell", vec![0], 0, 4, &adv_hash());
    let report = score_with_root(&gold, &short, &[], Some(&dir));
    assert_eq!(report.counts.unsupported_facts, 1, "{report:?}");

    gold.entities[0].evidence = "hi".into();
    let attachment = cite("hi", vec![1], 0, 2, &adv_hash());
    let report = score_with_root(&gold, &attachment, &[], Some(&dir));
    assert_eq!(report.counts.assessed_facts, 1);
    assert_eq!(report.counts.unsupported_facts, 0);

    let html = b"Content-Type: text/html; charset=utf-8\n\nhello";
    std::fs::write(dir.join("1-root.eml"), html).unwrap();
    use sha2::{Digest, Sha256};
    let hash: String = Sha256::digest(html).iter().map(|b| format!("{b:02x}")).collect();
    gold.entities[0].evidence = "hello".into();
    let unsupported_content = cite("hello", vec![], 0, 5, &hash);
    let report = score_with_root(&gold, &unsupported_content, &[], Some(&dir));
    assert_eq!(report.counts.unverified_facts, 1, "{report:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn p95_uses_nearest_rank() {
    let durations: Vec<Duration> = (1..=20).map(Duration::from_millis).collect();
    assert_eq!(p95_ms(&durations), 19.0);
    assert_eq!(p95_ms(&[]), 0.0);
}

fn gold_relation(subject: &str, predicate: &str, object: &str, evidence: &str, occ: Option<&str>) -> linchpin_graph_eval::GoldRelation {
    gold_relation_obj(subject, predicate, object, evidence, occ, None)
}

fn gold_relation_obj(
    subject: &str,
    predicate: &str,
    object: &str,
    evidence: &str,
    occ: Option<&str>,
    obj_occ: Option<&str>,
) -> linchpin_graph_eval::GoldRelation {
    linchpin_graph_eval::GoldRelation {
        subject: subject.into(),
        predicate: predicate.into(),
        object: object.into(),
        evidence: evidence.into(),
        subject_occurrence: occ.map(Into::into),
        object_occurrence: obj_occ.map(Into::into),
    }
}

#[test]
fn swapped_duplicate_attachment_parents_are_penalised() {
    let gold = linchpin_graph_eval::Gold {
        matter: "synthetic-dup".into(),
        entities: Vec::new(),
        relations: vec![
            gold_relation("notes.txt", "attached_to", "source:a.eml", "notes.txt", Some("a.eml")),
            gold_relation("notes.txt", "attached_to", "source:b.eml", "notes.txt", Some("b.eml")),
        ],
        events: Vec::new(),
        body_facts: Vec::new(),
        body_abstentions: Vec::new(),
        abstentions: Vec::new(),
    };
    let mut g = Graph::new();
    let a = g.add_source(Source::new(SourceKind::Email, "a.eml", "hash-a")).unwrap();
    let b = g.add_source(Source::new(SourceKind::Email, "b.eml", "hash-b")).unwrap();
    let ment = |src: &Id| Mention {
        source: src.clone(),
        locator: Locator::MimePart { path: vec![1] },
        text: "notes.txt".into(),
        provenance: Provenance::Header,
        confidence: None,
    };
    // Two occurrences, each citing its own parent email.
    insert_entity(&mut g, "ent_doc_a", "document", "notes.txt", vec![ment(&a)]);
    insert_entity(&mut g, "ent_doc_b", "document", "notes.txt", vec![ment(&b)]);
    // Swapped parents: doc_a -> b, doc_b -> a.
    for (doc, parent) in [("ent_doc_a", &b), ("ent_doc_b", &a)] {
        let rel = linchpin_graph::Relation {
            id: Id(format!("rel_{doc}")),
            subject: Id(doc.into()),
            predicate: "attached_to".into(),
            object: parent.clone(),
            mentions: vec![ment(parent)],
        };
        insert_fact(&mut g, "relations", &rel.id, &rel);
    }
    let report = score(&gold, &g, &[]);
    assert!(report.relation_f1 < 1.0, "swapped parents must not score perfect: {report:?}");
    assert_eq!(report.counts.unassessed_facts, 4, "2 entities + 2 swapped relations: {report:?}");
}

#[test]
fn event_ended_relation_counts_in_scoring() {
    let gold = linchpin_graph_eval::Gold {
        matter: "synthetic-event-rel".into(),
        entities: Vec::new(),
        relations: Vec::new(),
        events: Vec::new(),
        body_facts: Vec::new(),
        body_abstentions: Vec::new(),
        abstentions: Vec::new(),
    };
    let mut g = Graph::new();
    let src = g.add_source(Source::new(SourceKind::Email, "1.eml", "hash-e")).unwrap();
    let m = Mention {
        source: src.clone(),
        locator: Locator::Header { name: "Date".into() },
        text: "2025-03-03".into(),
        provenance: Provenance::Header,
        confidence: None,
    };
    let ev = g.add_event("Email sent", When::Day { date: day(2025, 3, 3) }, vec![], vec![m.clone()]).unwrap();
    let ev_id = match ev {
        Added::Recorded(id) => id,
        Added::Held(_) => panic!("held"),
    };
    g.add_relation(&ev_id, "concerns", &src, vec![m]).unwrap();
    let report = score(&gold, &g, &[]);
    assert_eq!(report.counts.predicted_relations, 1);
    assert_eq!(report.counts.unassessed_facts, 2, "event + event-ended relation, neither dropped: {report:?}");
    assert_eq!(report.relation_f1, 0.0, "{report:?}");
}

#[test]
fn gate_positive_control_passes_and_unassessed_alone_blocks_it() {
    let passing = linchpin_graph_eval::Report {
        matter: "synthetic-gate".into(),
        entity_f1: 1.0,
        relation_f1: 1.0,
        event_date_accuracy: 1.0,
        event_participant_accuracy: 1.0,
        unsupported_rate: 0.0,
        abstention_rate: 0.0,
        abstention_recall: 1.0,
        p95_ms: 1.0,
        pending_body_facts: 0,
        pending_body_abstentions: 0,
        unassessed_facts: 0,
        gate_applicable: true,
        counts: linchpin_graph_eval::Counts {
            gold_entities: 1,
            predicted_entities: 1,
            gold_relations: 1,
            predicted_relations: 1,
            gold_events: 1,
            predicted_events: 1,
            abstentions: 0,
            unsupported_facts: 0,
            assessed_facts: 3,
            unverified_facts: 0,
            unassessed_facts: 0,
        },
    };
    assert!(passing.meets_gates(), "positive control must pass");
    let mut blocked = passing.clone();
    blocked.unassessed_facts = 1;
    blocked.counts.unassessed_facts = 1;
    assert!(!blocked.meets_gates(), "only unassessed_facts changed, gate must fail");
}

#[test]
fn same_basename_in_different_directories_swapped_parents_are_penalised() {
    let gold = linchpin_graph_eval::Gold {
        matter: "synthetic-dup-dirs".into(),
        entities: Vec::new(),
        relations: vec![
            gold_relation_obj("notes.txt", "attached_to", "source:1.eml", "notes.txt", Some("dir-a/1.eml"), Some("dir-a/1.eml")),
            gold_relation_obj("notes.txt", "attached_to", "source:1.eml", "notes.txt", Some("dir-b/1.eml"), Some("dir-b/1.eml")),
        ],
        events: Vec::new(),
        body_facts: Vec::new(),
        body_abstentions: Vec::new(),
        abstentions: Vec::new(),
    };
    let mut g = Graph::new();
    let a = g.add_source(Source::new(SourceKind::Email, "dir-a/1.eml", "hash-da")).unwrap();
    let b = g.add_source(Source::new(SourceKind::Email, "dir-b/1.eml", "hash-db")).unwrap();
    let ment = |src: &Id| Mention {
        source: src.clone(),
        locator: Locator::MimePart { path: vec![1] },
        text: "notes.txt".into(),
        provenance: Provenance::Header,
        confidence: None,
    };
    insert_entity(&mut g, "ent_doc_a", "document", "notes.txt", vec![ment(&a)]);
    insert_entity(&mut g, "ent_doc_b", "document", "notes.txt", vec![ment(&b)]);
    // Swapped parents: doc_a -> b, doc_b -> a. Basename-only identity
    // would see both objects as `source:1.eml` and score this perfect.
    for (doc, parent) in [("ent_doc_a", &b), ("ent_doc_b", &a)] {
        let rel = linchpin_graph::Relation {
            id: Id(format!("rel_{doc}")),
            subject: Id(doc.into()),
            predicate: "attached_to".into(),
            object: parent.clone(),
            mentions: vec![ment(parent)],
        };
        insert_fact(&mut g, "relations", &rel.id, &rel);
    }
    let report = score(&gold, &g, &[]);
    assert!(report.relation_f1 < 1.0, "swapped parents must not score perfect: {report:?}");
    assert_eq!(report.counts.unassessed_facts, 4, "2 entities + 2 swapped relations: {report:?}");
}

#[test]
fn duplicate_document_entities_as_relation_objects_swapped_are_penalised() {
    // Duplicate `notes.txt` entities in the object position, each claimed
    // by a distinct fixed subject: occurrence must disambiguate there too.
    let gold = linchpin_graph_eval::Gold {
        matter: "synthetic-dup-object".into(),
        entities: Vec::new(),
        relations: vec![
            gold_relation_obj("Alice", "sent", "notes.txt", "notes.txt", None, Some("dir-a/1.eml")),
            gold_relation_obj("Bob", "sent", "notes.txt", "notes.txt", None, Some("dir-b/1.eml")),
        ],
        events: Vec::new(),
        body_facts: Vec::new(),
        body_abstentions: Vec::new(),
        abstentions: Vec::new(),
    };
    let mut g = Graph::new();
    let a = g.add_source(Source::new(SourceKind::Email, "dir-a/1.eml", "hash-da")).unwrap();
    let b = g.add_source(Source::new(SourceKind::Email, "dir-b/1.eml", "hash-db")).unwrap();
    let ment = |src: &Id| Mention {
        source: src.clone(),
        locator: Locator::MimePart { path: vec![1] },
        text: "notes.txt".into(),
        provenance: Provenance::Header,
        confidence: None,
    };
    insert_entity(&mut g, "ent_alice", "party", "Alice", vec![ment(&a)]);
    insert_entity(&mut g, "ent_bob", "party", "Bob", vec![ment(&b)]);
    insert_entity(&mut g, "ent_doc_a", "document", "notes.txt", vec![ment(&a)]);
    insert_entity(&mut g, "ent_doc_b", "document", "notes.txt", vec![ment(&b)]);
    // Swapped objects: Alice's relation points at doc_b, Bob's at doc_a.
    for (subj, doc) in [("ent_alice", "ent_doc_b"), ("ent_bob", "ent_doc_a")] {
        let rel = linchpin_graph::Relation {
            id: Id(format!("rel_{subj}")),
            subject: Id(subj.into()),
            predicate: "sent".into(),
            object: Id(doc.into()),
            mentions: vec![ment(&a)],
        };
        insert_fact(&mut g, "relations", &rel.id, &rel);
    }
    let report = score(&gold, &g, &[]);
    assert!(report.relation_f1 < 1.0, "swapped duplicate objects must not score perfect: {report:?}");
    assert_eq!(report.counts.unassessed_facts, 6, "4 entities + 2 swapped relations: {report:?}");
}

#[test]
fn same_basename_sources_as_relation_subjects_swapped_are_penalised() {
    // Same-basename sources in the subject position: subject occurrence
    // must disambiguate there too, not only for objects.
    let gold = linchpin_graph_eval::Gold {
        matter: "synthetic-dup-subject-src".into(),
        entities: Vec::new(),
        relations: vec![
            gold_relation_obj("source:1.eml", "concerns", "Alice", "Alice", Some("dir-a/1.eml"), None),
            gold_relation_obj("source:1.eml", "concerns", "Bob", "Bob", Some("dir-b/1.eml"), None),
        ],
        events: Vec::new(),
        body_facts: Vec::new(),
        body_abstentions: Vec::new(),
        abstentions: Vec::new(),
    };
    let mut g = Graph::new();
    let a = g.add_source(Source::new(SourceKind::Email, "dir-a/1.eml", "hash-da")).unwrap();
    let b = g.add_source(Source::new(SourceKind::Email, "dir-b/1.eml", "hash-db")).unwrap();
    let ment = |src: &Id| Mention {
        source: src.clone(),
        locator: Locator::Header { name: "From".into() },
        text: "x".into(),
        provenance: Provenance::Header,
        confidence: None,
    };
    insert_entity(&mut g, "ent_alice", "party", "Alice", vec![ment(&a)]);
    insert_entity(&mut g, "ent_bob", "party", "Bob", vec![ment(&b)]);
    // Swapped: dir-a source points at Bob, dir-b source at Alice.
    for (src, obj) in [(&a, "ent_bob"), (&b, "ent_alice")] {
        let rel = linchpin_graph::Relation {
            id: Id(format!("rel_{obj}")),
            subject: src.clone(),
            predicate: "concerns".into(),
            object: Id(obj.into()),
            mentions: vec![ment(src)],
        };
        insert_fact(&mut g, "relations", &rel.id, &rel);
    }
    let report = score(&gold, &g, &[]);
    assert!(report.relation_f1 < 1.0, "swapped same-basename subjects must not score perfect: {report:?}");
    assert_eq!(report.counts.unassessed_facts, 4, "2 entities + 2 swapped relations: {report:?}");
}
