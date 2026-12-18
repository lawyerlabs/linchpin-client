//! Auth admission check client (share-admin-proposed §Auth check API, Phase B).
//!
//! Callers supply [`AdmissionConfig`] and call [`AdmissionClient::check`] once per request.
//! The result is [`Decision`]. Routes are not wired here.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use url::Url;
use zeroize::Zeroizing;

/// Management audience claim (share-admin-proposed §Auth check API). The default for [`AdmissionConfig::new`].
pub const AUDIENCE: &str = "linchpin:share:management";
/// Staff audience for the delegated user share routes (issue #284).
pub const STAFF_AUDIENCE: &str = "linchpin:share:staff";

/// 2 s, matching auth-client settings and the contract.
const TIMEOUT: Duration = Duration::from_millis(2000);
/// Per contract: request and response bodies are each at most 4096 bytes.
const BODY_LIMIT: u64 = 4096;

// ── Deny reasons ──────────────────────────────────────────────────────────────

/// All deny reason strings the contract defines (share-admin-proposed §Auth check API step 1-8).
/// Any other value, including an empty string, is `Unavailable`.
const DENY_REASONS: &[&str] = &[
    "not_authenticated",
    "wrong_audience",
    "expired",
    "device_revoked",
    "account_disabled",
    "unknown_operation",
    "invalid_target",
    "target_user_inactive",
    "not_permitted",
];

fn known_deny_reason(s: &str) -> Option<&'static str> {
    DENY_REASONS.iter().copied().find(|known| *known == s)
}

// ── ID validation ─────────────────────────────────────────────────────────────

/// Validates an installation ID with the given prefix (`lpa_` or `lps_`) followed by 32 lowercase
/// hex digits.
fn validate_installation_id(id: &str, prefix: &str) -> bool {
    let Some(hex) = id.strip_prefix(prefix) else {
        return false;
    };
    hex.len() == 32 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

// ── Origin validation ─────────────────────────────────────────────────────────

/// Validates a private HTTPS origin: scheme `https`, non-empty host, root path `/`, no userinfo,
/// no query, no fragment.
fn validate_https_origin(raw: &str) -> Result<Url, String> {
    let url = Url::parse(raw.trim()).map_err(|_| "auth origin is not a valid URL".to_owned())?;
    let ok = url.scheme() == "https"
        && url.host().is_some()
        && url.path() == "/"
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none();
    if ok { Ok(url) } else { Err("auth origin must be https://host/ with no path, credentials, query or fragment".to_owned()) }
}

// ── Config ────────────────────────────────────────────────────────────────────

/// Admission binding configuration. All fields are required when admission is active.
/// Fields are private; use accessors. Validated only through [`AdmissionConfig::new`].
#[derive(Clone)]
pub struct AdmissionConfig {
    /// `lpa_` + 32 hex: the Auth installation this Share instance is bound to.
    auth_installation_id: String,
    /// Private HTTPS origin, e.g. `https://auth.internal/`.
    origin: Url,
    /// PEM trust bundle path. `None` means platform roots.
    tls_bundle: Option<PathBuf>,
    /// Path to the service credential file. Read once at client construction; never logged.
    credential_path: PathBuf,
    /// `lps_` + 32 hex: this Share installation's product ID, echoed in every request.
    product_installation_id: String,
    /// Firm ID recorded at binding. The response `firm_id` must equal this exactly.
    binding_firm_id: String,
    /// Audience claim for every request from this client.
    audience: &'static str,
}

impl AdmissionConfig {
    /// Parses and validates all fields for the management audience.
    pub fn new(
        auth_installation_id: String,
        origin_raw: &str,
        tls_bundle: Option<PathBuf>,
        credential_path: PathBuf,
        product_installation_id: String,
        binding_firm_id: String,
    ) -> Result<Self, String> {
        Self::with_audience(AUDIENCE, auth_installation_id, origin_raw, tls_bundle, credential_path, product_installation_id, binding_firm_id)
    }

    /// Like [`AdmissionConfig::new`], for the given audience (`AUDIENCE` or `STAFF_AUDIENCE`).
    pub fn with_audience(
        audience: &'static str,
        auth_installation_id: String,
        origin_raw: &str,
        tls_bundle: Option<PathBuf>,
        credential_path: PathBuf,
        product_installation_id: String,
        binding_firm_id: String,
    ) -> Result<Self, String> {
        if !validate_installation_id(&auth_installation_id, "lpa_") {
            return Err(format!("auth_installation_id must be lpa_ followed by 32 lowercase hex digits, got {auth_installation_id:?}"));
        }
        if !validate_installation_id(&product_installation_id, "lps_") {
            return Err(format!("product_installation_id must be lps_ followed by 32 lowercase hex digits, got {product_installation_id:?}"));
        }
        if binding_firm_id.is_empty() {
            return Err("binding_firm_id must not be empty".to_owned());
        }
        let origin = validate_https_origin(origin_raw)?;
        Ok(Self { auth_installation_id, origin, tls_bundle, credential_path, product_installation_id, binding_firm_id, audience })
    }

    pub fn auth_installation_id(&self) -> &str {
        &self.auth_installation_id
    }

    pub fn origin(&self) -> &Url {
        &self.origin
    }

    pub fn tls_bundle(&self) -> Option<&PathBuf> {
        self.tls_bundle.as_ref()
    }

    pub fn credential_path(&self) -> &PathBuf {
        &self.credential_path
    }

    pub fn product_installation_id(&self) -> &str {
        &self.product_installation_id
    }

    pub fn binding_firm_id(&self) -> &str {
        &self.binding_firm_id
    }
}

// ── Trust / TLS ───────────────────────────────────────────────────────────────

#[derive(Clone, Default)]
enum Trust {
    #[default]
    Platform,
    Bundle(Arc<Vec<u8>>),
}

fn build_tls(trust: &Trust) -> Result<ureq::tls::TlsConfig, String> {
    let roots = match trust {
        Trust::Platform => ureq::tls::RootCerts::PlatformVerifier,
        Trust::Bundle(pem) => {
            let mut certs = Vec::new();
            for item in ureq::tls::parse_pem(pem) {
                if let Ok(ureq::tls::PemItem::Certificate(c)) = item {
                    certs.push(c);
                }
            }
            if certs.is_empty() {
                return Err("TLS trust bundle contains no certificates".to_owned());
            }
            ureq::tls::RootCerts::new_with_certs(&certs)
        }
    };
    Ok(ureq::tls::TlsConfig::builder().root_certs(roots).build())
}

// ── Wire types ────────────────────────────────────────────────────────────────

/// Target object as sent in the request and echoed in the response.
pub type Target = serde_json::Value;

#[derive(serde::Serialize)]
struct AdmissionRequest<'a> {
    version: u32,
    request_id: String,
    audience: &'a str,
    product_installation_id: &'a str,
    operation: &'a str,
    phase: &'a str,
    target: &'a Target,
    subject_token: &'a str,
}

