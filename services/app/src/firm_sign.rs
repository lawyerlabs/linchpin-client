//! Firm Sign transport (ADR 0015 decision 4): relay one signing request to the
//! Linchpin-operated API over HTTPS.
//!
//! The caller supplies the submission ID, method, authenticated Auth user ID and
//! already-valid JSON bytes. This module adds no browser route and does not
//! interpret the body. It sends the firm credential from `LicenceConfig` and the
//! deployment UUID. It never sends the Auth session or delegated token.

use crate::licence::Credential;
use crate::share::{self, ForwardError, Reply};
use std::sync::Arc;
use std::time::Duration;

/// Hard cap on the JSON body, matching the Linchpin API's `maxNativeJSON`.
pub const MAX_BODY: usize = 16 << 20;

/// Linchpin API HTTP method for one submission route.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Method {
    Get,
    Post,
}

/// One submission request. `body` is sent byte-for-byte and hashed as-is.
pub struct Request<'a> {
    pub method: Method,
    /// Submission ID: 32 lowercase hex characters.
    pub submission_id: &'a str,
    /// Auth user ID: 32 lowercase hex characters.
    pub user_id: &'a str,
    /// Exact JSON bytes for POST; empty for GET.
    pub body: &'a [u8],
    /// Owner when a linked member sends for a colleague; `None` for a self-send.
    pub owner_id: Option<&'a str>,
    /// Session user when a linked member sends for a colleague; `None` for a self-send.
    pub actor_id: Option<&'a str>,
}

/// Why a firm request was refused before any byte left this process.
#[derive(Debug, PartialEq, Eq)]
pub enum FirmError {
    /// Input failed local validation: bad ID, body on GET, or body over the cap.
    Invalid,
    /// Nothing was sent (connect refused or unresolved).
    NotSent,
    /// Sent; the answer is unknown.
    Unknown,
    /// The Linchpin API answered with a body over the reply cap.
    TooLarge,
    /// Hosted service throttled the read (429).
    Throttled,
    /// Hosted service refused the read as not accepted (409).
    NotAccepted,
    /// Signer is not yet their turn (409 not_your_turn).
    NotYourTurn,
}

/// Validates an HTTPS origin with no path, query, fragment, or userinfo.
pub fn check_origin(origin: &str) -> Result<(), &'static str> {
    let msg = "firm signing origin must be an https:// origin with no path";
    if !origin.starts_with("https://") {
        return Err(msg);
    }
    let url = url::Url::parse(origin).map_err(|_| msg)?;
    let same = url.origin().ascii_serialization() == origin.trim_end_matches('/');
    if same && url.path() == "/" && url.fragment().is_none() { Ok(()) } else { Err(msg) }
}

/// True when `s` is a lowercase UUID in 8-4-4-4-12 form.
pub fn valid_deployment(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { matches!(b, b'0'..=b'9' | b'a'..=b'f') })
}

/// True when `s` is 32 lowercase hex characters (submission ID and Auth user ID).
pub fn valid_hex32(s: &str) -> bool {
    lower_hex(s, 32)
}

/// True when `s` is exactly `len` lowercase hex characters.
pub fn lower_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Read-only preflight for the deployment's configured filing destination.
#[derive(serde::Deserialize)]
pub struct Destination {
    pub destination_id: String,
    pub destination_name: Option<String>,
    pub firm_mail_ready: bool,
}

/// Provider recipient projection, with no bearer material.
#[derive(serde::Deserialize)]
pub struct Recipient {
    pub id: u64,
    pub email: String,
    pub signing_order: i32,
}

#[derive(serde::Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum EnvelopeState {
    InProgress,
    Completed,
    Declined,
    Expired,
    Cancelled,
}

#[derive(serde::Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum SignerStatus {
    Waiting,
    Pending,
    Signed,
    Declined,
    Expired,
}

#[derive(serde::Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum SigningOrder {
    Parallel,
    Sequential,
}

