//! Synthetic-only corpus model smoke run. No caller-supplied content or paths.

use std::collections::HashSet;
use std::net::SocketAddr;
use std::path::Path;
use std::time::{Duration, Instant};

use linchpin_graph::email::{MimeTextError, mime_text_part};
use linchpin_graph::{Added, Graph, Id, Locator, Mention, Provenance, Source, SourceKind, When};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::spike::extract_bundled_text;
use crate::{BodyReport, Gold, p95_ms, score_body_events};

struct Email {
    name: &'static str,
    bytes: &'static [u8],
}
struct Matter {
    name: &'static str,
    gold: &'static str,
    emails: &'static [Email],
}
macro_rules! matter {
    ($name:literal, [$($email:literal),+ $(,)?]) => {
        Matter {
            name: $name,
            gold: include_str!(concat!("../fixtures/corpus/", $name, "/gold.json")),
            emails: &[$(Email {
                name: $email,
                bytes: include_bytes!(concat!("../fixtures/corpus/", $name, "/", $email)),
            }),+],
        }
    };
}

// Only these reviewed synthetic fixtures can become model input.
const MATTERS: &[Matter] = &[
    matter!("matter-01-spa", ["1-root.eml", "2-reply.eml"]),
    matter!("matter-02-cc-alias", ["1-root.eml", "2-reply.eml"]),
    matter!("matter-03-dates", ["1-nodate.eml", "2-bad-date.eml", "3-good.eml"]),
    matter!("matter-04-no-anchor", ["1-root.eml", "2-reply.eml"]),
    matter!("matter-05-hearing", ["1-root.eml", "2-reply.eml"]),
    matter!("matter-06-insurance", ["1-root.eml", "2-reply.eml"]),
    matter!("matter-07-lease", ["1-root.eml", "2-reply.eml"]),
    matter!("matter-08-settlement", ["1-root.eml", "2-reply.eml"]),
    matter!("matter-09-audit", ["1-root.eml", "2-reply.eml"]),
    matter!("matter-10-renewal", ["1-root.eml", "2-reply.eml"]),
];

#[derive(Debug, Serialize)]
pub struct PartIssue {
    pub email: &'static str,
    pub mime_part: Option<Vec<usize>>,
    pub reason: &'static str,
}

#[derive(Debug, Serialize)]
pub struct MatterResult {
    pub matter: &'static str,
    pub emails: usize,
    /// Leaves enumerated from successfully parsed MIME trees only.
    pub enumerated_leaf_parts: usize,
    pub attempted_parts: usize,
    pub completed_parts: usize,
    pub empty_parts: usize,
    pub unsupported_parts: usize,
    pub invalid_messages: usize,
    pub invalid_parts: usize,
    pub failed_attempts: usize,
    pub source_mismatches: usize,
    /// Raw anchored event candidates, before graph identity dedup.
    pub anchored_event_candidates: usize,
    pub anchored_non_event_candidates: usize,
    pub anchored_unknown_candidates: usize,
    pub abstentions: usize,
    pub part_issues: Vec<PartIssue>,
    pub body: BodyReport,
}

#[derive(Debug, Serialize)]
pub struct CorpusResult {
    /// Diagnostic only: this runner cannot establish the qualification gates.
    qualification: bool,
    processing_complete: bool,
    matters: Vec<MatterResult>,
    /// Attempted-part decoding and extraction, including pre-request failures.
    pub diagnostic_attempt_p95_ms: Option<f64>,
}

/// Whether all parts were processed without skipped, transport or source errors.
/// Exit 0 on this alone does not imply any metric passed: a matter may still
/// be unscored (`date_accuracy: null`) from abstentions or unscored outputs.
impl CorpusResult {
    pub fn complete(&self) -> bool {
        self.processing_complete
    }

    pub fn matters(&self) -> &[MatterResult] {
        &self.matters
    }
}

fn processing_complete(matters: &[MatterResult]) -> bool {
    matters.iter().all(|m| {
        m.completed_parts > 0
            && m.invalid_messages == 0
            && m.invalid_parts == 0
            && m.failed_attempts == 0
            && m.unsupported_parts == 0
            && m.empty_parts == 0
            && m.source_mismatches == 0
    })
}