/// The raw response body from Auth. All nullable contract fields use `Option<String>` here;
/// presence is checked in [`parse_response_body`] before constructing this.
/// `deny_unknown_fields` is mandatory per the contract.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct AdmissionResponse {
    version: u32,
    request_id: String,
    decision: String,
    deny_reason: Option<String>,
    auth_installation_id: String,
    firm_id: Option<String>,
    user_id: Option<String>,
    device_id: Option<String>,
    audience: String,
    product_installation_id: String,
    operation: String,
    phase: String,
    target: Target,
    // Typed per contract; not inspected by Share but typed so malformed values are rejected.
    #[serde(rename = "policy_version")]
    _policy_version: u64,
    #[serde(rename = "decided_at")]
    _decided_at: i64,
}

/// Parses the response body, then checks that all nullable fields are explicitly present in the
/// raw JSON object (absent key ≠ explicit null). Returns `None` on any parse or presence failure.
fn parse_response_body(raw: &[u8]) -> Option<AdmissionResponse> {
    // First parse as a generic map to check key presence.
    let map: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(raw).ok()?;
    for key in &["deny_reason", "firm_id", "user_id", "device_id"] {
        if !map.contains_key(*key) {
            return None;
        }
    }
    // Now deserialize the full struct (deny_unknown_fields enforced here).
    serde_json::from_slice(raw).ok()
}

// ── Decision ──────────────────────────────────────────────────────────────────

/// Identity fields present on an allow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub firm_id: String,
    pub user_id: String,
    pub device_id: String,
}

/// The outcome of one admission check. Routes consume this.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Auth permitted the operation. Identity fields are populated.
    Allow(Identity),
    /// Auth denied the operation. The reason is one of the contract's known deny reasons and
    /// maps to the HTTP status; it is never identity.
    Deny(&'static str),
    /// Transport, protocol, body, echo or validation failure. Treat as a hard failure; make no
    /// business write.
    Unavailable,
}

// ── Client ────────────────────────────────────────────────────────────────────

