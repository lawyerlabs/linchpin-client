//! Step 11 evaluation harness for `linchpin-graph` (plan §6 step 11, §7).
//!
//! The harness is deliberately decoupled from any extractor: it scores a
//! [`Graph`] produced by *any* pipeline (deterministic adapters today, a
//! local-model extractor later) against annotated gold in
//! `fixtures/corpus/*/gold.json`. Gold facts that only a body-text extractor
//! can produce are kept in `body_facts` and reported as pending, never
//! silently scored as failures or passes. Matching is one-to-one: a
//! predicted fact consumes at most one gold fact. Only matched facts are
//! assessed for evidence support; unmatched predictions are reported as
//! `unassessed_facts`, excluded from the unsupported rate, and block
//! `meets_gates()`. No result here is a spike result:
//! the corpus exercises only what the deterministic adapters already do,
//! plus gold body facts reserved for model integration.
//!
//! Gold key conventions:
//! - party entities are keyed by lowercase email address (the adapter's
//!   merge key); document entities by attachment file name.
//! - relations use entity keys, or `source:<file name>` for a source end.
//! - `evidence` is a case-insensitive substring that must appear in the
//!   actual cited source span (a verified header value or MIME-part file
//!   name), never merely in `Mention.text`. Matched facts whose mentions
//!   cannot be verified against hash-checked, path-contained source bytes
//!   are counted as `unverified_facts`/`unassessed_facts` and block
//!   `meets_gates()`. `gate_applicable` stays false until body, wrong-merge
//!   and network gates are also established.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub mod corpus_spike;
pub mod spike;

use chrono::NaiveDate;
use linchpin_graph::attachment::{ConvertedPage, ingest_attachment};
use linchpin_graph::email::{attachments, ingest_eml};
use linchpin_graph::{Graph, Id, Provenance};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Gates from plan §7, set before any results. They apply only when no
/// gold `body_facts` are pending (see [`Report::gate_applicable`]).
pub const ENTITY_F1_GATE: f64 = 0.80;
pub const EVENT_DATE_ACCURACY_GATE: f64 = 0.90;
pub const UNSUPPORTED_RATE_GATE: f64 = 0.01;
pub const P95_GATE_MS: f64 = 5000.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GoldEntity {
    pub r#type: String,
    pub key: String,
    pub evidence: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GoldRelation {
    pub subject: String,
    pub predicate: String,
    pub object: String,
    pub evidence: String,
    /// Occurrence discriminator for a subject shared by several predicted
    /// entities (e.g. two `notes.txt` attachments): the full recorded
    /// `path` of the source citing the subject's first mention (its parent
    /// email), not just its basename, so same-named files in different
    /// directories stay distinct. Plain file names still work when the
    /// recorded path is just a file name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject_occurrence: Option<String>,
    /// Symmetric counterpart of `subject_occurrence`: full-path
    /// discriminator for an object that is ambiguous at its endpoint —
    /// a duplicate `type:name` entity (first-mention source path) or a
    /// source whose basename collides (its own full path).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object_occurrence: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GoldEvent {
    pub label: String,
    pub date: NaiveDate,
    pub participants: Vec<String>,
    pub evidence: String,
}

/// A fact stated in a body or attachment page, not in headers. Only a
/// body-text extractor (step 9) can produce these; scored only when the
/// candidate pipeline claims to extract body text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GoldBodyFact {
    pub label: String,
    pub participants: Vec<String>,
    pub evidence: String,
    /// Location of the quoted evidence in the decoded MIME part, when annotated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_span: Option<GoldSourceSpan>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<NaiveDate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relative: Option<GoldRelative>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GoldSourceSpan {
    pub email: String,
    /// SHA-256 of the independently annotated email file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// Zero-based child indices from the root MIME part.
    pub mime_part: Vec<usize>,
    /// Half-open byte range in mail-parser's part contents (UTF-8 for text).
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GoldRelative {
    pub days: i64,
    pub anchor: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GoldAbstention {
    pub reason: String,
    pub what: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Gold {
    pub matter: String,
    pub entities: Vec<GoldEntity>,
    pub relations: Vec<GoldRelation>,
    pub events: Vec<GoldEvent>,
    #[serde(default)]
    pub body_facts: Vec<GoldBodyFact>,
    #[serde(default)]
    pub body_abstentions: Vec<GoldAbstention>,
    #[serde(default)]
    pub abstentions: Vec<GoldAbstention>,
}

pub fn load_gold(path: &Path) -> Result<Gold, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// All `(matter dir, gold)` pairs under `corpus_dir`, sorted by matter name.
pub fn load_corpus(corpus_dir: &Path) -> Result<Vec<(PathBuf, Gold)>, String> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(corpus_dir)
        .map_err(|e| format!("{}: {e}", corpus_dir.display()))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    dirs.into_iter()
        .map(|dir| {
            let gold = load_gold(&dir.join("gold.json"))?;
            Ok((dir, gold))
        })
        .collect()
}

/// Resolve gold `body_facts` internally: dated facts are anchors; relative
/// facts resolve through uniquely named body or header anchors regardless of annotation order.
/// Missing, ambiguous, cyclic, conflicting and overflowing dates stay unresolved.
pub fn resolve_gold_body_facts(gold: &Gold) -> (BTreeMap<String, NaiveDate>, Vec<String>) {
    enum Anchor<'a> {
        Absolute(NaiveDate),
        Relative(&'a GoldRelative),
        Invalid,
    }
    let mut by_label: BTreeMap<&str, Option<Anchor<'_>>> = BTreeMap::new();
    for event in &gold.events {
        by_label.entry(event.label.as_str()).and_modify(|entry| *entry = None).or_insert(Some(Anchor::Absolute(event.date)));
    }
    for fact in &gold.body_facts {
        let anchor = match (fact.date, &fact.relative) {
            (Some(date), None) => Anchor::Absolute(date),
            (None, Some(relative)) => Anchor::Relative(relative),
            _ => Anchor::Invalid,
        };
        by_label.entry(fact.label.as_str()).and_modify(|entry| *entry = None).or_insert(Some(anchor));
    }
    let mut cache: BTreeMap<&str, Option<NaiveDate>> = BTreeMap::new();
    for &label in by_label.keys() {
        let mut current = label;
        let mut seen = std::collections::HashSet::new();
        let mut chain = Vec::new();
        let mut date = loop {
            if let Some(cached) = cache.get(current) {
                break *cached;
            }
            if current.trim().is_empty() || !seen.insert(current) {
                break None;
            }
            let Some(Some(anchor)) = by_label.get(current) else { break None };
            match anchor {
                Anchor::Absolute(date) => {
                    cache.insert(current, Some(*date));
                    break Some(*date);
                }
                Anchor::Relative(relative) => {
                    chain.push((current, relative.days));
                    current = relative.anchor.as_str();
                }
                Anchor::Invalid => break None,
            }
        };
        for (name, offset) in chain.into_iter().rev() {
            let days = chrono::Days::new(offset.unsigned_abs());
            date = date.and_then(|base| if offset >= 0 { base.checked_add_days(days) } else { base.checked_sub_days(days) });
            cache.insert(name, date);
        }
        cache.entry(label).or_insert(date);
    }
    let mut resolved = BTreeMap::new();
    let mut unresolved = Vec::new();
    let body_labels: std::collections::BTreeSet<&str> = gold.body_facts.iter().map(|fact| fact.label.as_str()).collect();
    for label in body_labels {
        match cache.get(label).copied().flatten() {
            Some(date) => {
                resolved.insert(label.to_owned(), date);
            }
            None => unresolved.push(label.to_owned()),
        }
    }
    (resolved, unresolved)
}

/// Build a candidate graph from one matter folder with the deterministic
/// adapters only: every `.eml` (sorted), then each decoded attachment as
/// caller-converted pages split on form feeds (`\f`). Returns the graph
/// and the per-email ingest durations for latency reporting.
pub fn build_matter(dir: &Path) -> Result<(Graph, Vec<Duration>), String> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "eml"))
        .collect();
    files.sort();
    let mut graph = Graph::new();
    let mut latencies = Vec::new();
    for file in files {
        let bytes = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let start = Instant::now();
        let source_id = ingest_eml(&mut graph, &file_name(&file), &bytes).map_err(|e| e.to_string())?;
        for attachment in attachments(&bytes) {
            // No file-name metadata: no honest name to cite, so the part
            // is skipped rather than given an invented label.
            let Some(name) = &attachment.name else { continue };
            let hash: String = Sha256::digest(&attachment.bytes).iter().map(|b| format!("{b:02x}")).collect();
            let pages: Vec<ConvertedPage> = attachment
                .bytes
                .split(|b| *b == b'\x0c')
                .map(|chunk| String::from_utf8_lossy(chunk).trim().to_owned())
                .enumerate()
                .filter(|(_, text)| !text.is_empty())
                .map(|(index, text)| ConvertedPage { index, text, bbox: None, provenance: Provenance::NativeText, confidence: None })
                .collect();
            // Preserve the exact MIME-part position: the document's
            // header evidence cites the parent email at that part.
            ingest_attachment(&mut graph, &source_id, name, &hash, Some(&attachment.part), &pages).map_err(|e| e.to_string())?;
        }
        latencies.push(start.elapsed());
    }
    Ok((graph, latencies))
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// One-to-one multiset match: each predicted key consumes at most one
/// unused gold key. Duplicates on either side count as extra facts,
/// never as extra matches. Returns the number of matched pairs.
fn match_count(predicted: &[String], gold: &[String]) -> usize {
    let mut used = vec![false; gold.len()];
    let mut tp = 0;
    for p in predicted {
        if let Some(i) = gold.iter().enumerate().find(|(i, g)| *g == p && !used[*i]).map(|(i, _)| i) {
            used[i] = true;
            tp += 1;
        }
    }
    tp
}