fn leaf_paths(bytes: &[u8]) -> Result<Vec<Vec<usize>>, String> {
    let message = mail_parser::MessageParser::default().parse(bytes).ok_or("synthetic email parse failed")?;
    let mut stack = vec![(0u32, Vec::new())];
    let mut seen = HashSet::new();
    let mut leaves = Vec::new();
    while let Some((id, path)) = stack.pop() {
        if !seen.insert(id) {
            return Err("invalid synthetic MIME tree".into());
        }
        let part = message.parts.get(id as usize).ok_or("invalid synthetic MIME part")?;
        if let Some(children) = part.sub_parts() {
            if children.is_empty() {
                return Err("empty synthetic multipart".into());
            }
            for (index, child) in children.iter().enumerate().rev() {
                let mut child_path = path.clone();
                child_path.push(index);
                stack.push((*child, child_path));
            }
        } else {
            leaves.push(path);
        }
    }
    if seen.len() != message.parts.len() {
        return Err("unreachable synthetic MIME part".into());
    }
    Ok(leaves)
}

fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

fn mismatched_sources<'a>(root: &Path, matter: &'a Matter) -> HashSet<&'a str> {
    matter
        .emails
        .iter()
        .filter_map(|email| (crate::contained_bytes(root, email.name).as_deref() != Some(email.bytes)).then_some(email.name))
        .collect()
}

/// Run only the compile-time synthetic corpus against a literal loopback endpoint.
/// No caller paths, content, gold annotations, or credentials are sent to it.
pub fn run_corpus(addr: SocketAddr) -> Result<CorpusResult, String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures").join("corpus");
    run_corpus_from_root(addr, &root)
}