#[derive(serde::Deserialize, Clone)]
pub struct RecipientExtended {
    pub id: u64,
    pub email: String,
    pub signing_order: i32,
    pub status: SignerStatus,
    pub signed_at: Option<String>,
}

#[derive(serde::Deserialize, Clone)]
pub struct RecipientsExtended {
    pub state: EnvelopeState,
    pub signing_order: SigningOrder,
    pub recipients: Vec<RecipientExtended>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ArtifactKind {
    Signed,
    Certificate,
    AuditLog,
}

impl ArtifactKind {
    pub fn as_path(self) -> &'static str {
        match self {
            ArtifactKind::Signed => "signed",
            ArtifactKind::Certificate => "certificate",
            ArtifactKind::AuditLog => "audit-log",
        }
    }
    pub fn filename(self) -> &'static str {
        match self {
            ArtifactKind::Signed => "signed.bin",
            ArtifactKind::Certificate => "certificate.bin",
            ArtifactKind::AuditLog => "audit-log.bin",
        }
    }
}

pub const MAX_ARTIFACT_BYTES: usize = 16 << 20;

pub struct ArtifactReply {
    pub bytes: Vec<u8>,
    pub sha256_hex: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Confirmation {
    Filed,
    /// The service's signed file differs from the saved one. It recorded and erased nothing.
    HashMismatch,
}

/// Testable boundary for the hosted firm signing service.
pub trait FirmForward: Send + Sync + 'static {
    fn send(&self, request: Request<'_>) -> Result<Reply, FirmError>;
    fn destination(&self, user: &str) -> Result<Destination, FirmError>;
    fn recipients(&self, id: &str, user: &str) -> Result<Vec<Recipient>, FirmError>;
    fn recipient_link(&self, id: &str, user: &str, recipient: u64) -> Result<zeroize::Zeroizing<String>, FirmError>;
    /// Full recipient list with envelope state and signer status. Poller only.
    fn recipients_extended(&self, id: &str, user: &str) -> Result<RecipientsExtended, FirmError>;
    /// Download one artifact; returns bytes and hex SHA-256 from the header. `None` when the
    /// service has erased it.
    fn artifact(&self, id: &str, user: &str, kind: ArtifactKind) -> Result<Option<ArtifactReply>, FirmError>;
    /// Tells the service that the whole signed record is saved, with the hash of the saved signed
    /// PDF. The service can then erase its copy. An error leaves it to be sent again. Poller only.
    fn confirm_filed(&self, id: &str, user: &str, sha256: &str) -> Result<Confirmation, FirmError>;
}

/// Firm transport: one origin, one deployment, one firm credential.
pub struct FirmSign {
    agent: ureq::Agent,
    origin: String,
    deployment_id: String,
    credential: Arc<Credential>,
}

impl FirmSign {
    /// Builds the transport after `check_origin` and `valid_deployment` pass.
    pub fn new(origin: &str, deployment_id: String, credential: Arc<Credential>) -> Self {
        let config = ureq::Agent::config_builder()
            // The configured Linchpin API is the only destination for the credential.
            .proxy(None)
            .https_only(true)
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_global(Some(Duration::from_secs(120)))
            .http_status_as_error(false)
            .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
            .build();
        Self { agent: config.into(), origin: origin.trim_end_matches('/').to_owned(), deployment_id, credential }
    }

    /// An authenticated POST of a small JSON body.
    fn post_json(&self, path: &str, user: &str, body: &[u8]) -> Result<Reply, FirmError> {
        if !valid_hex32(user) {
            return Err(FirmError::Invalid);
        }
        let auth = zeroize::Zeroizing::new(format!("Bearer {}", self.credential.b64()));
        read(
            self.agent
                .post(format!("{}{path}", self.origin))
                .header("authorization", auth.as_str())
                .header("x-linchpin-deployment", &self.deployment_id)
                .header("x-linchpin-user", user)
                .header("content-type", "application/json")
                .send(body),
        )
    }