fn f1(predicted_len: usize, gold_len: usize, tp: usize) -> f64 {
    if predicted_len == 0 && gold_len == 0 {
        return 1.0;
    }
    let precision = if predicted_len == 0 { 0.0 } else { tp as f64 / predicted_len as f64 };
    let recall = if gold_len == 0 { 0.0 } else { tp as f64 / gold_len as f64 };
    if precision + recall == 0.0 { 0.0 } else { 2.0 * precision * recall / (precision + recall) }
}

/// Outcome of checking a matched fact's mentions against actual source bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Evidence {
    /// A mention resolved to verified bytes and the gold needle is in the cited span.
    Supported,
    /// Bytes resolved and the mention is genuine, but the needle is absent from the span.
    Unsupported,
    /// No mention could be verified: missing/changed/escaping source, bad hash,
    /// fabricated mention text, or an unsupported/malformed locator.
    Unverified,
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Read a relative file whose canonical path stays inside the supplied root.
/// The caller must prevent concurrent replacement while evaluating.
fn contained_bytes(root: &Path, path: &str) -> Option<Vec<u8>> {
    if path.is_empty() {
        return None;
    }
    let rel = Path::new(path);
    if rel.is_absolute() || rel.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return None;
    }
    let root_canon = std::fs::canonicalize(root).ok()?;
    let candidate = std::fs::canonicalize(root_canon.join(rel)).ok()?;
    if !candidate.starts_with(&root_canon) {
        return None;
    }
    std::fs::read(&candidate).ok()
}

fn verified_bytes(root: &Path, source: &linchpin_graph::Source) -> Option<Vec<u8>> {
    if source.kind != linchpin_graph::SourceKind::Email {
        return None;
    }
    let bytes = contained_bytes(root, &source.path)?;
    if sha256_hex(&bytes) != source.content_hash {
        return None;
    }
    Some(bytes)
}

fn contains_ci(haystack: &str, needle: &str) -> bool {
    !needle.trim().is_empty() && haystack.to_lowercase().contains(&needle.to_lowercase())
}

