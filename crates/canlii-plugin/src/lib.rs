//! Canlii firm-app plugin (lawyerlabs/linchpin-ops#37).
//!
//! Plugin shape per ADR 0007: a declarative JSON manifest (no code,
//! no endpoint, no credential) plus a separate service-side adapter.
//! The adapter calls the CanLII REST API directly
//! (`https://api.canlii.org/v1`, `api_key` query parameter) — the
//! same shape as `mcp-legalx`'s `cases_tools._canlii_get`. CanLII is
//! outside LegalX: its own installation key, held server-side by
//! the admin (one BYOK per installation, superseding Gate 2 rev 2's
//! per-user keys), never in the manifest, app, or logs.
//!
//! The API is identifier lookup only: no keyword search, no full
//! text. Three operations, mirroring mcp-legalx: `research_case`,
//! `graph_case`, `research_statute`. Admission runs before any
//! HTTP call; every success carries provenance; failures are typed
//! form-v1 errors, never fabricated results. Error text never
//! includes the request URL (it carries the key).

#![forbid(unsafe_code)]

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const MANIFEST: &str = include_str!("manifest.json");
pub const DEFAULT_BASE_URL: &str = "https://api.canlii.org/v1";

/// Admission decision for one agent acting for one staff member.
/// `Unavailable` fails closed, same as `Denied`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admission {
    Allowed,
    Denied,
    Unavailable,
}

pub trait AdmissionGate {
    fn check(&self, agent: &str, staff: &str) -> Admission;
}

/// Fail-closed default: no gate configured means nobody is admitted.
#[derive(Debug, Default)]
pub struct DenyAllGate;