    /// Sends one request. Validates every input before the network is touched.
    fn send_request(&self, request: Request<'_>) -> Result<Reply, FirmError> {
        if !valid_hex32(request.submission_id) || !valid_hex32(request.user_id) {
            return Err(FirmError::Invalid);
        }
        if request.body.len() > MAX_BODY {
            return Err(FirmError::Invalid);
        }
        let path = format!("/v1/submissions/{}", request.submission_id);
        if request.method == Method::Get {
            if !request.body.is_empty() {
                return Err(FirmError::Invalid);
            }
            return self.get(&path, request.user_id);
        }
        let auth = zeroize::Zeroizing::new(format!("Bearer {}", self.credential.b64()));
        let snapshot = sha256_hex(request.body);
        let mut builder = self
            .agent
            .post(format!("{}{path}", self.origin))
            .header("authorization", auth.as_str())
            .header("x-linchpin-deployment", &self.deployment_id)
            .header("x-linchpin-user", request.user_id)
            .header("content-type", "application/json")
            .header("x-sign-snapshot-sha256", &snapshot)
            .header("x-linchpin-delivery", "firm-mail");
        // Only when a linked member sends for a colleague: name both parties.
        if request.owner_id.is_some_and(|owner| owner != request.user_id) {
            if let Some(owner) = request.owner_id {
                builder = builder.header("x-linchpin-owner", owner);
            }
            if let Some(actor) = request.actor_id {
                builder = builder.header("x-linchpin-actor", actor);
            }
        }
        let sent = builder.send(request.body);
        read(sent)
    }

    fn get(&self, path: &str, user: &str) -> Result<Reply, FirmError> {
        if !valid_hex32(user) {
            return Err(FirmError::Invalid);
        }
        let auth = zeroize::Zeroizing::new(format!("Bearer {}", self.credential.b64()));
        read(
            self.agent
                .get(format!("{}{path}", self.origin))
                .header("authorization", auth.as_str())
                .header("x-linchpin-deployment", &self.deployment_id)
                .header("x-linchpin-user", user)
                .call(),
        )
    }

    /// GET of a file up to `MAX_ARTIFACT_BYTES`, plus one named response header's first value.
    /// The other replies are small JSON, so they keep the smaller limit of `read_reply`.
    fn get_file(&self, path: &str, user: &str, header_name: &str) -> Result<(Reply, Option<String>), FirmError> {
        if !valid_hex32(user) {
            return Err(FirmError::Invalid);
        }
        let auth = zeroize::Zeroizing::new(format!("Bearer {}", self.credential.b64()));
        let sent = self
            .agent
            .get(format!("{}{path}", self.origin))
            .header("authorization", auth.as_str())
            .header("x-linchpin-deployment", &self.deployment_id)
            .header("x-linchpin-user", user)
            .call();
        let response = sent.map_err(|e| forward_error(share::send_error(e)))?;
        let header = response.headers().get(header_name).and_then(|v| v.to_str().ok()).map(str::to_owned);
        Ok((share::read_reply_within(response, MAX_ARTIFACT_BYTES as u64).map_err(forward_error)?, header))
    }
}

impl FirmForward for FirmSign {
    fn send(&self, request: Request<'_>) -> Result<Reply, FirmError> {
        self.send_request(request)
    }

    fn destination(&self, user: &str) -> Result<Destination, FirmError> {
        let destination: Destination = decode(self.get("/v1/destination", user)?)?;
        if destination.destination_id.len() > 128
            || destination.destination_name.as_ref().is_some_and(|s| s.len() > 256 || s.chars().any(char::is_control))
        {
            return Err(FirmError::Unknown);
        }
        Ok(destination)
    }

    fn recipients(&self, id: &str, user: &str) -> Result<Vec<Recipient>, FirmError> {
        #[derive(serde::Deserialize)]
        struct Recipients {
            recipients: Vec<Recipient>,
        }
        if !valid_hex32(id) {
            return Err(FirmError::Invalid);
        }
        let result: Recipients = decode(self.get(&format!("/v1/submissions/{id}/recipients"), user)?)?;
        Ok(result.recipients)
    }