fn run_corpus_from_root(addr: SocketAddr, corpus_root: &Path) -> Result<CorpusResult, String> {
    if !addr.ip().is_loopback() {
        return Err("non-loopback model endpoint".into());
    }
    let mut durations: Vec<Duration> = Vec::new();
    let mut matters = Vec::with_capacity(MATTERS.len());
    for matter in MATTERS {
        let gold: Gold = serde_json::from_str(matter.gold).map_err(|_| "invalid bundled gold")?;
        if gold.matter != matter.name {
            return Err("bundled matter mismatch".into());
        }
        let mut graph = Graph::new();
        let mut event_ids: Vec<Id> = Vec::new();
        let root = corpus_root.join(matter.name);
        let mut mismatches = mismatched_sources(&root, matter);
        let mut leaf_parts = 0;
        let mut attempted_parts = 0;
        let mut completed_parts = 0;
        let mut empty_parts = 0;
        let mut unsupported_parts = 0;
        let mut invalid_messages = 0;
        let mut invalid_parts = 0;
        let mut failed_attempts = 0;
        let mut anchored_event_candidates = 0;
        let mut anchored_non_event_candidates = 0;
        let mut anchored_unknown_candidates = 0;
        let mut abstentions = 0;
        let mut part_issues = Vec::new();
        for email in matter.emails {
            let source =
                graph.add_source(Source::new(SourceKind::Email, email.name, &hash(email.bytes))).map_err(|_| "duplicate synthetic source")?;
            let paths = match leaf_paths(email.bytes) {
                Ok(paths) => paths,
                Err(_) => {
                    invalid_messages += 1;
                    part_issues.push(PartIssue { email: email.name, mime_part: None, reason: "invalid_mime_tree" });
                    continue;
                }
            };
            for path in paths {
                leaf_parts += 1;
                let started = Instant::now();
                let text = match mime_text_part(email.bytes, &path) {
                    Ok(text) if text.trim().is_empty() => {
                        empty_parts += 1;
                        part_issues.push(PartIssue { email: email.name, mime_part: Some(path.clone()), reason: "empty_text" });
                        continue;
                    }
                    Ok(text) => text,
                    Err(MimeTextError::UnsupportedEncoding) => {
                        unsupported_parts += 1;
                        part_issues.push(PartIssue { email: email.name, mime_part: Some(path.clone()), reason: "unsupported_content" });
                        continue;
                    }
                    Err(_) => {
                        invalid_parts += 1;
                        part_issues.push(PartIssue { email: email.name, mime_part: Some(path.clone()), reason: "invalid_text" });
                        continue;
                    }
                };
                attempted_parts += 1;
                let extraction = extract_bundled_text(addr, &text);
                durations.push(started.elapsed());
                let extraction = match extraction {
                    Ok(extraction) => extraction,
                    Err(_) => {
                        failed_attempts += 1;
                        part_issues.push(PartIssue { email: email.name, mime_part: Some(path.clone()), reason: "model_or_response_error" });
                        continue;
                    }
                };
                completed_parts += 1;
                anchored_unknown_candidates += extraction.unknown.len();
                abstentions += extraction.abstained.len();
                for candidate in extraction.pending {
                    if candidate.type_name != "event" {
                        anchored_non_event_candidates += 1;
                        continue;
                    }
                    let Some(date) = candidate.date else {
                        abstentions += 1;
                        continue;
                    };
                    anchored_event_candidates += 1;
                    let mention = Mention {
                        source: source.clone(),
                        locator: Locator::MimeText { path: path.clone(), start: candidate.span.0, end: candidate.span.1 },
                        text: candidate.evidence,
                        provenance: Provenance::Model,
                        confidence: None,
                    };
                    match graph.add_event(&candidate.label, When::Day { date }, Vec::new(), vec![mention]) {
                        Ok(Added::Recorded(id)) => {
                            if !event_ids.contains(&id) {
                                event_ids.push(id);
                            }
                        }
                        Ok(Added::Held(_)) => abstentions += 1,
                        Err(_) => failed_attempts += 1,
                    }
                }
            }
        }
        mismatches.extend(mismatched_sources(&root, matter));
        let mut body = score_body_events(&gold, &graph, &event_ids, Some(&root))?;
        mismatches.extend(mismatched_sources(&root, matter));
        for email in matter.emails {
            if mismatches.contains(email.name) {
                part_issues.push(PartIssue { email: email.name, mime_part: None, reason: "corpus_source_mismatch" });
            }
        }
        let source_mismatches = mismatches.len();
        if anchored_event_candidates != body.predicted_events
            || invalid_messages > 0
            || invalid_parts > 0
            || failed_attempts > 0
            || unsupported_parts > 0
            || empty_parts > 0
            || source_mismatches > 0
            || abstentions > 0
            || anchored_unknown_candidates > 0
            || anchored_non_event_candidates > 0
            || body.unmatched_events > 0
            || body.unverified_events > 0
            || body.unverified_relative_predictions > 0
        {
            body.date_accuracy = None;
        }
        matters.push(MatterResult {
            matter: matter.name,
            emails: matter.emails.len(),
            enumerated_leaf_parts: leaf_parts,
            attempted_parts,
            completed_parts,
            empty_parts,
            unsupported_parts,
            invalid_messages,
            invalid_parts,
            failed_attempts,
            source_mismatches,
            anchored_event_candidates,
            anchored_non_event_candidates,
            anchored_unknown_candidates,
            abstentions,
            part_issues,
            body,
        });
    }
    let processing_complete = processing_complete(&matters);
    let diagnostic_attempt_p95_ms = (!durations.is_empty()).then(|| p95_ms(&durations));
    Ok(CorpusResult { qualification: false, processing_complete, matters, diagnostic_attempt_p95_ms })
}

#[cfg(test)]
mod tests {
    use super::{Email, MATTERS, Matter, leaf_paths, mismatched_sources, processing_complete, run_corpus, run_corpus_from_root};
    use crate::spike::INSTRUCTION;
    use linchpin_graph::email::mime_text_part;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::Duration;

    fn bundled_texts() -> Vec<String> {
        MATTERS
            .iter()
            .flat_map(|matter| matter.emails)
            .flat_map(|email| {
                leaf_paths(email.bytes).unwrap().into_iter().filter_map(|path| {
                    let text = mime_text_part(email.bytes, &path).ok()?;
                    (!text.trim().is_empty()).then_some(text)
                })
            })
            .collect()
    }

