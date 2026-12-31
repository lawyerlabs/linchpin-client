//! Annual licence delivery: activate by code, fetch by credential (#311).
//!
//! `LicenceAuthority` abstracts the two licensing operations so tests can stub
//! them without touching the network.  The credential is a 32-byte random
//! secret kept server-side in a Zeroizing buffer. Bundle activation sends its
//! SHA-256 hex digest. Bundle fetch and the module routes send
//! its base64url encoding. Neither the credential nor the code is ever logged
//! or included in a response body.
//!
//! # Wire protocol (authority contract, implemented by the peer)
//!
//! ## `POST /v1/bundle/activate`
//! Request JSON: `{"deployment":"<uuid>","code":"<code>","credential_sha256":"<64 lower hex>"}`
//! → 200 `{"receipt":"…","revision":N,"expires_at":N}`; 403 code invalid;
//!   409 not renewable / ceiling / `credential mismatch`; 429; 503.
//!
//! ## `POST /v1/bundle/receipt`
//! Request JSON: `{"deployment":"<uuid>","credential":"<base64url no-pad of 32 bytes>"}`
//! → 200 same shape; 403 unknown/wrong/unbound (one indistinguishable refusal);
//!   409 revoked or moved; 429; 503.

use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

// ── types ─────────────────────────────────────────────────────────────────────

/// Returned by a successful authority call.
#[derive(Clone)]
pub struct Receipt {
    /// Opaque receipt string forwarded verbatim to `PlanExchange::activate`.
    pub receipt: String,
    /// Monotonic revision counter from the authority.
    pub revision: u64,
    /// Unix timestamp when this entitlement expires.
    pub expires_at: i64,
}

impl std::fmt::Debug for Receipt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Receipt").field("receipt", &"[redacted]").field("revision", &self.revision).field("expires_at", &self.expires_at).finish()
    }
}

/// All error cases the authority can return.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LicenceError {
    /// Code was refused (403 on activate).
    CodeRefused,
    /// Deployment not linked / credential not recognised (403 on fetch).
    NotLinked,
    /// Credential mismatch (409 body contains "credential mismatch").
    CredentialMismatch,
    /// Not renewable / ceiling reached / revoked or moved (409 other).
    NotRenewable,
    /// Rate limited (429).
    RateLimited,
    /// Authority unreachable or returned an unexpected response (5xx / parse).
    Unavailable,
}

/// Testable abstraction over the licensing authority.
pub trait LicenceAuthority: Send + Sync + 'static {
    /// Activate a licence by one-time code. Sends `credential_sha256` only
    /// (never the code or credential in the response body).
    fn activate_code(&self, code: &str) -> Result<Receipt, LicenceError>;
    /// Fetch the current receipt using the deployment credential.
    fn fetch(&self) -> Result<Receipt, LicenceError>;
    /// Module routes send the base64url credential, including on activation.
    fn activate_module(&self, module: Module, code: &str) -> Result<Receipt, LicenceError>;
    fn fetch_module(&self, module: Module) -> Result<Receipt, LicenceError>;
}

/// Only an LP2 receipt with a future `expires_at` entitles sequential
/// sending. The envelope version and key-ID prefix are checked without
/// logging or verifying the receipt itself; the authority is reached over
/// HTTPS with the deployment credential.
pub fn receipt_entitled(receipt: &Receipt, now: i64) -> bool {
    is_lp2(&receipt.receipt) && receipt.expires_at > now
}

pub(crate) fn is_lp2(receipt: &str) -> bool {
    let mut segments = receipt.split('.');
    segments.next() == Some("LP2") && segments.next().is_some_and(|key_id| key_id.starts_with("lp2-") && !key_id.starts_with("lm1-"))
}

/// The modules that an administrator can activate on the External Plugins pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Module {
    ExternalPlugins,
    Draft,
    Finance,
    Chat,
    Time,
}

impl Module {
    /// Name in the licensing service's routes.
    fn name(self) -> &'static str {
        match self {
            Self::ExternalPlugins => "external_plugins",
            Self::Draft => "draft",
            Self::Finance => "finance",
            Self::Chat => "chat",
            Self::Time => "time",
        }
    }
}

// ── credential management ─────────────────────────────────────────────────────

/// Holds the credential bytes and the pre-computed SHA-256 hex digest and
/// base64url encoding; all three are kept only in this struct.
pub struct Credential {
    /// Raw 32 bytes, zeroed on drop.
    _raw: Zeroizing<[u8; 32]>,
    /// First 16 hex chars of SHA-256(raw) for display ("fingerprint").
    pub fingerprint: String,
    /// Lower-hex SHA-256 of raw, for `credential_sha256` in activate calls.
    sha256_hex: String,
    /// base64url no-pad of raw, for `credential` in fetch calls.
    b64: Zeroizing<String>,
}