impl AdmissionGate for DenyAllGate {
    fn check(&self, _agent: &str, _staff: &str) -> Admission {
        Admission::Denied
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProvenancedResult {
    pub server_id: String,
    pub tool: String,
    pub result: Value,
    pub fetched_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum FetchError {
    /// CanLII has no record for these identifiers (HTTP 404).
    NotFound,
    /// Missing key, refused, or transport failure.
    Unavailable,
    /// Response was not usable JSON.
    Unreadable,
}

pub struct CanliiService<G: AdmissionGate = DenyAllGate> {
    gate: G,
    base_url: String,
    installation_key: Box<dyn Fn() -> Option<String> + Send + Sync>,
    timeout: Duration,
}

impl<G: AdmissionGate> CanliiService<G> {
    pub fn new(gate: G, base_url: String, api_key: Option<String>, timeout: Duration) -> Self {
        Self::with_key_source(gate, base_url, move || api_key.clone(), timeout)
    }

    /// Read the server-side installation key once per admitted operation.
    /// The source takes no staff identity; returning `None` disables CanLII.
    pub fn with_key_source(
        gate: G,
        base_url: String,
        installation_key: impl Fn() -> Option<String> + Send + Sync + 'static,
        timeout: Duration,
    ) -> Self {
        Self { gate, base_url, installation_key: Box::new(installation_key), timeout }
    }

    /// Use an operator-configured, server-mounted secret file (for example,
    /// `/run/secrets/canlii`). The file is reread after admission on every
    /// operation. This path must come from deployment config, not a request.
    pub fn with_secret_file(gate: G, base_url: String, path: PathBuf, timeout: Duration) -> Self {
        Self::with_key_source(gate, base_url, move || read_installation_key(&path), timeout)
    }

    /// Handle one form-v1 request. Returns `(http_status, body)`.
    /// Success carries the form-v1 `status/v1` result plus a
    /// `provenance` member (server, tool, fetched_at) and `data`.
    pub fn handle(&self, request: &Value, agent: &str, staff: &str) -> (u16, Value) {
        let Some(operation) = request.get("operation").and_then(Value::as_str) else {
            return err(400, "invalid_input");
        };
        let Some(inputs) = request.get("inputs").and_then(Value::as_object) else {
            return err(400, "invalid_input");
        };
        match self.call(operation, inputs, agent, staff) {
            Ok(p) => (
                200,
                json!({
                    "version": 1,
                    "result": {"type": "status/v1", "status": "accepted"},
                    "provenance": {
                        "server": p.server_id,
                        "tool": p.tool,
                        "fetched_at": p.fetched_at.to_rfc3339(),
                    },
                    "data": p.result,
                }),
            ),
            Err(CallError::Invalid) => err(400, "invalid_input"),
            Err(CallError::Denied) => err(403, "not_authorized"),
            Err(CallError::NotFound) => err(404, "operation_unavailable"),
            Err(CallError::Unavailable) => err(503, "unavailable"),
        }
    }

    /// Core call: admission, slug validation, then REST.
    fn call(&self, operation: &str, inputs: &serde_json::Map<String, Value>, agent: &str, staff: &str) -> Result<ProvenancedResult, CallError> {
        match self.gate.check(agent, staff) {
            Admission::Allowed => {}
            _ => return Err(CallError::Denied),
        }
        let key = (self.installation_key)().filter(|k| !k.is_empty()).ok_or(CallError::Unavailable)?;
        let get = |path: &str| self.fetch(path, &key);
        let (tool, result) = match operation {
            "canlii.research_case" => {
                let (db, id) = ids(inputs, "database_id", "case_id")?;
                let metadata = get(&format!("caseBrowse/en/{db}/{id}/")).map_err(map_fetch)?;
                let case_url = metadata.get("url").or_else(|| metadata.get("longUrl")).and_then(Value::as_str).ok_or(CallError::Unavailable)?;
                ("canlii_research_case", json!({"metadata": metadata, "caseURL": case_url}))
            }
            "canlii.graph_case" => {
                let (db, id) = ids(inputs, "database_id", "case_id")?;
                let base = format!("{db}/{id}");
                let metadata = get(&format!("caseBrowse/en/{base}/")).map_err(map_fetch)?;
                let cited = get(&format!("caseCitator/en/{base}/citedCases")).map_err(map_fetch)?;
                let citing = get(&format!("caseCitator/en/{base}/citingCases")).map_err(map_fetch)?;
                let legislation = get(&format!("caseCitator/en/{base}/citedLegislations")).map_err(map_fetch)?;
                let case_url = metadata.get("url").or_else(|| metadata.get("longUrl")).and_then(Value::as_str).ok_or(CallError::Unavailable)?;
                (
                    "canlii_graph_case",
                    json!({
                        "caseURL": case_url,
                        "citedCases": cited.get("citedCases").cloned().unwrap_or(json!([])),
                        "citingCases": citing.get("citingCases").cloned().unwrap_or(json!([])),
                        "citedLegislations": legislation.get("citedLegislations").cloned().unwrap_or(json!([])),
                    }),
                )
            }
            "canlii.research_statute" => {
                let (db, id) = ids(inputs, "database_id", "statute_id")?;
                let metadata = get(&format!("legislationBrowse/en/{db}/{id}/")).map_err(map_fetch)?;
                ("canlii_research_statute", json!({"result": metadata}))
            }
            _ => return Err(CallError::Invalid),
        };
        Ok(ProvenancedResult { server_id: "canlii".into(), tool: tool.into(), result, fetched_at: Utc::now() })
    }

    fn fetch(&self, path: &str, key: &str) -> Result<Value, FetchError> {
        let agent: ureq::Agent =
            ureq::Agent::config_builder().timeout_global(Some(self.timeout)).max_redirects(0).http_status_as_error(false).build().into();
        let resp = agent.get(&format!("{}/{}", self.base_url, path)).query("api_key", key).call().map_err(|_| FetchError::Unavailable)?;
        let status = resp.status().as_u16();
        if status == 404 {
            return Err(FetchError::NotFound);
        }
        if !(200..300).contains(&status) {
            return Err(FetchError::Unavailable);
        }
        let text = resp.into_body().read_to_string().map_err(|_| FetchError::Unavailable)?;
        let data: Value = serde_json::from_str(&text).map_err(|_| FetchError::Unreadable)?;
        if data.is_array() || data.get("error").is_some() {
            return Err(FetchError::Unavailable);
        }
        Ok(data)
    }
}

fn read_installation_key(path: &Path) -> Option<String> {
    const MAX_BYTES: u64 = 4096;
    if !path.is_absolute() || !path.metadata().ok()?.is_file() {
        return None;
    }
    let mut value = String::new();
    std::fs::File::open(path).ok()?.take(MAX_BYTES + 1).read_to_string(&mut value).ok()?;
    if value.len() as u64 > MAX_BYTES {
        return None;
    }
    value.truncate(value.trim_end_matches(['\r', '\n']).len());
    (!value.is_empty() && !value.chars().any(char::is_whitespace)).then_some(value)
}

impl CanliiService<DenyAllGate> {
    /// Convenience constructor: fail-closed gate, default base URL,
    /// 20s timeout (matching mcp-legalx).
    pub fn with_installation_key(api_key: Option<String>) -> Self {
        Self::new(DenyAllGate, DEFAULT_BASE_URL.to_string(), api_key, Duration::from_secs(20))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CallError {
    Invalid,
    Denied,
    NotFound,
    Unavailable,
}

fn map_fetch(e: FetchError) -> CallError {
    match e {
        FetchError::NotFound => CallError::NotFound,
        _ => CallError::Unavailable,
    }
}

fn err(status: u16, code: &str) -> (u16, Value) {
    (status, json!({"version": 1, "error": {"code": code}}))
}

fn ids(inputs: &serde_json::Map<String, Value>, a: &str, b: &str) -> Result<(String, String), CallError> {
    let va = inputs.get(a).and_then(Value::as_str).unwrap_or("");
    let vb = inputs.get(b).and_then(Value::as_str).unwrap_or("");
    if !is_slug(va) || !is_slug(vb) {
        return Err(CallError::Invalid);
    }
    Ok((va.to_string(), vb.to_string()))
}

/// CanLII identifiers are plain slugs; anything else is rejected
/// before it is interpolated into a URL path.
fn is_slug(value: &str) -> bool {
    !value.is_empty() && value.len() <= 64 && value.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}