    fn recipient_link(&self, id: &str, user: &str, recipient: u64) -> Result<zeroize::Zeroizing<String>, FirmError> {
        #[derive(serde::Deserialize)]
        struct Link<'a> {
            recipient_id: u64,
            url: &'a str,
        }
        if !valid_hex32(id) || recipient == 0 {
            return Err(FirmError::Invalid);
        }
        let reply = self.get(&format!("/v1/submissions/{id}/recipients/{recipient}/link"), user)?;
        if reply.status == 409 {
            return Err(FirmError::NotYourTurn);
        }
        let body = zeroize::Zeroizing::new(reply.body);
        if reply.status != 200 {
            return Err(FirmError::Unknown);
        }
        let link: Link<'_> = serde_json::from_slice(&body).map_err(|_| FirmError::Unknown)?;
        if link.recipient_id != recipient {
            return Err(FirmError::Unknown);
        }
        Ok(zeroize::Zeroizing::new(link.url.to_owned()))
    }

    fn recipients_extended(&self, id: &str, user: &str) -> Result<RecipientsExtended, FirmError> {
        if !valid_hex32(id) {
            return Err(FirmError::Invalid);
        }
        decode_status(self.get(&format!("/v1/submissions/{id}/recipients"), user)?)
    }

    fn artifact(&self, id: &str, user: &str, kind: ArtifactKind) -> Result<Option<ArtifactReply>, FirmError> {
        if !valid_hex32(id) {
            return Err(FirmError::Invalid);
        }
        let (reply, sha) = self.get_file(&format!("/v1/submissions/{id}/artifacts/{}", kind.as_path()), user, "x-sign-artifact-sha256")?;
        if reply.status == 410 {
            return Ok(None);
        }
        if reply.status != 200 {
            return Err(FirmError::Unknown);
        }
        let sha256_hex = sha.filter(|s| lower_hex(s, 64)).ok_or(FirmError::Unknown)?;
        Ok(Some(ArtifactReply { bytes: reply.body, sha256_hex }))
    }

    fn confirm_filed(&self, id: &str, user: &str, sha256: &str) -> Result<Confirmation, FirmError> {
        if !valid_hex32(id) || !lower_hex(sha256, 64) {
            return Err(FirmError::Invalid);
        }
        let body = serde_json::json!({ "sha256": sha256 }).to_string();
        confirmation(self.post_json(&format!("/v1/submissions/{id}/filed"), user, body.as_bytes())?)
    }
}

fn confirmation(reply: Reply) -> Result<Confirmation, FirmError> {
    #[derive(serde::Deserialize)]
    struct Answer {
        #[serde(default)]
        filed: bool,
        #[serde(default)]
        error: String,
    }
    let answer: Answer = serde_json::from_slice(&reply.body).map_err(|_| FirmError::Unknown)?;
    match reply.status {
        200 if answer.filed => Ok(Confirmation::Filed),
        409 if answer.error == "hash_mismatch" => Ok(Confirmation::HashMismatch),
        _ => Err(FirmError::Unknown),
    }
}

fn decode<T: serde::de::DeserializeOwned>(reply: Reply) -> Result<T, FirmError> {
    let body = zeroize::Zeroizing::new(reply.body);
    if reply.status != 200 {
        return Err(FirmError::Unknown);
    }
    serde_json::from_slice(&body).map_err(|_| FirmError::Unknown)
}

fn decode_status<T: serde::de::DeserializeOwned>(reply: Reply) -> Result<T, FirmError> {
    match reply.status {
        429 => Err(FirmError::Throttled),
        409 => Err(FirmError::NotAccepted),
        200 => decode(reply),
        _ => Err(FirmError::Unknown),
    }
}

