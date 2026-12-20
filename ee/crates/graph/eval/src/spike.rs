//! Synthetic-only local extraction spike (eval only, no qualification).
//!
//! Public entry points submit only fixed bundled synthetic fixture bytes.
//! Callers supply no paths, text, payloads, or credentials. Candidates are
//! pending only when their quoted evidence occurs exactly once in the
//! bundled fixture, at a recorded byte span; events need a valid date.
//! An anchored quote does not verify the candidate's meaning or date.
//! Nothing here writes graph facts, and unknown proposed types are
//! preserved separately. The graph library itself remains network-free.

#![forbid(unsafe_code)]

use std::net::SocketAddr;
use std::time::Duration;

use chrono::NaiveDate;
use serde::Deserialize;

pub const MAX_INPUT_BYTES: usize = 16_384;
pub const MAX_RESPONSE_BYTES: u64 = 65_536;
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
pub(crate) const INSTRUCTION: &str = "Extract candidates from the following synthetic text only. Reply with a JSON array of objects with fields label, type, date (YYYY-MM-DD, required for events), and evidence (an exact quote from the text).";

/// Fixed bundled synthetic source. No caller-supplied text is ever used.
pub const SYNTHETIC_SOURCE: &str = include_str!("../fixtures/synthetic-source.txt");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingCandidate {
    pub label: String,
    pub type_name: String,
    pub date: Option<NaiveDate>,
    pub evidence: String,
    /// Byte span `(start, end)` in the selected synthetic text.
    pub span: (usize, usize),
}

/// Proposed type not in the core set: preserved for review, never usable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownCandidate {
    pub label: String,
    pub type_name: String,
    pub date: Option<NaiveDate>,
    pub evidence: String,
    /// Byte span `(start, end)` in the selected synthetic text.
    pub span: (usize, usize),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExtractionResult {
    pub pending: Vec<PendingCandidate>,
    pub unknown: Vec<UnknownCandidate>,
    /// Labels of candidates dropped because evidence was not uniquely
    /// anchored or the date was missing/invalid.
    pub abstained: Vec<String>,
}

fn require_loopback(addr: &SocketAddr) -> Result<(), String> {
    if addr.ip().is_loopback() { Ok(()) } else { Err(format!("refusing non-loopback address {addr}")) }
}

fn build_prompt(source: &str) -> String {
    serde_json::json!({
        "model": "glimmer-multi",
        "messages": [{
            "role": "user",
            "content": format!("{INSTRUCTION}\n\n{source}")
        }]
    })
    .to_string()
}

/// Submit only the bundled synthetic fixture to a loopback model endpoint
/// and validate the response against the fixture. The lower-level HTTP
/// function is private: external callers cannot supply payloads.
pub fn extract_synthetic(addr: SocketAddr) -> Result<ExtractionResult, String> {
    extract_bundled_text(addr, SYNTHETIC_SOURCE)
}

// The only other caller supplies compile-time synthetic corpus text.
pub(crate) fn extract_bundled_text(addr: SocketAddr, source: &str) -> Result<ExtractionResult, String> {
    require_loopback(&addr)?;
    let payload = build_prompt(source);
    if payload.len() > MAX_INPUT_BYTES {
        return Err("request payload exceeds bound".to_owned());
    }
    let raw = fetch_chat_completions(addr, &payload)?;
    validate_output_for_text(&raw, source)
}

/// POST a bounded JSON payload to the fixed chat-completions path on a
/// loopback address. No DNS: the URL is built from the parsed SocketAddr.
/// Proxy and redirects are disabled; non-2xx (including 3xx) is an error.
/// Private: callers cannot supply a network payload.
fn fetch_chat_completions(addr: SocketAddr, payload: &str) -> Result<String, String> {
    require_loopback(&addr)?;
    if payload.len() > MAX_INPUT_BYTES {
        return Err("request payload exceeds bound".to_owned());
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(REQUEST_TIMEOUT))
        .max_response_header_size(8192)
        .build()
        .into();
    let url = format!("http://{addr}/v1/chat/completions");
    let mut response = agent.post(&url).header("content-type", "application/json").send(payload).map_err(|e| format!("request failed: {e}"))?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(format!("non-2xx status {status}"));
    }
    response.body_mut().with_config().limit(MAX_RESPONSE_BYTES).read_to_string().map_err(|e| format!("response body failed: {e}"))
}