/// A constructed admission client. Build once at startup with [`AdmissionClient::new`].
#[derive(Clone)]
pub struct AdmissionClient {
    agent: ureq::Agent,
    endpoint: String,
    credential: Arc<Zeroizing<String>>,
    auth_installation_id: String,
    product_installation_id: String,
    binding_firm_id: String,
    audience: &'static str,
    /// Test only: decisions returned in order, and the checks made. No network is used.
    #[cfg(test)]
    scripted: Option<Arc<std::sync::Mutex<Scripted>>>,
}

/// Test-only script state: the decisions still to return and the checks made so far.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct Scripted {
    pub decisions: std::collections::VecDeque<Decision>,
    pub calls: Vec<(String, String, Target)>,
}

impl AdmissionClient {
    /// Test only: a client that answers each check from `decisions`, in order.
    #[cfg(test)]
    pub(crate) fn scripted(decisions: Vec<Decision>) -> (Self, Arc<std::sync::Mutex<Scripted>>) {
        let state = Arc::new(std::sync::Mutex::new(Scripted { decisions: decisions.into(), calls: Vec::new() }));
        let client = Self {
            agent: ureq::Agent::new_with_defaults(),
            endpoint: String::new(),
            credential: Arc::new(Zeroizing::new(String::new())),
            auth_installation_id: "lpa_00000000000000000000000000000001".to_owned(),
            product_installation_id: "lps_00000000000000000000000000000001".to_owned(),
            binding_firm_id: "firm-test".to_owned(),
            audience: AUDIENCE,
            scripted: Some(state.clone()),
        };
        (client, state)
    }

    /// Reads the credential file, builds the TLS config and constructs the agent.
    /// Returns `Err` with a human-readable startup message on any failure.
    pub fn new(config: &AdmissionConfig) -> Result<Self, String> {
        let trust = match config.tls_bundle() {
            None => Trust::Platform,
            Some(path) => {
                let pem = std::fs::read(path).map_err(|e| format!("cannot read TLS bundle {}: {}", path.display(), e.kind()))?;
                Trust::Bundle(Arc::new(pem))
            }
        };
        let tls = build_tls(&trust)?;
        // Read credential without logging the value.
        let raw = read_credential(config.credential_path())?;
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .https_only(true)
            .timeout_global(Some(TIMEOUT))
            .tls_config(tls)
            // ureq 3.5 inherits Proxy::try_from_env() by default; disable it so Auth
            // traffic cannot be rerouted via proxy env variables (contract §transport).
            .proxy(None)
            .build()
            .into();
        // Build the full endpoint URL once.
        let mut ep = config.origin().clone();
        ep.set_path("/internal/v1/admission/check");
        Ok(Self {
            agent,
            endpoint: ep.to_string(),
            credential: Arc::new(raw),
            auth_installation_id: config.auth_installation_id().to_owned(),
            product_installation_id: config.product_installation_id().to_owned(),
            binding_firm_id: config.binding_firm_id().to_owned(),
            audience: config.audience,
            #[cfg(test)]
            scripted: None,
        })
    }

    pub fn auth_installation_id(&self) -> &str {
        &self.auth_installation_id
    }

    pub fn product_installation_id(&self) -> &str {
        &self.product_installation_id
    }

    /// Performs one admission check. Never retries.
    pub fn check(&self, operation: &str, phase: &str, target: &Target, subject_token: &str) -> Decision {
        #[cfg(test)]
        if let Some(state) = &self.scripted {
            let mut state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            state.calls.push((operation.to_owned(), phase.to_owned(), target.clone()));
            return state.decisions.pop_front().unwrap_or(Decision::Unavailable);
        }
        let body = match build_request_body(self.audience, &self.product_installation_id, operation, phase, target, subject_token) {
            Ok(b) => b,
            Err(()) => return Decision::Unavailable,
        };
        if body_too_large(&body) {
            return Decision::Unavailable;
        }
        let bearer = Zeroizing::new(format!("Bearer {}", self.credential.as_str()));
        let response =
            self.agent.post(&self.endpoint).header("Content-Type", "application/json").header("Authorization", bearer.as_str()).send(&body[..]);
        let mut http_response = match response {
            Ok(r) => r,
            Err(_) => return Decision::Unavailable,
        };
        if http_response.status().as_u16() != 200 {
            return Decision::Unavailable;
        }
        let raw_body = match http_response.body_mut().with_config().limit(BODY_LIMIT).read_to_vec() {
            Ok(b) => b,
            Err(_) => return Decision::Unavailable,
        };
        // request_id is embedded in the serialised body; extract it to pass to validate.
        let request_id = match extract_request_id(&body) {
            Some(id) => id,
            None => return Decision::Unavailable,
        };
        let resp = match parse_response_body(&raw_body) {
            Some(r) => r,
            None => return Decision::Unavailable,
        };
        self.validate(resp, &request_id, operation, phase, target)
    }