/// Check one mention against verified bytes. Returns `Some(span)` when the
/// mention's own text is genuinely present at the cited locator, else `None`.
fn cited_span(bytes: &[u8], mention: &linchpin_graph::Mention) -> Option<String> {
    match &mention.locator {
        linchpin_graph::Locator::Header { name } => {
            let message = mail_parser::MessageParser::default().parse(bytes)?;
            let mut matches = message.headers_raw().filter(|(n, _)| n.eq_ignore_ascii_case(name));
            let value = matches.next()?.1.split_whitespace().collect::<Vec<_>>().join(" ");
            if matches.next().is_some() {
                return None;
            }
            if ["From", "To", "Cc", "Bcc"].iter().any(|header| name.eq_ignore_ascii_case(header)) {
                let matches_address =
                    message.header_values(name.as_str()).filter_map(|value| value.as_address()).flat_map(|addresses| addresses.iter()).any(
                        |address| {
                            let text = mention.text.trim();
                            if text.contains('@') {
                                address.address.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(text))
                            } else {
                                address.name.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(text))
                            }
                        },
                    );
                if !matches_address {
                    return None;
                }
            }
            if mention.text.trim().is_empty() || !contains_ci(&value, mention.text.trim()) {
                return None;
            }
            Some(value)
        }
        linchpin_graph::Locator::MimePart { path } => {
            if path.is_empty() {
                return None;
            }
            let att = linchpin_graph::email::attachments(bytes).into_iter().find(|a| &a.part == path)?;
            let name = att.name?;
            if mention.text != name {
                return None;
            }
            Some(name)
        }
        linchpin_graph::Locator::MimeText { path, start, end } => {
            let text = linchpin_graph::email::mime_text_span(bytes, path, *start, *end).ok()?;
            (text == mention.text).then_some(text)
        }
        // Page/Lines/Cell spans are not verified in this stage.
        _ => None,
    }
}

fn assess_evidence(graph: &Graph, mentions: &[linchpin_graph::Mention], needle: &str, root: Option<&Path>) -> Evidence {
    if needle.trim().is_empty() {
        return Evidence::Unverified;
    }
    let Some(root) = root else { return Evidence::Unverified };
    let mut saw_genuine = false;
    for mention in mentions {
        let Some(source) = graph.sources().get(&mention.source) else { continue };
        let Some(bytes) = verified_bytes(root, source) else { continue };
        let Some(span) = cited_span(&bytes, mention) else { continue };
        saw_genuine = true;
        if contains_ci(&span, needle) && contains_ci(&mention.text, needle) {
            return Evidence::Supported;
        }
    }
    if saw_genuine { Evidence::Unsupported } else { Evidence::Unverified }
}

/// Diagnostic counts for explicitly selected body-event predictions.
/// This report cannot qualify a model or establish semantic support.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BodyReport {
    pub gold_events: usize,
    pub dated_gold_events: usize,
    pub unresolved_gold_events: usize,
    pub unverified_gold_events: usize,
    pub predicted_events: usize,
    pub matched_events: usize,
    pub supported_events: usize,
    pub unsupported_events: usize,
    pub unverified_events: usize,
    pub unmatched_events: usize,
    /// Relative gold dates whose anchor chains are not independently verified.
    pub unverified_relative_gold_events: usize,
    /// Selected relative predictions whose anchor chains are not verified.
    pub unverified_relative_predictions: usize,
    pub date_correct: usize,
    pub date_accuracy: Option<f64>,
}

fn body_gold_quote_verified(fact: &GoldBodyFact, root: Option<&Path>) -> bool {
    let Some(span) = &fact.source_span else { return false };
    let Some(bytes) = root.and_then(|root| contained_bytes(root, &span.email)) else { return false };
    span.sha256.as_deref().is_some_and(|hash| hash == sha256_hex(&bytes))
        && !fact.evidence.trim().is_empty()
        && linchpin_graph::email::mime_text_span(&bytes, &span.mime_part, span.start, span.end).is_ok_and(|text| text == fact.evidence)
}

/// One candidate prediction for a gold body fact: prediction index, quality
/// rank (higher is better), evidence outcome, and date correctness.
type BodyCandidate = (usize, u8, Evidence, bool);

struct FlowEdge {
    to: usize,
    rev: usize,
    cap: usize,
    cost: i64,
}