impl Credential {
    /// Build from raw bytes.
    fn from_raw(raw: [u8; 32]) -> Self {
        use base64::Engine as _;
        let hash = Sha256::digest(raw);
        let sha256_hex = bytes_to_hex(hash.as_slice());
        let fingerprint = sha256_hex[..16].to_owned();
        let b64 = Zeroizing::new(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw));
        Self { _raw: Zeroizing::new(raw), fingerprint, sha256_hex, b64 }
    }

    pub fn sha256_hex(&self) -> &str {
        &self.sha256_hex
    }

    pub fn b64(&self) -> &str {
        &self.b64
    }
}

fn bytes_to_hex(b: &[u8]) -> String {
    b.iter().fold(String::with_capacity(b.len() * 2), |mut s, byte| {
        use std::fmt::Write as _;
        let _ = write!(s, "{byte:02x}");
        s
    })
}

/// Load or create the credential file.
///
/// - Absent → generate 32 random bytes, write as base64url no-pad with mode
///   0600 (`create_new`; never overwrites).
/// - Present → read and decode; reject wrong length or (on Unix) permissions
///   wider than 0600.
pub fn load_or_create_credential(path: &std::path::Path) -> Result<Credential, String> {
    if path.exists() { load_credential(path) } else { create_credential(path) }
}

fn create_credential(path: &std::path::Path) -> Result<Credential, String> {
    let mut raw = [0u8; 32];
    getrandom::fill(&mut raw).map_err(|e| format!("getrandom: {e}"))?;

    use base64::Engine as _;
    let encoded = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw);

    // Create with mode 0600, never overwrite.
    write_0600(path, encoded.as_bytes()).map_err(|e| format!("cannot create credential file {}: {e}", path.display()))?;

    Ok(Credential::from_raw(raw))
}

#[cfg(unix)]
pub(crate) fn write_0600(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?.write_all(data)
}

#[cfg(not(unix))]
pub(crate) fn write_0600(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    std::fs::OpenOptions::new().write(true).create_new(true).open(path)?.write_all(data)
}

/// Load a previously provisioned credential without creating or replacing state.
pub fn load_credential(path: &std::path::Path) -> Result<Credential, String> {
    // On Unix, reject permissions wider than 0600.
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        let meta = std::fs::metadata(path).map_err(|e| format!("cannot stat credential file: {e}"))?;
        let mode = meta.mode() & 0o777;
        if mode & !0o600 != 0 {
            return Err(format!("credential file {} has permissions {:04o}; must be 0600 or narrower", path.display(), mode));
        }
    }
    let data = {
        use std::io::Read as _;
        let f = std::fs::File::open(path).map_err(|e| format!("cannot open credential file: {e}"))?;
        let mut buf = Vec::new();
        f.take(128).read_to_end(&mut buf).map_err(|e| format!("cannot read credential file: {e}"))?;
        buf
    };
    let text = std::str::from_utf8(&data).map_err(|_| "credential file is not valid UTF-8".to_owned())?.trim();
    use base64::Engine as _;
    let raw_vec = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(text).map_err(|_| "credential file is not valid base64url".to_owned())?;
    let raw: [u8; 32] = raw_vec.try_into().map_err(|_| "credential file must decode to exactly 32 bytes".to_owned())?;
    Ok(Credential::from_raw(raw))
}

// ── HTTP implementation ───────────────────────────────────────────────────────

const RESPONSE_LIMIT: u64 = 65_536;

fn make_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .max_redirects(0)
        .timeout_connect(Some(std::time::Duration::from_secs(10)))
        .timeout_global(Some(std::time::Duration::from_secs(30)))
        .http_status_as_error(false)
        .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
        .build()
        .into()
}

/// Concrete `LicenceAuthority` that speaks to the licensing origin over HTTPS.
pub struct HttpLicenceAuthority {
    origin: String,
    deployment_id: String,
    credential: Credential,
    agent: ureq::Agent,
}

impl HttpLicenceAuthority {
    pub fn new(origin: String, deployment_id: String, credential: Credential) -> Self {
        Self { origin, deployment_id, credential, agent: make_agent() }
    }
}

impl LicenceAuthority for HttpLicenceAuthority {
    fn activate_code(&self, code: &str) -> Result<Receipt, LicenceError> {
        // credential_sha256 is sent; the credential itself is not.
        let body = serde_json::json!({
            "deployment": self.deployment_id,
            "code": code,
            "credential_sha256": self.credential.sha256_hex(),
        })
        .to_string();
        let url = format!("{}/v1/bundle/activate", self.origin);
        match self.agent.post(&url).header("Content-Type", "application/json").send(body.as_str()) {
            Ok(mut resp) => {
                let status = resp.status().as_u16();
                let rb = resp.body_mut().with_config().limit(RESPONSE_LIMIT).read_to_string().map_err(|_| LicenceError::Unavailable)?;
                match status {
                    200 => parse_receipt(&rb),
                    403 => Err(LicenceError::CodeRefused),
                    409 => {
                        // Detect credential mismatch by body content.
                        if rb.contains("credential mismatch") { Err(LicenceError::CredentialMismatch) } else { Err(LicenceError::NotRenewable) }
                    }
                    429 => Err(LicenceError::RateLimited),
                    _ => Err(LicenceError::Unavailable),
                }
            }
            Err(_) => Err(LicenceError::Unavailable),
        }
    }