    fn validate(&self, resp: AdmissionResponse, request_id: &str, operation: &str, phase: &str, target: &Target) -> Decision {
        // Version, echo and installation checks.
        if resp.version != 1
            || resp.request_id != request_id
            || resp.audience != self.audience
            || resp.product_installation_id != self.product_installation_id
            || resp.operation != operation
            || resp.phase != phase
            || resp.auth_installation_id != self.auth_installation_id
        {
            return Decision::Unavailable;
        }
        // Target echo: must equal what we sent (structural JSON equality).
        if &resp.target != target {
            return Decision::Unavailable;
        }
        match resp.decision.as_str() {
            "allow" => {
                // Allow shape: deny_reason null, identity fields present and non-empty,
                // firm_id equals the binding recorded at config.
                if resp.deny_reason.is_some() {
                    return Decision::Unavailable;
                }
                let firm_id = match non_empty(resp.firm_id) {
                    Some(v) => v,
                    None => return Decision::Unavailable,
                };
                if firm_id != self.binding_firm_id {
                    return Decision::Unavailable;
                }
                let user_id = match non_empty(resp.user_id) {
                    Some(v) => v,
                    None => return Decision::Unavailable,
                };
                let device_id = match non_empty(resp.device_id) {
                    Some(v) => v,
                    None => return Decision::Unavailable,
                };
                Decision::Allow(Identity { firm_id, user_id, device_id })
            }
            "deny" => {
                // Deny shape: deny_reason a known non-empty string, all identity fields null.
                let reason = match resp.deny_reason.as_deref().and_then(known_deny_reason) {
                    Some(r) => r,
                    None => return Decision::Unavailable,
                };
                if resp.firm_id.is_some() || resp.user_id.is_some() || resp.device_id.is_some() {
                    return Decision::Unavailable;
                }
                Decision::Deny(reason)
            }
            _ => Decision::Unavailable,
        }
    }
}

// ── Helpers ───────────────────────────────────────────────────────────────────

/// Returns true when the serialized request body exceeds the contract limit.
/// Extracted so tests can prove the guard fires without a network call.
fn body_too_large(body: &[u8]) -> bool {
    body.len() > BODY_LIMIT as usize
}

/// Returns `Some(s)` iff the option is `Some` and the string is non-empty.
fn non_empty(opt: Option<String>) -> Option<String> {
    opt.filter(|s| !s.is_empty())
}

/// Reads and trims the credential file. Never logs the content.
fn read_credential(path: &Path) -> Result<Zeroizing<String>, String> {
    let raw = std::fs::read_to_string(path).map_err(|e| format!("cannot read credential {}: {}", path.display(), e.kind()))?;
    let trimmed = raw.trim().to_owned();
    if trimmed.is_empty() {
        return Err(format!("credential file {} is empty", path.display()));
    }
    Ok(Zeroizing::new(trimmed))
}

/// Serializes the request body. Returns the bytes and embeds a fresh request_id inside.
/// Returns `Err(())` on getrandom or serialization failure.
fn build_request_body(
    audience: &'static str,
    product_installation_id: &str,
    operation: &str,
    phase: &str,
    target: &Target,
    subject_token: &str,
) -> Result<Vec<u8>, ()> {
    let request_id = fresh_request_id()?;
    let req = AdmissionRequest { version: 1, request_id, audience, product_installation_id, operation, phase, target, subject_token };
    serde_json::to_vec(&req).map_err(|_| ())
}

/// Extracts `request_id` from the already-serialized request body without re-parsing the full
/// structure. Used to pass the id to `validate` after the body has been built.
fn extract_request_id(body: &[u8]) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct IdOnly {
        request_id: String,
    }
    serde_json::from_slice::<IdOnly>(body).ok().map(|r| r.request_id)
}

/// Generates a fresh 32 lowercase hex character request_id.
fn fresh_request_id() -> Result<String, ()> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| ())?;
    Ok(hex_lower(&bytes))
}