    fn request_body(stream: &mut std::net::TcpStream) -> Vec<u8> {
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut request = Vec::new();
        let mut buffer = [0; 4096];
        loop {
            let count = stream.read(&mut buffer).unwrap();
            assert!(count > 0);
            request.extend_from_slice(&buffer[..count]);
            if let Some(end) = request.windows(4).position(|window| window == b"\r\n\r\n") {
                let header = std::str::from_utf8(&request[..end]).unwrap();
                let length: usize = header
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length").then(|| value.trim().parse().unwrap())
                    })
                    .unwrap();
                if request.len() >= end + 4 + length {
                    return request[end + 4..end + 4 + length].to_vec();
                }
            }
        }
    }

    #[derive(Clone, Copy)]
    enum Extra {
        None,
        NonEvent,
        Unknown,
        Abstention,
        Unmatched,
    }

    fn mock_run(fail_first: bool, root: Option<&std::path::Path>, extra: Extra) -> (super::CorpusResult, Vec<serde_json::Value>) {
        let count = bundled_texts().len();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let mut requests = Vec::new();
            for index in 0..count {
                let (mut stream, _) = listener.accept().unwrap();
                let payload: serde_json::Value = serde_json::from_slice(&request_body(&mut stream)).unwrap();
                let content = payload["messages"][0]["content"].as_str().unwrap();
                let candidates = if content.contains("Please review the draft by 12 March 2025.") {
                    let mut candidates = vec![
                        serde_json::json!({"label":"Draft review due", "type":"event", "date":"2025-03-12", "evidence":"by 12 March 2025"}),
                        serde_json::json!({"label":"Draft review due", "type":"event", "date":"2025-03-12", "evidence":"by 12 March 2025"}),
                    ];
                    match extra {
                        Extra::None => {}
                        Extra::NonEvent => candidates.push(serde_json::json!({"label":"synthetic", "type":"party", "evidence":"by 12 March 2025"})),
                        Extra::Unknown => candidates.push(serde_json::json!({"label":"synthetic", "type":"new_type", "evidence":"by 12 March 2025"})),
                        Extra::Abstention => {
                            candidates.push(serde_json::json!({"label":"synthetic", "type":"event", "date":"2025-03-12", "evidence":"not in source"}))
                        }
                        Extra::Unmatched => candidates.push(serde_json::json!({"label":"Unmatched synthetic event", "type":"event", "date":"2025-03-12", "evidence":"by 12 March 2025"})),
                    }
                    serde_json::json!(candidates)
                } else if content.contains("Please confirm by 12 March 2025.") {
                    serde_json::json!([
                        {"label":"Draft confirmation due", "type":"event", "date":"2025-03-12", "evidence":"Please confirm by 12 March 2025"}
                    ])
                } else {
                    serde_json::json!([])
                };
                requests.push(payload);
                let body = serde_json::json!({"choices":[{"message":{"content":candidates.to_string()}}]}).to_string();
                let status = if fail_first && index == 0 { 500 } else { 200 };
                write!(stream, "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
            requests
        });
        let report = match root {
            Some(root) => run_corpus_from_root(address, root),
            None => run_corpus(address),
        }
        .unwrap();
        (report, server.join().unwrap())
    }

    #[test]
    fn bundled_corpus_requests_only_source_text_and_scores_raw_occurrences() {
        let (report, requests) = mock_run(false, None, Extra::None);
        assert!(report.complete());
        assert!(!report.qualification);
        assert_eq!(report.matters.len(), MATTERS.len());
        assert!(report.diagnostic_attempt_p95_ms.is_some());
        for matter in &report.matters {
            assert_eq!(matter.enumerated_leaf_parts, matter.attempted_parts + matter.empty_parts + matter.unsupported_parts + matter.invalid_parts);
            assert_eq!(matter.attempted_parts, matter.completed_parts + matter.failed_attempts);
            assert_eq!(matter.source_mismatches, 0);
            let fixture = MATTERS.iter().find(|fixture| fixture.name == matter.matter).unwrap();
            let parsed_leaves: usize = fixture
                .emails
                .iter()
                .map(|email| {
                    let message = mail_parser::MessageParser::default().parse(email.bytes).unwrap();
                    message.parts.iter().filter(|part| part.sub_parts().is_none()).count()
                })
                .sum();
            assert_eq!(matter.enumerated_leaf_parts, parsed_leaves);
        }
        let mut expected = bundled_texts();
        let mut actual = Vec::new();
        for payload in requests {
            let content = payload["messages"][0]["content"].as_str().unwrap();
            let text = content.strip_prefix(&format!("{INSTRUCTION}\n\n")).unwrap().to_owned();
            assert_eq!(payload, serde_json::json!({"model":"glimmer-multi", "messages":[{"role":"user", "content":content}]}));
            actual.push(text);
        }
        expected.sort();
        actual.sort();
        assert_eq!(actual, expected);
        let matter = report.matters.iter().find(|matter| matter.matter == "matter-02-cc-alias").unwrap();
        assert_eq!(matter.body.predicted_events, 2);
        assert_eq!(matter.body.matched_events, 2);
        assert_eq!(matter.body.unmatched_events, 0);
        // Raw duplicate occurrence was deduped by graph identity: unscored.
        assert_eq!(matter.anchored_event_candidates, 3);
        assert_eq!(matter.body.date_accuracy, None);
        let json = serde_json::to_string(&report).unwrap();
        assert!(!json.contains("Draft review due"));
        assert!(!json.contains("Please review the draft"));
    }

    #[test]
    fn a_failed_part_is_reported_and_suppresses_accuracy() {
        let (report, _) = mock_run(true, None, Extra::None);
        assert!(!report.complete());
        assert_eq!(report.matters[0].failed_attempts, 1);
        assert_eq!(report.matters[0].body.date_accuracy, None);
    }

    #[test]
    fn skipped_empty_parts_do_not_report_complete_processing() {
        let (mut report, _) = mock_run(false, None, Extra::None);
        assert!(processing_complete(&report.matters));
        report.matters[0].empty_parts += 1;
        assert!(!processing_complete(&report.matters));
        assert!(leaf_paths(b"").is_err());
    }

    #[test]
    fn non_loopback_is_rejected() {
        assert!(run_corpus("192.0.2.1:1234".parse().unwrap()).is_err());
    }

    #[test]
    fn runtime_corpus_mismatch_is_reported() {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!("corpus-source-test-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir(&root).unwrap();
        let matter = Matter { name: "synthetic", gold: "", emails: &[Email { name: "fixture.eml", bytes: b"synthetic one" }] };
        assert!(mismatched_sources(&root, &matter).contains("fixture.eml"));
        std::fs::write(root.join("fixture.eml"), b"synthetic one").unwrap();
        assert!(mismatched_sources(&root, &matter).is_empty());
        std::fs::write(root.join("fixture.eml"), b"synthetic two").unwrap();
        assert!(mismatched_sources(&root, &matter).contains("fixture.eml"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn missing_scoring_corpus_makes_the_run_incomplete() {
        let missing = std::env::temp_dir().join(format!("absent-corpus-{}", std::process::id()));
        assert!(!missing.exists());
        let (report, _) = mock_run(false, Some(&missing), Extra::None);
        assert!(!report.complete());
        assert!(report.matters.iter().all(|matter| matter.source_mismatches == matter.emails));
        assert!(report.matters.iter().all(|matter| matter.body.date_accuracy.is_none()));
    }

    #[test]
    fn unscored_model_types_suppress_date_accuracy() {
        for extra in [Extra::NonEvent, Extra::Unknown, Extra::Abstention] {
            let (report, _) = mock_run(false, None, extra);
            // Processing completed (exit 0) but the metric stays unscored.
            assert!(report.complete());
            let matter = report.matters.iter().find(|matter| matter.matter == "matter-02-cc-alias").unwrap();
            assert_eq!(matter.anchored_non_event_candidates + matter.anchored_unknown_candidates + matter.abstentions, 1);
            assert_eq!(matter.body.date_accuracy, None);
        }
    }

    #[test]
    fn unmatched_prediction_suppresses_date_accuracy() {
        let (report, _) = mock_run(false, None, Extra::Unmatched);
        assert!(report.complete());
        let matter = report.matters.iter().find(|matter| matter.matter == "matter-02-cc-alias").unwrap();
        assert_eq!(matter.body.unmatched_events, 1);
        assert_eq!(matter.body.date_accuracy, None);
    }

    #[test]
    fn bundled_allowlist_covers_the_entire_checked_in_corpus() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures").join("corpus");
        let mut actual: Vec<_> = std::fs::read_dir(&root).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
        let mut expected: Vec<_> = MATTERS.iter().map(|matter| matter.name.to_owned()).collect();
        actual.sort();
        expected.sort();
        assert_eq!(actual, expected);
        for matter in MATTERS {
            let mut actual: Vec<_> =
                std::fs::read_dir(root.join(matter.name)).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
            let mut expected: Vec<_> = matter.emails.iter().map(|email| email.name.to_owned()).collect();
            expected.push("gold.json".to_owned());
            actual.sort();
            expected.sort();
            assert_eq!(actual, expected, "{}", matter.name);
        }
    }
}