    fn fetch(&self) -> Result<Receipt, LicenceError> {
        let body = serde_json::json!({
            "deployment": self.deployment_id,
            "credential": self.credential.b64(),
        })
        .to_string();
        let url = format!("{}/v1/bundle/receipt", self.origin);
        match self.agent.post(&url).header("Content-Type", "application/json").send(body.as_str()) {
            Ok(mut resp) => {
                let status = resp.status().as_u16();
                let rb = resp.body_mut().with_config().limit(RESPONSE_LIMIT).read_to_string().map_err(|_| LicenceError::Unavailable)?;
                match status {
                    200 => parse_receipt(&rb),
                    // 403 is one indistinguishable refusal for fetch.
                    403 => Err(LicenceError::NotLinked),
                    409 => Err(LicenceError::NotRenewable),
                    429 => Err(LicenceError::RateLimited),
                    _ => Err(LicenceError::Unavailable),
                }
            }
            Err(_) => Err(LicenceError::Unavailable),
        }
    }
    fn activate_module(&self, module: Module, code: &str) -> Result<Receipt, LicenceError> {
        self.module_request(module, Some(code))
    }

    fn fetch_module(&self, module: Module) -> Result<Receipt, LicenceError> {
        self.module_request(module, None)
    }
}

impl HttpLicenceAuthority {
    fn module_request(&self, module: Module, code: Option<&str>) -> Result<Receipt, LicenceError> {
        let mut body = serde_json::json!({"deployment": self.deployment_id, "credential": self.credential.b64()});
        if let Some(code) = code {
            body["code"] = serde_json::json!(code);
        }
        let action = if code.is_some() { "activate" } else { "receipt" };
        let url = format!("{}/v1/module/{}/{action}", self.origin, module.name());
        let mut response =
            self.agent.post(&url).header("Content-Type", "application/json").send(body.to_string()).map_err(|_| LicenceError::Unavailable)?;
        match response.status().as_u16() {
            200 => {
                let raw = response.body_mut().with_config().limit(RESPONSE_LIMIT).read_to_string().map_err(|_| LicenceError::Unavailable)?;
                parse_receipt(&raw)
            }
            403 if code.is_some() => Err(LicenceError::CodeRefused),
            403 => Err(LicenceError::NotLinked),
            409 => Err(LicenceError::NotRenewable),
            429 => Err(LicenceError::RateLimited),
            _ => Err(LicenceError::Unavailable),
        }
    }
}

fn parse_receipt(body: &str) -> Result<Receipt, LicenceError> {
    #[derive(serde::Deserialize)]
    struct Raw {
        receipt: String,
        revision: u64,
        expires_at: i64,
    }
    serde_json::from_str::<Raw>(body)
        .map(|r| Receipt { receipt: r.receipt, revision: r.revision, expires_at: r.expires_at })
        .map_err(|_| LicenceError::Unavailable)
}

// ── user-facing message rendering ─────────────────────────────────────────────

/// A human message for each error state shown on the admin page.
pub fn licence_error_message(e: LicenceError) -> &'static str {
    match e {
        LicenceError::CodeRefused => "The licence code was refused. Check the code and try again.",
        LicenceError::NotLinked => "No licence is available for this deployment yet. Enter a licence code, or ask support to link this deployment.",
        LicenceError::CredentialMismatch => "This deployment is linked to a different licence credential. Contact support.",
        LicenceError::NotRenewable => {
            "This licence cannot be renewed or fetched here: it was revoked, moved, or has reached the five-year limit. Contact support."
        }
        LicenceError::RateLimited => "Too many requests. Wait a moment and try again.",
        LicenceError::Unavailable => "The licensing service is unavailable. Check the connection and try again.",
    }
}

#[cfg(test)]
mod receipt_tests {
    use super::*;

    fn receipt(envelope: &str, expires_at: i64) -> Receipt {
        Receipt { receipt: envelope.to_owned(), revision: 1, expires_at }
    }

    #[test]
    fn lp2_unexpired_is_entitled() {
        assert!(receipt_entitled(&receipt("LP2.lp2-key.payload.sig", 2_000), 1_000));
    }

    #[test]
    fn non_lp2_or_expired_is_not_entitled() {
        assert!(!receipt_entitled(&receipt("LP1.other.payload.sig", 2_000), 1_000));
        assert!(!receipt_entitled(&receipt("LP2.lm1-key.payload.sig", 2_000), 1_000));
        assert!(!receipt_entitled(&receipt("LP2.lp2-key.payload.sig", 1_000), 1_000));
        assert!(!receipt_entitled(&receipt("garbage", 2_000), 1_000));
    }
}