/// Maximum-cardinality, then maximum-quality, one-to-one assignment of gold
/// body facts to predictions, via successive shortest augmenting paths
/// (min-cost max-flow). Each match costs `-(BIG + rank)` where `BIG` exceeds
/// any possible total quality difference, so augmenting until no path
/// remains first maximises matches, then quality. Polynomial: at most
/// `min(facts, predictions)` augmentations, each a Bellman-Ford scan of up
/// to `facts + predictions + 2` rounds over all `O(facts + predictions +
/// candidate_edges)` edges, i.e. `O(min(facts, predictions) *
/// (facts + predictions) * (facts + predictions + candidate_edges))`
/// worst-case. No size fallback. Edges are scanned in fixed order and only
/// strictly-improving relaxations replace a predecessor, so ties resolve
/// deterministically.
fn optimal_body_assignment(candidates: &[Vec<BodyCandidate>], prediction_count: usize) -> Vec<Option<BodyCandidate>> {
    let (f, p) = (candidates.len(), prediction_count);
    if f == 0 || p == 0 {
        return vec![None; f];
    }
    let (source, sink) = (0, 1 + f + p);
    let mut graph: Vec<Vec<FlowEdge>> = (0..=sink).map(|_| Vec::new()).collect();
    let add = |graph: &mut Vec<Vec<FlowEdge>>, from: usize, to: usize, cost: i64| {
        let (f_idx, t_idx) = (graph[from].len(), graph[to].len());
        graph[from].push(FlowEdge { to, rev: t_idx, cap: 1, cost });
        graph[to].push(FlowEdge { to: from, rev: f_idx, cap: 0, cost: -cost });
    };
    for fi in 0..f {
        add(&mut graph, source, 1 + fi, 0);
    }
    for pi in 0..p {
        add(&mut graph, 1 + f + pi, sink, 0);
    }
    // Record fact->prediction edge positions to recover the assignment.
    let mut fact_edges: Vec<Vec<(usize, usize)>> = vec![Vec::new(); f]; // (edge idx, prediction idx)
    let big = 4 * f as i64 + 1; // > max total rank difference (each rank <= 4)
    for (fi, opts) in candidates.iter().enumerate() {
        for &(pi, rank, _, _) in opts {
            fact_edges[fi].push((graph[1 + fi].len(), pi));
            add(&mut graph, 1 + fi, 1 + f + pi, -(big + i64::from(rank)));
        }
    }
    let mut dist = vec![i64::MAX; sink + 1];
    let mut prev: Vec<Option<(usize, usize)>> = vec![None; sink + 1];
    loop {
        dist.fill(i64::MAX);
        prev.fill(None);
        dist[source] = 0;
        for _ in 0..=sink {
            let mut changed = false;
            for u in 0..=sink {
                if dist[u] == i64::MAX {
                    continue;
                }
                for (ei, e) in graph[u].iter().enumerate() {
                    if e.cap > 0 && dist[u] + e.cost < dist[e.to] {
                        dist[e.to] = dist[u] + e.cost;
                        prev[e.to] = Some((u, ei));
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        if dist[sink] == i64::MAX {
            break;
        }
        let mut v = sink;
        while v != source {
            let (u, ei) = prev[v].unwrap();
            let rev = graph[u][ei].rev;
            graph[u][ei].cap -= 1;
            graph[v][rev].cap += 1;
            v = u;
        }
    }
    candidates
        .iter()
        .enumerate()
        .map(|(fi, opts)| {
            fact_edges[fi].iter().find(|&&(ei, _)| graph[1 + fi][ei].cap == 0).and_then(|&(_, pi)| opts.iter().copied().find(|&(p, ..)| p == pi))
        })
        .collect()
}

/// Score selected events against body gold by exact label and one-to-one match.
/// The independent matter root must remain unchanged throughout the run.
/// Quote and date agreement do not verify participants or semantic truth.
pub fn score_body_events(gold: &Gold, graph: &Graph, event_ids: &[Id], root: Option<&Path>) -> Result<BodyReport, String> {
    let candidates: Vec<linchpin_graph::Event> =
        event_ids.iter().map(|id| graph.events().get(id).cloned().ok_or_else(|| "unknown body event id".to_owned())).collect::<Result<_, _>>()?;
    score_body_predictions(gold, graph, &candidates, root, false)
}

/// Score raw event candidate occurrences before graph deduplication.
/// Each candidate must have a distinct ID, even when all other fields match.
/// The graph supplies sources and anchors; this function does not insert facts.
pub fn score_body_candidates(gold: &Gold, graph: &Graph, candidates: &[linchpin_graph::Event], root: Option<&Path>) -> Result<BodyReport, String> {
    score_body_predictions(gold, graph, candidates, root, true)
}

fn score_body_predictions(
    gold: &Gold,
    graph: &Graph,
    candidates: &[linchpin_graph::Event],
    root: Option<&Path>,
    raw_candidates: bool,
) -> Result<BodyReport, String> {
    let mut unique = std::collections::HashSet::new();
    let mut predictions = Vec::with_capacity(candidates.len());
    for candidate in candidates {
        if candidate.id.0.trim().is_empty() || !unique.insert(&candidate.id) {
            return Err("duplicate body event id".into());
        }
        if raw_candidates && graph.events().contains_key(&candidate.id) {
            return Err("body candidate id collides with graph event".into());
        }
        if candidate.mentions.iter().any(|mention| !graph.sources().contains_key(&mention.source)) {
            return Err("unknown body candidate source".into());
        }
        if let linchpin_graph::When::Relative { anchor, .. } = &candidate.when
            && !graph.events().contains_key(anchor)
        {
            return Err("unknown body candidate anchor".into());
        }
        predictions.push(candidate);
    }
    predictions.sort_by(|a, b| a.id.cmp(&b.id));
    let (dates, _) = resolve_gold_body_facts(gold);
    let mut report = BodyReport {
        gold_events: gold.body_facts.len(),
        dated_gold_events: 0,
        unresolved_gold_events: 0,
        unverified_gold_events: 0,
        predicted_events: predictions.len(),
        matched_events: 0,
        supported_events: 0,
        unsupported_events: 0,
        unverified_events: 0,
        unmatched_events: 0,
        unverified_relative_gold_events: 0,
        unverified_relative_predictions: predictions.iter().filter(|event| matches!(event.when, linchpin_graph::When::Relative { .. })).count(),
        date_correct: 0,
        date_accuracy: None,
    };
    // Collect candidates per fact first, then assign globally: an early fact
    // must not greedily take a prediction a later fact needs exclusively.
    let mut candidates: Vec<Vec<BodyCandidate>> = Vec::with_capacity(gold.body_facts.len());
    for fact in &gold.body_facts {
        let verified_gold = body_gold_quote_verified(fact, root);
        if !verified_gold {
            report.unverified_gold_events += 1;
        }
        let Some(date) = dates.get(&fact.label) else {
            report.unresolved_gold_events += 1;
            candidates.push(Vec::new());
            continue;
        };
        report.dated_gold_events += 1;
        if fact.relative.is_some() {
            report.unverified_relative_gold_events += 1;
        }
        if !verified_gold {
            candidates.push(Vec::new());
            continue;
        }
        candidates.push(
            predictions
                .iter()
                .enumerate()
                .filter(|(_, event)| event.label == fact.label)
                .map(|(i, event)| {
                    let evidence = assess_evidence(graph, &event.mentions, &fact.evidence, root);
                    let correct_date = graph.resolve(&event.when) == Some(*date);
                    let relative_date = fact.relative.is_some() || matches!(event.when, linchpin_graph::When::Relative { .. });
                    let rank = match evidence {
                        Evidence::Supported if correct_date && !relative_date => 4,
                        Evidence::Supported if !relative_date => 3,
                        Evidence::Supported => 2,
                        Evidence::Unsupported => 1,
                        Evidence::Unverified => 0,
                    };
                    (i, rank, evidence, correct_date)
                })
                .collect(),
        );
    }
    let assignment = optimal_body_assignment(&candidates, predictions.len());
    let mut used = vec![false; predictions.len()];
    for (fact, chosen) in gold.body_facts.iter().zip(assignment) {
        if let Some((i, _, evidence, correct_date)) = chosen {
            used[i] = true;
            report.matched_events += 1;
            match evidence {
                Evidence::Supported => {
                    report.supported_events += 1;
                    if fact.relative.is_none() && !matches!(predictions[i].when, linchpin_graph::When::Relative { .. }) {
                        report.date_correct += usize::from(correct_date);
                    }
                }
                Evidence::Unsupported => report.unsupported_events += 1,
                Evidence::Unverified => report.unverified_events += 1,
            }
        }
    }
    report.unmatched_events = used.iter().filter(|used| !**used).count();
    let denominator = report.dated_gold_events.max(report.predicted_events);
    if denominator > 0
        && report.unverified_gold_events == 0
        && report.unresolved_gold_events == 0
        && report.unverified_relative_gold_events == 0
        && report.unverified_relative_predictions == 0
        && report.unverified_events == 0
    {
        report.date_accuracy = Some(report.date_correct as f64 / denominator as f64);
    }
    Ok(report)
}

/// Nearest-rank p95 in milliseconds. Empty input gives 0.
pub fn p95_ms(durations: &[Duration]) -> f64 {
    if durations.is_empty() {
        return 0.0;
    }
    let mut sorted: Vec<f64> = durations.iter().map(|d| d.as_secs_f64() * 1000.0).collect();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let rank = ((95.0 / 100.0 * sorted.len() as f64).ceil() as usize).max(1).min(sorted.len());
    sorted[rank - 1]
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Report {
    pub matter: String,
    pub entity_f1: f64,
    pub relation_f1: f64,
    pub event_date_accuracy: f64,
    pub event_participant_accuracy: f64,
    pub unsupported_rate: f64,
    pub abstention_rate: f64,
    pub abstention_recall: f64,
    pub p95_ms: f64,
    pub pending_body_facts: usize,
    pub pending_body_abstentions: usize,
    /// Unmatched predictions and matched facts whose evidence cannot be verified.
    pub unassessed_facts: usize,
    /// Whether this run independently verified source spans and can qualify the feature.
    /// The deterministic baseline does not verify body spans or network isolation.
    pub gate_applicable: bool,
    pub counts: Counts,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Counts {
    pub gold_entities: usize,
    pub predicted_entities: usize,
    pub gold_relations: usize,
    pub predicted_relations: usize,
    pub gold_events: usize,
    pub predicted_events: usize,
    pub abstentions: usize,
    pub unsupported_facts: usize,
    /// Matched facts whose source evidence could be checked.
    pub assessed_facts: usize,
    /// Unmatched predictions and matched facts with unverified evidence.
    /// Excluded from `unsupported_rate` and blocks qualification.
    pub unassessed_facts: usize,
    /// Matched facts whose mentions could not be verified against source bytes.
    pub unverified_facts: usize,
}

impl Report {
    /// Plan §7 gates. Only meaningful when [`Report::gate_applicable`]
    /// (no pending body facts); callers must not claim a pass otherwise.
    pub fn meets_gates(&self) -> bool {
        self.gate_applicable
            && self.unassessed_facts == 0
            && self.counts.unverified_facts == 0
            && self.counts.assessed_facts > 0
            && self.entity_f1 >= ENTITY_F1_GATE
            && self.event_date_accuracy >= EVENT_DATE_ACCURACY_GATE
            && self.unsupported_rate < UNSUPPORTED_RATE_GATE
            && self.p95_ms <= P95_GATE_MS
    }
}

/// `(date_correct, participants_correct, matched, assignment)`.
type Completion = (usize, usize, usize, Vec<Option<usize>>);

/// Best completion from prediction `pi` onward, given `used` gold mask.
/// Returns `(date_correct, participants_correct, matched, assignment)` for
/// the remaining predictions. Ties keep the lexicographically smallest
/// assignment (earliest gold index first), so results are deterministic.
fn best_completion(date_ok: &[Vec<bool>], part_ok: &[Vec<bool>], pi: usize, used: u32, memo: &mut HashMap<(usize, u32), Completion>) -> Completion {
    if pi == date_ok.len() {
        return (0, 0, 0, Vec::new());
    }
    if let Some(hit) = memo.get(&(pi, used)) {
        return hit.clone();
    }
    let mut best = {
        let (d, p, m, rest) = best_completion(date_ok, part_ok, pi + 1, used, memo);
        (d, p, m, std::iter::once(None).chain(rest).collect::<Vec<_>>())
    };
    for gj in 0..date_ok[pi].len() {
        if used & (1 << gj) != 0 {
            continue;
        }
        let (d, p, m, rest) = best_completion(date_ok, part_ok, pi + 1, used | (1 << gj), memo);
        let cand =
            (d + usize::from(date_ok[pi][gj]), p + usize::from(part_ok[pi][gj]), m + 1, std::iter::once(Some(gj)).chain(rest).collect::<Vec<_>>());
        if is_better(&cand, &best) {
            best = cand;
        }
    }
    memo.insert((pi, used), best.clone());
    best
}

fn is_better(a: &Completion, b: &Completion) -> bool {
    if (a.0, a.1, a.2) != (b.0, b.1, b.2) {
        return (a.0, a.1, a.2) > (b.0, b.1, b.2);
    }
    let key = |v: &Vec<Option<usize>>| v.iter().map(|x| x.unwrap_or(usize::MAX)).collect::<Vec<_>>();
    key(&a.3) < key(&b.3)
}

/// Globally optimal one-to-one assignment within each label: maximise
/// date-correct first, then participant-correct, then matched count.
/// `preds`/`golds` are `(label, day, participant_names)` triples. Returns,
/// per prediction in input order, the gold index or `None` if unmatched.
/// Labels never mix, so a prediction cannot consume another label's gold.
fn optimal_event_assignment(preds: &[(String, Option<NaiveDate>, Vec<String>)], golds: &[(String, NaiveDate, Vec<String>)]) -> Vec<Option<usize>> {
    let mut result: Vec<Option<usize>> = vec![None; preds.len()];
    let mut by_label: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, p) in preds.iter().enumerate() {
        by_label.entry(p.0.as_str()).or_default().push(i);
    }
    for (label, pred_idx) in by_label {
        let gold_idx: Vec<usize> = golds.iter().enumerate().filter(|(_, g)| g.0 == label).map(|(i, _)| i).collect();
        if gold_idx.is_empty() {
            continue;
        }
        if gold_idx.len() > 22 {
            // Degenerate size: deterministic greedy fallback (exact DP is
            // exponential in gold count); corpus labels are far smaller.
            let mut used = vec![false; gold_idx.len()];
            for &pi in &pred_idx {
                let mut best: Option<(usize, bool, bool)> = None;
                for (pos, &gi) in gold_idx.iter().enumerate() {
                    if used[pos] {
                        continue;
                    }
                    let cand = (pos, Some(golds[gi].1) == preds[pi].1, golds[gi].2 == preds[pi].2);
                    if best.is_none_or(|b| (cand.1, cand.2) > (b.1, b.2)) {
                        best = Some(cand);
                    }
                }
                if let Some((pos, _, _)) = best {
                    used[pos] = true;
                    result[pi] = Some(gold_idx[pos]);
                }
            }
            continue;
        }
        let date_ok: Vec<Vec<bool>> = pred_idx.iter().map(|&pi| gold_idx.iter().map(|&gi| Some(golds[gi].1) == preds[pi].1).collect()).collect();
        let part_ok: Vec<Vec<bool>> = pred_idx.iter().map(|&pi| gold_idx.iter().map(|&gi| golds[gi].2 == preds[pi].2).collect()).collect();
        let mut memo = HashMap::new();
        let (_, _, _, assignment) = best_completion(&date_ok, &part_ok, 0, 0, &mut memo);
        for (pos, &pi) in pred_idx.iter().enumerate() {
            result[pi] = assignment[pos].map(|local| gold_idx[local]);
        }
    }
    result
}

/// Score a candidate graph against gold. `latencies` are the per-email
/// ingest durations measured by [`build_matter`] (or by a future model
/// pipeline, which should measure the same unit).
/// Score without source bytes: matched facts cannot be evidence-verified,
/// so they count as unassessed (never supported). Prefer [`score_with_root`].
pub fn score(gold: &Gold, graph: &Graph, latencies: &[Duration]) -> Report {
    score_with_root(gold, graph, latencies, None)
}

/// Score against gold, verifying every matched fact's mentions against the
/// actual source bytes under `root` (path-contained, SHA-256 checked).
/// `root` is the matter directory whose `.eml` files the graph cites.
pub fn score_with_root(gold: &Gold, graph: &Graph, latencies: &[Duration], root: Option<&Path>) -> Report {
    let key_of = |id: &Id| -> Option<String> {
        if let Some(entity) = graph.entities().get(id) {
            Some(entity.name.clone())
        } else if let Some(event) = graph.events().get(id) {
            Some(format!("event:{}", event.label))
        } else {
            graph.sources().get(id).map(|s| format!("source:{}", file_name(Path::new(&s.path))))
        }
    };
    // Entities sharing a type:name are occurrence-ambiguous (duplicate
    // attachment names): disambiguate by the parent source of the first
    // mention, so swapped `attached_to` targets cannot score as correct.
    let mut name_counts: HashMap<String, usize> = HashMap::new();
    for e in graph.entities().values() {
        *name_counts.entry(format!("{}:{}", e.type_name, e.name)).or_default() += 1;
    }
    let mut source_basename_counts: HashMap<String, usize> = HashMap::new();
    for s in graph.sources().values() {
        *source_basename_counts.entry(file_name(Path::new(&s.path))).or_default() += 1;
    }
    // Full-path occurrence identity for either endpoint: duplicate
    // `type:name` entities disambiguate by first-mention source path;
    // sources disambiguate by their own full path when a basename
    // collides. Returns `None` when the endpoint is unambiguous.
    let occurrence_of_id = |id: &Id| -> Option<String> {
        if let Some(entity) = graph.entities().get(id) {
            if name_counts.get(&format!("{}:{}", entity.type_name, entity.name)).copied().unwrap_or(0) < 2 {
                return None;
            }
            return entity.mentions.first().and_then(|m| graph.sources().get(&m.source)).map(|s| s.path.clone());
        }
        let s = graph.sources().get(id)?;
        if source_basename_counts.get(&file_name(Path::new(&s.path))).copied().unwrap_or(0) >= 2 { Some(s.path.clone()) } else { None }
    };
    let pred_relation_key = |r: &linchpin_graph::Relation| -> Option<String> {
        let mut key = format!("{}|{}|{}", key_of(&r.subject)?, r.predicate, key_of(&r.object)?);
        if let Some(occ) = occurrence_of_id(&r.subject) {
            key.push_str(&format!("|occ:{occ}"));
        }
        if let Some(occ) = occurrence_of_id(&r.object) {
            key.push_str(&format!("|obj_occ:{occ}"));
        }
        Some(key)
    };
    let gold_relation_key = |r: &GoldRelation| -> String {
        let mut key = format!("{}|{}|{}", r.subject, r.predicate, r.object);
        if let Some(occ) = &r.subject_occurrence {
            key.push_str(&format!("|occ:{occ}"));
        }
        if let Some(occ) = &r.object_occurrence {
            key.push_str(&format!("|obj_occ:{occ}"));
        }
        key
    };
    let predicted_entity_keys: Vec<String> = graph.entities().values().map(|e| format!("{}:{}", e.type_name, e.name)).collect();
    let gold_entity_keys: Vec<String> = gold.entities.iter().map(|e| format!("{}:{}", e.r#type, e.key)).collect();
    let predicted_relation_keys: Vec<String> = graph.relations().values().filter_map(pred_relation_key).collect();
    let gold_relation_keys: Vec<String> = gold.relations.iter().map(gold_relation_key).collect();

    // One-to-one matching for evidence assessment: each predicted fact
    // consumes at most one gold fact. Matched facts are assessed exactly
    // once for support; unmatched predictions are unassessed and are
    // reported separately, never counted as supported or unsupported.
    let mut unsupported = 0usize;
    let mut unverified = 0usize;
    let mut assessed = 0usize;
    let mut unassessed = 0usize;
    let mut used_entities = vec![false; gold.entities.len()];
    for entity in graph.entities().values() {
        let key = format!("{}:{}", entity.type_name, entity.name);
        // Find first unused gold entry with this key.
        let idx = gold.entities.iter().enumerate().find(|(i, g)| !used_entities[*i] && format!("{}:{}", g.r#type, g.key) == key).map(|(i, _)| i);
        match idx {
            Some(i) => {
                used_entities[i] = true;
                match assess_evidence(graph, &entity.mentions, &gold.entities[i].evidence, root) {
                    Evidence::Supported => assessed += 1,
                    Evidence::Unsupported => {
                        assessed += 1;
                        unsupported += 1;
                    }
                    Evidence::Unverified => {
                        unassessed += 1;
                        unverified += 1;
                    }
                }
            }
            None => unassessed += 1,
        }
    }
    let mut used_relations = vec![false; gold.relations.len()];
    for relation in graph.relations().values() {
        let Some(key) = pred_relation_key(relation) else {
            unassessed += 1;
            continue;
        };
        let idx = gold.relations.iter().enumerate().find(|(i, g)| !used_relations[*i] && gold_relation_key(g) == key).map(|(i, _)| i);
        match idx {
            Some(i) => {
                used_relations[i] = true;
                match assess_evidence(graph, &relation.mentions, &gold.relations[i].evidence, root) {
                    Evidence::Supported => assessed += 1,
                    Evidence::Unsupported => {
                        assessed += 1;
                        unsupported += 1;
                    }
                    Evidence::Unverified => {
                        unassessed += 1;
                        unverified += 1;
                    }
                }
            }
            None => unassessed += 1,
        }
    }
    // Events match one-to-one, globally optimal within each label:
    // date-correct first, then participant-correct. A greedy pass would
    // let an early ambiguous prediction steal the gold an exact later
    // prediction needs. Predictions are sorted deterministically (date,
    // participant names, id) so the optimum and its tie-breaks do not
    // depend on map iteration. Matched events are then assessed for
    // evidence exactly as before; a label-matched event with a wrong
    // date is assessed and simply incorrect on date.
    let mut pred_events: Vec<(&linchpin_graph::Event, Option<NaiveDate>, Vec<String>)> = graph
        .events()
        .values()
        .map(|event| {
            let mut names: Vec<String> = event.participants.iter().filter_map(|id| graph.entities().get(id).map(|e| e.name.clone())).collect();
            names.sort();
            names.dedup();
            (event, graph.resolve(&event.when), names)
        })
        .collect();
    pred_events.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.2.cmp(&b.2)).then_with(|| a.0.id.0.cmp(&b.0.id.0)));
    let gold_triples: Vec<(String, NaiveDate, Vec<String>)> = gold
        .events
        .iter()
        .map(|g| {
            let mut names = g.participants.clone();
            names.sort();
            names.dedup();
            (g.label.clone(), g.date, names)
        })
        .collect();
    let pred_triples: Vec<(String, Option<NaiveDate>, Vec<String>)> =
        pred_events.iter().map(|(e, day, names)| (e.label.clone(), *day, names.clone())).collect();
    let assignment = optimal_event_assignment(&pred_triples, &gold_triples);
    let mut date_correct = 0usize;
    let mut participants_correct = 0usize;
    for ((event, day, names), matched) in pred_events.iter().zip(assignment) {
        match matched {
            Some(i) => {
                match assess_evidence(graph, &event.mentions, &gold.events[i].evidence, root) {
                    Evidence::Supported => assessed += 1,
                    Evidence::Unsupported => {
                        assessed += 1;
                        unsupported += 1;
                    }
                    Evidence::Unverified => {
                        unassessed += 1;
                        unverified += 1;
                    }
                }
                if Some(gold.events[i].date) == *day {
                    date_correct += 1;
                }
                if names == &gold_triples[i].2 {
                    participants_correct += 1;
                }
            }
            None => unassessed += 1,
        }
    }
    let predicted_total = graph.entities().len() + graph.relations().len() + graph.events().len();
    let event_denominator = gold.events.len().max(graph.events().len());
    let abstention_recall = if gold.abstentions.is_empty() {
        1.0
    } else {
        let hit = gold.abstentions.iter().filter(|g| graph.abstentions().iter().any(|a| a.reason.label() == g.reason && a.what == g.what)).count();
        hit as f64 / gold.abstentions.len() as f64
    };

    Report {
        matter: gold.matter.clone(),
        entity_f1: f1(predicted_entity_keys.len(), gold_entity_keys.len(), match_count(&predicted_entity_keys, &gold_entity_keys)),
        relation_f1: f1(predicted_relation_keys.len(), gold_relation_keys.len(), match_count(&predicted_relation_keys, &gold_relation_keys)),
        event_date_accuracy: if event_denominator == 0 { 1.0 } else { date_correct as f64 / event_denominator as f64 },
        event_participant_accuracy: if event_denominator == 0 { 1.0 } else { participants_correct as f64 / event_denominator as f64 },
        // Unsupported over assessed (matched) facts only: unassessed
        // predictions cannot dilute the rate.
        unsupported_rate: if assessed == 0 { 0.0 } else { unsupported as f64 / assessed as f64 },
        abstention_rate: if predicted_total + graph.abstentions().len() == 0 {
            0.0
        } else {
            graph.abstentions().len() as f64 / (predicted_total + graph.abstentions().len()) as f64
        },
        abstention_recall,
        p95_ms: p95_ms(latencies),
        pending_body_facts: gold.body_facts.len(),
        pending_body_abstentions: gold.body_abstentions.len(),
        unassessed_facts: unassessed,
        gate_applicable: false,
        counts: Counts {
            gold_entities: gold.entities.len(),
            predicted_entities: graph.entities().len(),
            gold_relations: gold.relations.len(),
            predicted_relations: graph.relations().len(),
            gold_events: gold.events.len(),
            predicted_events: graph.events().len(),
            abstentions: graph.abstentions().len(),
            unsupported_facts: unsupported,
            assessed_facts: assessed,
            unassessed_facts: unassessed,
            unverified_facts: unverified,
        },
    }
}

/// Score every matter in a corpus with the deterministic builder.
pub fn score_corpus(corpus_dir: &Path) -> Result<Vec<Report>, String> {
    let mut reports = Vec::new();
    for (dir, gold) in load_corpus(corpus_dir)? {
        let (graph, latencies) = build_matter(&dir)?;
        reports.push(score_with_root(&gold, &graph, &latencies, Some(&dir)));
    }
    Ok(reports)
}

/// Macro-average of the per-matter reports (small corpus: no weighting by
/// size, so a small matter counts as much as a large one).
pub fn aggregate(reports: &[Report]) -> HashMap<String, f64> {
    let mut sums: HashMap<String, f64> = HashMap::new();
    let mut add = |key: &str, value: f64| {
        *sums.entry(key.to_owned()).or_insert(0.0) += value;
    };
    for r in reports {
        add("entity_f1", r.entity_f1);
        add("relation_f1", r.relation_f1);
        add("event_date_accuracy", r.event_date_accuracy);
        add("event_participant_accuracy", r.event_participant_accuracy);
        add("unsupported_rate", r.unsupported_rate);
        add("abstention_rate", r.abstention_rate);
        add("abstention_recall", r.abstention_recall);
        add("unassessed_facts", r.unassessed_facts as f64);
        add("p95_ms", r.p95_ms);
    }
    let n = reports.len().max(1) as f64;
    sums.iter_mut().for_each(|(_, v)| *v /= n);
    sums
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_assignment_keeps_shared_prediction_for_exclusive_fact() {
        // Fact 1 can use either prediction (shared evidence); fact 2 can use
        // only prediction 0. A fact-order greedy pass takes prediction 0 for
        // fact 1 and loses fact 2; the optimum matches both.
        let candidates = vec![vec![(0, 4, Evidence::Supported, true), (1, 3, Evidence::Supported, false)], vec![(0, 4, Evidence::Supported, true)]];
        let assignment = optimal_body_assignment(&candidates, 2);
        assert_eq!(assignment.iter().filter(|a| a.is_some()).count(), 2);
        assert_eq!(assignment[0].map(|(pi, ..)| pi), Some(1));
        assert_eq!(assignment[1].map(|(pi, ..)| pi), Some(0));
        // Quality is secondary: a single high-rank match beats two low ones
        // only when cardinality ties; here cardinality wins first.
        let candidates = vec![vec![(0, 4, Evidence::Supported, true)], vec![(0, 0, Evidence::Unverified, false)]];
        let assignment = optimal_body_assignment(&candidates, 1);
        assert_eq!(assignment[0].map(|(pi, ..)| pi), Some(0));
        assert_eq!(assignment[1], None);
    }

    #[test]
    fn body_assignment_cardinality_outranks_quality() {
        // Two low-quality matches (total rank 0) beat one rank-4 match.
        let candidates =
            vec![vec![(0, 4, Evidence::Supported, true), (1, 0, Evidence::Unverified, false)], vec![(0, 0, Evidence::Unverified, false)]];
        let assignment = optimal_body_assignment(&candidates, 2);
        assert_eq!(assignment[0].map(|(pi, ..)| pi), Some(1));
        assert_eq!(assignment[1].map(|(pi, ..)| pi), Some(0));
    }

    #[test]
    fn body_assignment_ties_are_deterministic() {
        let candidates = vec![vec![(0, 2, Evidence::Supported, false), (1, 2, Evidence::Supported, false)]];
        let first = optimal_body_assignment(&candidates, 2);
        assert_eq!(first[0].map(|(pi, ..)| pi), Some(0));
        assert_eq!(optimal_body_assignment(&candidates, 2), first);
    }

    #[test]
    fn body_assignment_reroutes_to_maximize_total_quality_at_equal_cardinality() {
        // Both assignments match 2 facts. Greedy/first-augmentation picks
        // fact 0 -> prediction 0 (rank 4) and forces fact 1 -> prediction 1
        // (rank 0), total 4. The optimum reroutes fact 0 -> prediction 1
        // (rank 3) and fact 1 -> prediction 0 (rank 4), total 7.
        let candidates = vec![
            vec![(0, 4, Evidence::Supported, true), (1, 3, Evidence::Supported, false)],
            vec![(0, 4, Evidence::Supported, true), (1, 0, Evidence::Unverified, false)],
        ];
        let assignment = optimal_body_assignment(&candidates, 2);
        assert_eq!(assignment[0].map(|(_, rank, ..)| rank), Some(3));
        assert_eq!(assignment[1].map(|(_, rank, ..)| rank), Some(4));
        assert_eq!(assignment[0].map(|(pi, ..)| pi), Some(1));
        assert_eq!(assignment[1].map(|(pi, ..)| pi), Some(0));
    }

    #[test]
    fn body_assignment_has_no_prediction_count_limit() {
        let candidates: Vec<Vec<BodyCandidate>> = (0..70).map(|i| vec![(i, 1, Evidence::Unsupported, false)]).collect();
        let assignment = optimal_body_assignment(&candidates, 70);
        assert!(assignment.iter().enumerate().all(|(i, a)| a.map(|(pi, ..)| pi) == Some(i)));
    }
}
