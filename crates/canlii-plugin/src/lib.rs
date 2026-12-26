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
//! wire v2 errors, never fabricated results. Error text never
//! includes the request URL (it carries the key).

#![forbid(unsafe_code)]

use chrono::Utc;
use linchpin_plugin_contract::{
    Manifest,
    wire::{Input, parse_request},
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

pub const MANIFEST: &str = include_str!("manifest.json");
pub const MAX_MESSAGE_BYTES: usize = 64 * 1024;
static PACKAGE: LazyLock<Option<Manifest>> = LazyLock::new(|| Manifest::parse(MANIFEST.as_bytes()).ok());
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
        Self::with_key_source(gate, base_url, move || read_secret_file(&path), timeout)
    }

    /// Handle one wire v2 operation after authenticating the caller.
    pub fn handle(&self, request: &[u8], agent: &str, staff: &str) -> (u16, Value) {
        match self.call(request, agent, staff) {
            Ok(body) => (200, body),
            Err(CallError::Invalid) => wire_error(400, "invalid_input"),
            Err(CallError::Denied) => wire_error(403, "not_authorized"),
            Err(CallError::UnknownOperation) => wire_error(404, "operation_unavailable"),
            Err(CallError::NotFound) => wire_error(404, "not_found"),
            Err(CallError::MissingKey) => wire_error(503, "setup_required"),
            Err(CallError::Unavailable) => wire_error(503, "unavailable"),
        }
    }

    fn call(&self, raw: &[u8], agent: &str, staff: &str) -> Result<Value, CallError> {
        if self.gate.check(agent, staff) != Admission::Allowed {
            return Err(CallError::Denied);
        }
        if raw.len() > MAX_MESSAGE_BYTES {
            return Err(CallError::Invalid);
        }
        let manifest = PACKAGE.as_ref().ok_or(CallError::Unavailable)?;
        let envelope: Value = serde_json::from_slice(raw).map_err(|_| CallError::Invalid)?;
        let operation = envelope["operation"].as_str().ok_or(CallError::Invalid)?;
        let action = manifest.actions().iter().find(|action| action.operation() == operation).ok_or(CallError::UnknownOperation)?;
        let request = parse_request(raw, manifest, action.id()).map_err(|_| CallError::Invalid)?;
        let id_field = if operation == "canlii.research_statute" { "statute_id" } else { "case_id" };
        let db = id(&request.inputs, "database_id")?;
        let id = id(&request.inputs, id_field)?;
        let key = (self.installation_key)().filter(|key| !key.is_empty()).ok_or(CallError::MissingKey)?;
        let started = Instant::now();
        let get = |path: &str| self.fetch(path, &key, self.timeout.saturating_sub(started.elapsed())).map_err(map_fetch);
        let path = if operation == "canlii.research_statute" { "legislationBrowse" } else { "caseBrowse" };
        let metadata = get(&format!("{path}/en/{db}/{id}/"))?;
        let source_url =
            metadata.get("longUrl").and_then(source_link).or_else(|| metadata.get("url").and_then(source_link)).ok_or(CallError::Unavailable)?;
        let title = text(&metadata["title"]).or_else(|| text(&metadata["citation"])).ok_or(CallError::Unavailable)?;
        let fields = [("Citation", "citation"), ("Decision date", "decisionDate"), ("Type", "type")]
            .into_iter()
            .filter_map(|(label, key)| text(&metadata[key]).map(|value| json!({"label": label, "value": value})))
            .collect::<Vec<_>>();
        let mut sections = vec![json!({"label": "Source", "items": [{"text": "View on CanLII", "url": source_url}], "truncated": false})];
        if operation == "canlii.graph_case" {
            // Bound each list alongside text and link limits to fit the wire envelope.
            const MAX_RELATIONS: usize = 12;
            for (label, relation) in [("Cited cases", "citedCases"), ("Citing cases", "citingCases"), ("Cited legislation", "citedLegislations")] {
                let relations = get(&format!("caseCitator/en/{db}/{id}/{relation}"))?;
                let entries = relations[relation].as_array().ok_or(CallError::Unavailable)?;
                let items = entries
                    .iter()
                    .take(MAX_RELATIONS)
                    .map(|entry| {
                        let label = text(&entry["citation"]).or_else(|| text(&entry["title"])).ok_or(CallError::Unavailable)?;
                        Ok(match entry.get("url").and_then(source_link) {
                            Some(url) => json!({"text": label, "url": url}),
                            None => json!({"text": label}),
                        })
                    })
                    .collect::<Result<Vec<_>, CallError>>()?;
                sections.push(json!({"label": label, "items": items, "truncated": entries.len() > MAX_RELATIONS}));
            }
        }
        let body = json!({
            "version": 2,
            "result": {
                "type": "card/v1", "title": title, "fields": fields, "sections": sections,
                "source": {"name": "CanLII", "operation": operation, "fetched_at": Utc::now().to_rfc3339()}
            }
        });
        if body.to_string().len() > MAX_MESSAGE_BYTES {
            return Err(CallError::Unavailable);
        }
        Ok(body)
    }

    fn fetch(&self, path: &str, key: &str, remaining: Duration) -> Result<Value, FetchError> {
        if remaining.is_zero() {
            return Err(FetchError::Unavailable);
        }
        let agent: ureq::Agent =
            ureq::Agent::config_builder().proxy(None).timeout_global(Some(remaining)).max_redirects(0).http_status_as_error(false).build().into();
        let resp = agent.get(&format!("{}/{}", self.base_url, path)).query("api_key", key).call().map_err(|_| FetchError::Unavailable)?;
        let status = resp.status().as_u16();
        if status == 404 {
            return Err(FetchError::NotFound);
        }
        if !(200..300).contains(&status) {
            return Err(FetchError::Unavailable);
        }
        let mut text = String::new();
        const UPSTREAM_MAX_BYTES: u64 = 10 * 1024 * 1024;
        resp.into_body().into_reader().take(UPSTREAM_MAX_BYTES + 1).read_to_string(&mut text).map_err(|_| FetchError::Unavailable)?;
        if text.len() as u64 > UPSTREAM_MAX_BYTES {
            return Err(FetchError::Unavailable);
        }
        let data: Value = serde_json::from_str(&text).map_err(|_| FetchError::Unreadable)?;
        if !data.is_object() || data.get("error").is_some() {
            return Err(FetchError::Unavailable);
        }
        Ok(data)
    }
}