fn hex_lower(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    type Test = Result<(), Box<dyn std::error::Error>>;

    // ── ID validation ─────────────────────────────────────────────────────────

    #[test]
    fn valid_lpa_id_accepted() {
        assert!(validate_installation_id("lpa_00112233445566778899aabbccddeeff", "lpa_"));
    }

    #[test]
    fn valid_lps_id_accepted() {
        assert!(validate_installation_id("lps_00112233445566778899aabbccddeeff", "lps_"));
    }

    #[test]
    fn wrong_prefix_rejected() {
        assert!(!validate_installation_id("lps_00112233445566778899aabbccddeeff", "lpa_"));
        assert!(!validate_installation_id("lpx_00112233445566778899aabbccddeeff", "lpa_"));
    }

    #[test]
    fn uppercase_hex_rejected() {
        // IDs must be lowercase hex.
        assert!(!validate_installation_id("lpa_00112233445566778899AABBCCDDEEFF", "lpa_"));
    }

    #[test]
    fn short_and_long_ids_rejected() {
        assert!(!validate_installation_id("lpa_00112233445566778899aabbccddee", "lpa_"));
        assert!(!validate_installation_id("lpa_00112233445566778899aabbccddeeff00", "lpa_"));
    }

    // ── Origin validation ─────────────────────────────────────────────────────

    #[test]
    fn https_origin_accepted() {
        assert!(validate_https_origin("https://auth.internal/").is_ok());
    }

    #[test]
    fn http_origin_rejected() {
        assert!(validate_https_origin("http://auth.internal/").is_err());
    }

    #[test]
    fn origin_with_path_rejected() {
        assert!(validate_https_origin("https://auth.internal/v1/").is_err());
    }

    #[test]
    fn origin_with_query_rejected() {
        assert!(validate_https_origin("https://auth.internal/?x=1").is_err());
    }

    #[test]
    fn origin_with_userinfo_rejected() {
        assert!(validate_https_origin("https://user@auth.internal/").is_err());
    }

    // ── AdmissionConfig::new ──────────────────────────────────────────────────

    fn valid_config() -> Result<AdmissionConfig, Box<dyn std::error::Error>> {
        Ok(AdmissionConfig::new(
            "lpa_00112233445566778899aabbccddeeff".to_owned(),
            "https://auth.internal/",
            None,
            PathBuf::from("/dev/null"),
            "lps_00112233445566778899aabbccddeeff".to_owned(),
            "firm_abc".to_owned(),
        )
        .map_err(|e| format!("config: {e}"))?)
    }

    #[test]
    fn config_valid_ids_accepted() -> Test {
        // Smoke: constructing with valid IDs succeeds.
        let _ = valid_config()?;
        Ok(())
    }

    #[test]
    fn config_bad_auth_id_rejected() {
        let err = AdmissionConfig::new(
            "bad".to_owned(),
            "https://auth.internal/",
            None,
            PathBuf::from("/dev/null"),
            "lps_00112233445566778899aabbccddeeff".to_owned(),
            "firm_abc".to_owned(),
        );
        assert!(err.is_err());
    }

    #[test]
    fn config_bad_product_id_rejected() {
        let err = AdmissionConfig::new(
            "lpa_00112233445566778899aabbccddeeff".to_owned(),
            "https://auth.internal/",
            None,
            PathBuf::from("/dev/null"),
            "bad".to_owned(),
            "firm_abc".to_owned(),
        );
        assert!(err.is_err());
    }

    #[test]
    fn config_empty_firm_id_rejected() {
        let err = AdmissionConfig::new(
            "lpa_00112233445566778899aabbccddeeff".to_owned(),
            "https://auth.internal/",
            None,
            PathBuf::from("/dev/null"),
            "lps_00112233445566778899aabbccddeeff".to_owned(),
            String::new(),
        );
        assert!(err.is_err());
    }

    // ── Response deserialization / validation ─────────────────────────────────

    /// Builds a fake AdmissionClient without a real agent (validation path only).
    fn fake_client() -> Result<AdmissionClient, Box<dyn std::error::Error>> {
        // We test `validate` directly; `agent` and `endpoint` are unused.
        let cfg = valid_config()?;
        let tls = ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .https_only(true)
            .timeout_global(Some(TIMEOUT))
            .tls_config(tls)
            .proxy(None)
            .build()
            .into();
        Ok(AdmissionClient {
            agent,
            endpoint: "https://auth.internal/internal/v1/admission/check".to_owned(),
            credential: Arc::new(Zeroizing::new("token".to_owned())),
            auth_installation_id: cfg.auth_installation_id().to_owned(),
            product_installation_id: cfg.product_installation_id().to_owned(),
            binding_firm_id: cfg.binding_firm_id().to_owned(),
            audience: AUDIENCE,
            scripted: None,
        })
    }

    fn base_allow_json(request_id: &str) -> serde_json::Value {
        serde_json::json!({
            "version": 1,
            "request_id": request_id,
            "decision": "allow",
            "deny_reason": null,
            "auth_installation_id": "lpa_00112233445566778899aabbccddeeff",
            "firm_id": "firm_abc",
            "user_id": "usr_001",
            "device_id": "dev_001",
            "audience": AUDIENCE,
            "product_installation_id": "lps_00112233445566778899aabbccddeeff",
            "operation": "share.enrolment_code.issue",
            "phase": "effect",
            "target": {"type": "share_sender", "id": "snd_001"},
            "policy_version": 1,
            "decided_at": 1797000000000_i64
        })
    }

    fn base_deny_json(request_id: &str) -> serde_json::Value {
        serde_json::json!({
            "version": 1,
            "request_id": request_id,
            "decision": "deny",
            "deny_reason": "not_permitted",
            "auth_installation_id": "lpa_00112233445566778899aabbccddeeff",
            "firm_id": null,
            "user_id": null,
            "device_id": null,
            "audience": AUDIENCE,
            "product_installation_id": "lps_00112233445566778899aabbccddeeff",
            "operation": "share.enrolment_code.issue",
            "phase": "effect",
            "target": {"type": "share_sender", "id": "snd_001"},
            "policy_version": 1,
            "decided_at": 1797000000000_i64
        })
    }

    fn parse_response(j: &serde_json::Value) -> Result<AdmissionResponse, serde_json::Error> {
        serde_json::from_value(j.clone())
    }

    fn target() -> Target {
        serde_json::json!({"type": "share_sender", "id": "snd_001"})
    }

    const REQ_ID: &str = "aabbccddeeff00112233445566778899";
    const OP: &str = "share.enrolment_code.issue";
    const PHASE: &str = "effect";

    #[test]
    fn allow_shape_produces_allow() -> Test {
        let c = fake_client()?;
        let j = base_allow_json(REQ_ID);
        let d = c.validate(parse_response(&j)?, REQ_ID, OP, PHASE, &target());
        assert!(matches!(d, Decision::Allow(_)));
        if let Decision::Allow(id) = d {
            assert!(!id.firm_id.is_empty());
            assert!(!id.user_id.is_empty());
            assert!(!id.device_id.is_empty());
        }
        Ok(())
    }

    #[test]
    fn deny_shape_produces_deny() -> Test {
        let c = fake_client()?;
        let j = base_deny_json(REQ_ID);
        let d = c.validate(parse_response(&j)?, REQ_ID, OP, PHASE, &target());
        assert_eq!(d, Decision::Deny("not_permitted"));
        Ok(())
    }

    #[test]
    fn allow_with_non_null_deny_reason_is_unavailable() -> Test {
        let c = fake_client()?;
        let mut j = base_allow_json(REQ_ID);
        j["deny_reason"] = serde_json::json!("not_permitted");
        let d = c.validate(parse_response(&j)?, REQ_ID, OP, PHASE, &target());
        assert_eq!(d, Decision::Unavailable);
        Ok(())
    }

    #[test]
    fn deny_with_null_deny_reason_is_unavailable() -> Test {
        let c = fake_client()?;
        let mut j = base_deny_json(REQ_ID);
        j["deny_reason"] = serde_json::json!(null);
        let d = c.validate(parse_response(&j)?, REQ_ID, OP, PHASE, &target());
        assert_eq!(d, Decision::Unavailable);
        Ok(())
    }

    #[test]
    fn allow_with_empty_identity_is_unavailable() -> Test {
        let c = fake_client()?;
        let mut j = base_allow_json(REQ_ID);
        j["user_id"] = serde_json::json!("");
        let d = c.validate(parse_response(&j)?, REQ_ID, OP, PHASE, &target());
        assert_eq!(d, Decision::Unavailable);
        Ok(())
    }

    #[test]
    fn deny_with_non_null_identity_is_unavailable() -> Test {
        let c = fake_client()?;
        let mut j = base_deny_json(REQ_ID);
        j["user_id"] = serde_json::json!("usr_001");
        let d = c.validate(parse_response(&j)?, REQ_ID, OP, PHASE, &target());
        assert_eq!(d, Decision::Unavailable);
        Ok(())
    }

    #[test]
    fn echo_mismatch_request_id_is_unavailable() -> Test {
        let c = fake_client()?;
        let j = base_allow_json("ffffffffffffffffffffffffffffffff");
        // request_id we pass differs from what's in the JSON.
        let d = c.validate(parse_response(&j)?, REQ_ID, OP, PHASE, &target());
        assert_eq!(d, Decision::Unavailable);
        Ok(())
    }

    #[test]
    fn echo_mismatch_operation_is_unavailable() -> Test {
        let c = fake_client()?;
        let j = base_allow_json(REQ_ID);
        let d = c.validate(parse_response(&j)?, REQ_ID, "share.sender.add", PHASE, &target());
        assert_eq!(d, Decision::Unavailable);
        Ok(())
    }

    #[test]
    fn echo_mismatch_phase_is_unavailable() -> Test {
        let c = fake_client()?;
        let j = base_allow_json(REQ_ID);
        let d = c.validate(parse_response(&j)?, REQ_ID, OP, "admission", &target());
        assert_eq!(d, Decision::Unavailable);
        Ok(())
    }

    #[test]
    fn echo_mismatch_target_is_unavailable() -> Test {
        let c = fake_client()?;
        let j = base_allow_json(REQ_ID);
        let different_target = serde_json::json!({"type": "share_sender", "id": "snd_999"});
        let d = c.validate(parse_response(&j)?, REQ_ID, OP, PHASE, &different_target);
        assert_eq!(d, Decision::Unavailable);
        Ok(())
    }

    #[test]
    fn version_mismatch_is_unavailable() -> Test {
        let c = fake_client()?;
        let mut j = base_allow_json(REQ_ID);
        j["version"] = serde_json::json!(2);
        let d = c.validate(parse_response(&j)?, REQ_ID, OP, PHASE, &target());
        assert_eq!(d, Decision::Unavailable);
        Ok(())
    }

    #[test]
    fn auth_installation_mismatch_is_unavailable() -> Test {
        let c = fake_client()?;
        let mut j = base_allow_json(REQ_ID);
        j["auth_installation_id"] = serde_json::json!("lpa_ffffffffffffffffffffffffffffff00");
        let d = c.validate(parse_response(&j)?, REQ_ID, OP, PHASE, &target());
        assert_eq!(d, Decision::Unavailable);
        Ok(())
    }

    #[test]
    fn unknown_field_in_response_is_error() {
        // deny_unknown_fields means serde returns Err; we test JSON with an extra field fails.
        let mut j = base_allow_json(REQ_ID);
        j["extra_field"] = serde_json::json!("surprise");
        let result: Result<AdmissionResponse, _> = serde_json::from_value(j);
        assert!(result.is_err(), "unknown field must be rejected by serde");
    }

    // ── Missing field tests (issue 1) ─────────────────────────────────────────

    fn remove_key(j: &serde_json::Value, key: &str) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        let mut m = j.as_object().ok_or("base JSON must be an object")?.clone();
        m.remove(key);
        Ok(serde_json::to_vec(&m)?)
    }

    #[test]
    fn allow_with_missing_deny_reason_key_is_rejected() -> Test {
        // Absent key ≠ explicit null; parse_response_body must reject it.
        let raw = remove_key(&base_allow_json(REQ_ID), "deny_reason")?;
        assert!(parse_response_body(&raw).is_none(), "missing deny_reason must be rejected");
        Ok(())
    }

    #[test]
    fn deny_with_missing_user_id_key_is_rejected() -> Test {
        let raw = remove_key(&base_deny_json(REQ_ID), "user_id")?;
        assert!(parse_response_body(&raw).is_none(), "missing user_id must be rejected");
        Ok(())
    }

    #[test]
    fn deny_with_missing_device_id_key_is_rejected() -> Test {
        let raw = remove_key(&base_deny_json(REQ_ID), "device_id")?;
        assert!(parse_response_body(&raw).is_none(), "missing device_id must be rejected");
        Ok(())
    }

    #[test]
    fn deny_with_missing_firm_id_key_is_rejected() -> Test {
        let raw = remove_key(&base_deny_json(REQ_ID), "firm_id")?;
        assert!(parse_response_body(&raw).is_none(), "missing firm_id must be rejected");
        Ok(())
    }

    // ── Firm binding check (issue 3) ──────────────────────────────────────────

    #[test]
    fn allow_with_different_firm_id_is_unavailable() -> Test {
        let c = fake_client()?;
        let mut j = base_allow_json(REQ_ID);
        j["firm_id"] = serde_json::json!("firm_other");
        let d = c.validate(parse_response(&j)?, REQ_ID, OP, PHASE, &target());
        assert_eq!(d, Decision::Unavailable);
        Ok(())
    }

    // ── Unknown deny reason (issue 4) ─────────────────────────────────────────

    #[test]
    fn deny_with_unknown_reason_is_unavailable() -> Test {
        let c = fake_client()?;
        let mut j = base_deny_json(REQ_ID);
        j["deny_reason"] = serde_json::json!("some_future_reason");
        let d = c.validate(parse_response(&j)?, REQ_ID, OP, PHASE, &target());
        assert_eq!(d, Decision::Unavailable);
        Ok(())
    }

    #[test]
    fn deny_with_empty_reason_is_unavailable() -> Test {
        let c = fake_client()?;
        let mut j = base_deny_json(REQ_ID);
        j["deny_reason"] = serde_json::json!("");
        let d = c.validate(parse_response(&j)?, REQ_ID, OP, PHASE, &target());
        assert_eq!(d, Decision::Unavailable);
        Ok(())
    }

    #[test]
    fn all_known_deny_reasons_produce_deny() -> Test {
        let c = fake_client()?;
        for reason in DENY_REASONS {
            let mut j = base_deny_json(REQ_ID);
            j["deny_reason"] = serde_json::json!(reason);
            let d = c.validate(parse_response(&j)?, REQ_ID, OP, PHASE, &target());
            assert_eq!(d, Decision::Deny(reason), "reason {reason} should be Deny");
        }
        Ok(())
    }

    // ── Oversized body guard (issue 5) ────────────────────────────────────────

    // These two tests prove body_too_large() — the extracted predicate check() calls before
    // touching the agent. If the guard were removed or bypassed, check() would attempt a
    // network call and return Unavailable via a different path; these tests would still pass.
    // Testing the predicate directly is therefore the only way to prove the guard specifically
    // fires, without introducing a mock agent.
    #[test]
    fn body_too_large_returns_true_for_oversized_input() -> Test {
        let big_token = "x".repeat(5000);
        let t = target();
        let body = build_request_body(AUDIENCE, "lps_00112233445566778899aabbccddeeff", OP, PHASE, &t, &big_token).map_err(|()| "request body")?;
        assert!(body_too_large(&body), "body.len()={} must exceed BODY_LIMIT={BODY_LIMIT}", body.len());
        Ok(())
    }

    #[test]
    fn body_too_large_returns_false_for_normal_input() -> Test {
        let t = target();
        let body = build_request_body(AUDIENCE, "lps_00112233445566778899aabbccddeeff", OP, PHASE, &t, "short_token").map_err(|()| "request body")?;
        assert!(!body_too_large(&body), "normal body.len()={} must not exceed BODY_LIMIT={BODY_LIMIT}", body.len());
        Ok(())
    }

    // ── Typed policy_version / decided_at ─────────────────────────────────────
    // check() maps a `None` from parse_response_body to Decision::Unavailable.

    fn with_field(key: &str, value: serde_json::Value) -> Result<Vec<u8>, serde_json::Error> {
        let mut j = base_allow_json(REQ_ID);
        j[key] = value;
        serde_json::to_vec(&j)
    }

    #[test]
    fn non_integer_policy_version_and_decided_at_are_rejected() -> Test {
        for key in ["policy_version", "decided_at"] {
            for bad in [serde_json::json!("1"), serde_json::json!(null), serde_json::json!({}), serde_json::json!(1.5)] {
                assert!(parse_response_body(&with_field(key, bad.clone())?).is_none(), "{key} = {bad} must be rejected");
            }
        }
        Ok(())
    }

    #[test]
    fn integer_policy_version_and_decided_at_are_accepted() -> Test {
        assert!(parse_response_body(&serde_json::to_vec(&base_allow_json(REQ_ID))?).is_some());
        Ok(())
    }

    #[test]
    fn fresh_request_id_is_32_lowercase_hex() -> Test {
        let id = fresh_request_id().map_err(|()| "request id")?;
        assert_eq!(id.len(), 32);
        assert!(id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
        Ok(())
    }

    // ── No-proxy assertion ────────────────────────────────────────────────────

    #[test]
    fn agent_has_no_proxy() -> Test {
        // Construct a real AdmissionClient and assert that the agent config has no proxy.
        // ureq 3.5 defaults to Proxy::try_from_env(); our builder calls .proxy(None) to
        // override that (contract §transport: "proxy environment variables disabled").
        use std::io::Write;
        let mut cred = tempfile::NamedTempFile::new()?;
        cred.write_all(b"test-credential-token")?;
        let cfg = AdmissionConfig::new(
            "lpa_00112233445566778899aabbccddeeff".to_owned(),
            "https://auth.internal/",
            None,
            cred.path().to_owned(),
            "lps_00112233445566778899aabbccddeeff".to_owned(),
            "firm_abc".to_owned(),
        )
        .map_err(|e| format!("config: {e}"))?;
        let client = AdmissionClient::new(&cfg).map_err(|e| format!("client: {e}"))?;
        assert!(client.agent.config().proxy().is_none(), "proxy must be disabled");
        Ok(())
    }
}