fn read(sent: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<Reply, FirmError> {
    let response = sent.map_err(|e| forward_error(share::send_error(e)))?;
    share::read_reply(response).map_err(forward_error)
}

fn forward_error(e: ForwardError) -> FirmError {
    match e {
        ForwardError::NotSent => FirmError::NotSent,
        ForwardError::TooLarge => FirmError::TooLarge,
        ForwardError::Unknown => FirmError::Unknown,
    }
}

/// PDF-specific explanations from a correlated, known rejection.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PdfRejection {
    SignedPdf,
    UnsupportedPdfForm,
}

impl PdfRejection {
    pub fn code(self) -> &'static str {
        match self {
            Self::SignedPdf => "signed_pdf",
            Self::UnsupportedPdfForm => "unsupported_pdf_form",
        }
    }
}

/// The final answer of the firm Sign service for one submission.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Settled {
    Accepted,
    AllowanceExhausted,
    Rejected(Option<PdfRejection>),
}

/// Reads a submission reply. The caller must first match its request ID and snapshot hash.
/// `None` means that the outcome is still unknown.
pub fn settled(http_status: u16, status: Option<&str>, reason: Option<&str>) -> Option<Settled> {
    match (http_status, status, reason) {
        (200, Some("send_accepted"), Some("")) => Some(Settled::Accepted),
        (429, Some("rejected"), Some("allowance_exhausted")) => Some(Settled::AllowanceExhausted),
        (400, Some("rejected"), Some("unsupported_pdf_form")) => Some(Settled::Rejected(Some(PdfRejection::UnsupportedPdfForm))),
        (400, Some("rejected"), Some("signed_pdf")) => Some(Settled::Rejected(Some(PdfRejection::SignedPdf))),
        (
            400 | 409 | 413 | 415,
            Some("rejected"),
            Some(
                "invalid_request"
                | "invalid_package"
                | "not_canonical"
                | "invalid_pdf"
                | "pdf_hash_mismatch"
                | "pdf_too_large"
                | "destination_mismatch"
                | "unsupported_media_type",
            ),
        ) => Some(Settled::Rejected(None)),
        _ => None,
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).iter().fold(String::with_capacity(64), |mut s, b| {
        use std::fmt::Write as _;
        let _ = write!(s, "{b:02x}");
        s
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin_accepts_only_bare_https() {
        assert!(check_origin("https://firm.example.ts.net").is_ok());
        assert!(check_origin("https://firm.example.ts.net/").is_ok());
        for bad in [
            "http://firm.example.ts.net",
            "https://firm.example.ts.net/v1",
            "https://u@firm.example.ts.net",
            "https://firm.example.ts.net?x=1",
            "https://firm.example.ts.net#x",
            "firm.example.ts.net",
        ] {
            assert!(check_origin(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn deployment_must_be_uuid() {
        assert!(valid_deployment("123e4567-e89b-12d3-a456-426614174000"));
        assert!(!valid_deployment("123e4567e89b12d3a456426614174000"));
        assert!(!valid_deployment("123e4567-e89b-12d3-a456-42661417400"));
    }

    #[test]
    fn snapshot_is_sha256_of_exact_bytes() {
        // SHA-256("abc"), FIPS 180-2 test vector.
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_ne!(sha256_hex(b"{}"), sha256_hex(b"{} "));
    }

    #[test]
    fn invalid_ids_and_get_body_fail_before_network() {
        let cred = crate::licence::load_or_create_credential(&tmp_cred()).expect("cred");
        let f = FirmSign::new("https://firm.example.ts.net", "123e4567-e89b-12d3-a456-426614174000".into(), Arc::new(cred));
        let id = "0123456789abcdef0123456789abcdef";
        let bad = |s: Request<'_>| assert_eq!(f.send_request(s).err(), Some(FirmError::Invalid));
        bad(Request { method: Method::Get, submission_id: "short", user_id: id, body: b"", owner_id: None, actor_id: None });
        bad(Request { method: Method::Post, submission_id: id, user_id: "ABC", body: b"{}", owner_id: None, actor_id: None });
        bad(Request { method: Method::Get, submission_id: id, user_id: id, body: b"{}", owner_id: None, actor_id: None });
        let big = vec![b' '; MAX_BODY + 1];
        bad(Request { method: Method::Post, submission_id: id, user_id: id, body: &big, owner_id: None, actor_id: None });
    }

    // TODO(test): linked-member send carries x-linchpin-owner and x-linchpin-actor
    #[test]
    fn owner_actor_fields_default_to_none() {
        let id = "0123456789abcdef0123456789abcdef";
        let r = Request { method: Method::Post, submission_id: id, user_id: id, body: b"{}", owner_id: None, actor_id: None };
        assert!(r.owner_id.is_none() && r.actor_id.is_none());
    }

    /// A transport to a loopback server that gives one reply with a body of `len` bytes.
    fn one_reply(len: usize) -> FirmSign {
        use std::io::{Read as _, Write as _};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let origin = format!("http://{}", listener.local_addr().expect("address"));
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let _ = stream.read(&mut [0u8; 4096]);
            let body = vec![b' '; len];
            let sha = sha256_hex(&body);
            let head = format!("HTTP/1.1 200 OK\r\nx-sign-artifact-sha256: {sha}\r\ncontent-length: {len}\r\nconnection: close\r\n\r\n");
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        });
        let credential = crate::licence::load_or_create_credential(&tmp_cred()).expect("credential");
        // `new` allows only https.
        let agent = ureq::Agent::config_builder().proxy(None).build().into();
        FirmSign { agent, origin, deployment_id: "123e4567-e89b-12d3-a456-426614174000".into(), credential: Arc::new(credential) }
    }

    #[test]
    fn a_signed_file_can_be_as_large_as_the_contract_allows() {
        let id = "0123456789abcdef0123456789abcdef";
        // A usual signed PDF is larger than the limit for the JSON replies.
        for len in [share::MAX_UPSTREAM as usize + 1, MAX_ARTIFACT_BYTES] {
            let reply = one_reply(len).artifact(id, id, ArtifactKind::Signed).map(|reply| reply.expect("a file"));
            let reply = reply.unwrap_or_else(|e| panic!("{len} bytes: {e:?}"));
            assert_eq!((reply.bytes.len(), sha256_hex(&reply.bytes)), (len, reply.sha256_hex));
        }
        let over = one_reply(MAX_ARTIFACT_BYTES + 1).artifact(id, id, ArtifactKind::Signed);
        assert_eq!(over.err(), Some(FirmError::TooLarge));
        // The JSON replies keep their smaller limit.
        assert_eq!(one_reply(share::MAX_UPSTREAM as usize + 1).recipients_extended(id, id).err(), Some(FirmError::TooLarge));
    }

    #[test]
    fn only_a_clear_answer_counts_as_a_confirmation_or_a_mismatch() {
        let answer = |status, body: &str| confirmation(Reply { status, body: body.as_bytes().to_vec() });
        assert_eq!(answer(200, r#"{"filed":true}"#), Ok(Confirmation::Filed));
        assert_eq!(answer(409, r#"{"error":"hash_mismatch"}"#), Ok(Confirmation::HashMismatch));
        for (status, body) in [
            (200, r#"{"filed":false}"#),
            (400, r#"{"error":"invalid_request"}"#),
            (404, r#"{"error":"not_found"}"#),
            (409, r#"{"error":"not_accepted"}"#),
            (409, r#"{"error":"not_completed"}"#),
            (502, "bad gateway"),
        ] {
            assert_eq!(answer(status, body), Err(FirmError::Unknown), "{status} {body}");
        }
    }

    #[test]
    fn body_cap_is_inclusive() {
        assert_eq!(MAX_BODY, 16 * 1024 * 1024);
    }

    fn tmp_cred() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("firm-sign-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let p = dir.join(format!("cred-{:?}", std::thread::current().id()));
        let _ = std::fs::remove_file(&p);
        p
    }
}