pub fn read_secret_file(path: &Path) -> Option<String> {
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
    UnknownOperation,
    MissingKey,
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

pub fn wire_error(status: u16, code: &str) -> (u16, Value) {
    (status, json!({"version": 2, "error": {"code": code}}))
}

fn id<'a>(inputs: &'a BTreeMap<String, Input>, field: &str) -> Result<&'a str, CallError> {
    match inputs.get(field) {
        Some(Input::Text(value)) if is_slug(value) => Ok(value),
        _ => Err(CallError::Invalid),
    }
}

fn is_slug(value: &str) -> bool {
    !matches!(value, "" | "." | "..")
        && value.len() <= 64
        && value.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

fn text(value: &Value) -> Option<String> {
    let value = value.as_str()?.trim();
    (!value.is_empty()).then(|| value.chars().take(180).collect())
}

fn source_link(value: &Value) -> Option<String> {
    let raw = value.as_str()?;
    if raw.len() > 512 {
        return None;
    }
    let mut url = url::Url::parse(raw).ok()?;
    if !url.username().is_empty() || url.password().is_some() || url.port().is_some() {
        return None;
    }
    match (url.scheme(), url.host_str()) {
        ("http", Some("canlii.ca")) if url.path().starts_with("/t/") => url.set_scheme("https").ok()?,
        ("https", Some("www.canlii.org" | "canlii.ca")) => {}
        _ => return None,
    }
    url.set_query(None);
    url.set_fragment(None);
    let url = url.to_string();
    (serde_json::to_string(&url).ok()?.len() <= 514).then_some(url)
}