#[derive(Deserialize)]
struct ChatResponse {
    choices: Vec<ChatChoice>,
}
#[derive(Deserialize)]
struct ChatChoice {
    message: ChatMessage,
}
#[derive(Deserialize)]
struct ChatMessage {
    content: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCandidate {
    label: String,
    #[serde(rename = "type")]
    type_name: String,
    #[serde(default)]
    date: Option<String>,
    evidence: String,
}

fn is_core_type(name: &str) -> bool {
    linchpin_graph::CORE_TYPES.contains(&name)
}

/// Unique byte span of `needle` in `haystack`, or `None` when absent or
/// occurring more than once.
fn unique_span(haystack: &[u8], needle: &[u8]) -> Option<(usize, usize)> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    let mut found = None;
    let mut start = 0;
    while start + needle.len() <= haystack.len() {
        if &haystack[start..start + needle.len()] == needle {
            if found.is_some() {
                return None;
            }
            found = Some((start, start + needle.len()));
        }
        start += 1;
    }
    found
}

/// Validate model output against the bundled synthetic fixture only.
/// Malformed output returns Err (abstain); unanchored, ambiguous, or
/// dateless/bad-date event candidates abstain individually.
pub fn validate_model_output(model_output: &str) -> Result<ExtractionResult, String> {
    validate_output_for_text(model_output, SYNTHETIC_SOURCE)
}

fn validate_output_for_text(model_output: &str, source: &str) -> Result<ExtractionResult, String> {
    if model_output.len() > MAX_RESPONSE_BYTES as usize || source.len() > MAX_INPUT_BYTES {
        return Err("input exceeds bound".to_owned());
    }
    let parsed: ChatResponse = serde_json::from_str(model_output).map_err(|e| format!("malformed chat response: {e}"))?;
    let [choice] = parsed.choices.as_slice() else { return Err("expected exactly one chat choice".into()) };
    let content = choice.message.content.as_str();
    let raw: Vec<RawCandidate> = serde_json::from_str(content).map_err(|e| format!("malformed candidate JSON: {e}"))?;
    let mut result = ExtractionResult::default();
    for candidate in raw {
        if candidate.label.trim().is_empty() || candidate.type_name.trim().is_empty() || candidate.evidence.trim().is_empty() {
            result.abstained.push(candidate.label);
            continue;
        }
        let date = match candidate.date.as_deref() {
            Some(d) => match NaiveDate::parse_from_str(d, "%Y-%m-%d") {
                Ok(date) => Some(date),
                Err(_) => {
                    result.abstained.push(candidate.label);
                    continue;
                }
            },
            None => None,
        };
        // Events with no valid date abstain.
        if candidate.type_name == "event" && date.is_none() {
            result.abstained.push(candidate.label);
            continue;
        }
        let Some(span) = unique_span(source.as_bytes(), candidate.evidence.as_bytes()) else {
            result.abstained.push(candidate.label);
            continue;
        };
        if is_core_type(&candidate.type_name) {
            result.pending.push(PendingCandidate {
                label: candidate.label,
                type_name: candidate.type_name,
                date,
                evidence: candidate.evidence,
                span,
            });
        } else {
            result.unknown.push(UnknownCandidate {
                label: candidate.label,
                type_name: candidate.type_name,
                date,
                evidence: candidate.evidence,
                span,
            });
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::unique_span;

    #[test]
    fn overlapping_evidence_is_not_unique() {
        assert!(unique_span(b"aaa", b"aa").is_none());
        let (start, end) = unique_span(b"prefix unique suffix", b"unique").unwrap();
        assert_eq!(&b"prefix unique suffix"[start..end], b"unique");
    }
}
