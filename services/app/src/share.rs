//! Browser Share (#279): proxy to Share's private staff listener.
//!
//! Two traits keep the network out of tests. `ShareExchange` trades the
//! session cookie for a `linchpin:share:staff` token; `ShareForward` sends one
//! request to the staff listener. The token never leaves this process.

use axum::body::Bytes;
use linchpin_auth_client::{Result as AuthResult, Secret, Server, Trust, session_bridge::SessionBridge};
use sha2::{Digest, Sha256};
use std::io::{ErrorKind, Write as _};
use std::path::Path;
use std::time::Duration;

pub const AUDIENCE: &str = "linchpin:share:staff";
/// Share's upstream response bound; larger answers become 502. The same shared number that
/// bounds a sender list, so a bounded list is never refused here.
pub const MAX_UPSTREAM: u64 = linchpin_share_workflow::wire::MAX_SHARE_LIST_BYTES as u64;
/// Largest module file (matches `ee/services/share` viewer loader).
const MAX_MODULE_FILE: u64 = 16 * 1024 * 1024;

/// Session exchange for `linchpin:share:staff`.
pub trait ShareExchange: Send + Sync + 'static {
    /// Returns the delegated bearer token for one proxied request.
    fn delegate(&self, session: Secret) -> AuthResult<Secret>;
}

impl ShareExchange for SessionBridge {
    fn delegate(&self, session: Secret) -> AuthResult<Secret> {
        self.exchange(session).map(|d| d.token)
    }
}

/// One request to Share's staff listener.
pub struct Upstream {
    pub method: Method,
    /// Path under the staff origin, e.g. `/staff/v1/shares`.
    pub path: String,
    pub content_type: &'static str,
    pub bearer: String,
    /// More headers for a POST. The staff plugin pages use them.
    pub headers: Vec<(&'static str, String)>,
    pub body: axum::body::Bytes,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Method {
    Get,
    Post,
    Put,
    Delete,
}

/// Share's answer, status and body, with the body already bounded.
pub struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
}

/// Why a forward produced no reply.
#[derive(Debug, PartialEq, Eq)]
pub enum ForwardError {
    /// Nothing was sent: connect failed or name unresolved.
    NotSent,
    /// The request was sent; the answer is unknown.
    Unknown,
    /// Share answered, but the body is over `MAX_UPSTREAM`.
    TooLarge,
}

/// Sends one request to Share's staff listener.
pub trait ShareForward: Send + Sync + 'static {
    fn forward(&self, request: Upstream) -> Result<Reply, ForwardError>;
}

/// Production forwarder: ureq 3.5 over loopback http, redirects off.
pub struct HttpForward {
    agent: ureq::Agent,
    origin: String,
    limit: u64,
}

impl HttpForward {
    pub fn new(origin: &str) -> Self {
        Self::with_limit(origin, MAX_UPSTREAM)
    }

    /// As `new`, for another loopback service with its own reply bound.
    pub fn with_limit(origin: &str, limit: u64) -> Self {
        Self::with_timeout(origin, limit, Duration::from_secs(120))
    }

    /// A loopback service whose requests can take longer than Share's default.
    pub fn with_timeout(origin: &str, limit: u64, timeout: Duration) -> Self {
        let config = ureq::Agent::config_builder()
            // Loopback only: ignore HTTP_PROXY/ALL_PROXY from the environment.
            .proxy(None)
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(5)))
            .timeout_global(Some(timeout))
            .build();
        Self { agent: config.into(), origin: origin.trim_end_matches('/').to_owned(), limit }
    }
}

impl ShareForward for HttpForward {
    fn forward(&self, request: Upstream) -> Result<Reply, ForwardError> {
        let uri = format!("{}{}", self.origin, request.path);
        let auth = format!("Bearer {}", request.bearer);
        let sent = match request.method {
            Method::Post => {
                let mut post = self.agent.post(&uri).header("authorization", &auth).header("content-type", request.content_type);
                for (name, value) in &request.headers {
                    post = post.header(*name, value);
                }
                post.send(&request.body[..])
            }
            Method::Put => self.agent.put(&uri).header("authorization", &auth).header("content-type", request.content_type).send(&request.body[..]),
            Method::Get => self.agent.get(&uri).header("authorization", &auth).call(),
            Method::Delete => self.agent.delete(&uri).header("authorization", &auth).call(),
        };
        read_reply_within(sent.map_err(send_error)?, self.limit)
    }
}

/// Maps a failed send to a forward error. Shared with `firm_sign`.
pub(crate) fn send_error(e: ureq::Error) -> ForwardError {
    match e {
        ureq::Error::Timeout(ureq::Timeout::Connect) | ureq::Error::ConnectionFailed | ureq::Error::HostNotFound => ForwardError::NotSent,
        // A refused or unroutable connect fails before any byte is written.
        ureq::Error::Io(e) if matches!(e.kind(), ErrorKind::ConnectionRefused | ErrorKind::AddrNotAvailable) => ForwardError::NotSent,
        _ => ForwardError::Unknown,
    }
}

/// Reads a reply body up to `MAX_UPSTREAM`. Shared with `firm_sign`.
pub(crate) fn read_reply(response: ureq::http::Response<ureq::Body>) -> Result<Reply, ForwardError> {
    read_reply_within(response, MAX_UPSTREAM)
}

/// Reads a reply body up to `limit` bytes. Shared with `firm_sign`.
pub(crate) fn read_reply_within(mut response: ureq::http::Response<ureq::Body>, limit: u64) -> Result<Reply, ForwardError> {
    let status = response.status().as_u16();
    if response.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok()).is_some_and(|len| len > limit) {
        return Err(ForwardError::TooLarge);
    }
    // ureq refuses a body that reaches its limit, so allow one byte more and check here.
    let body = response.body_mut().with_config().limit(limit + 1).read_to_vec().map_err(|e| match e {
        ureq::Error::BodyExceedsLimit(_) => ForwardError::TooLarge,
        _ => ForwardError::Unknown,
    })?;
    if body.len() as u64 > limit {
        return Err(ForwardError::TooLarge);
    }
    Ok(Reply { status, body })
}

/// Real session exchange: a bridge for the Share staff audience.
pub fn bridge(server: Server, credential: Secret, installation: &str) -> AuthResult<SessionBridge> {
    bridge_with_trust(server, credential, installation, &Trust::Platform)
}

pub fn bridge_with_trust(server: Server, credential: Secret, installation: &str, trust: &Trust) -> AuthResult<SessionBridge> {
    SessionBridge::new(server, trust, credential, AUDIENCE, installation)
}

/// Validates `staff_origin`: `http://` plus a literal loopback IP and port, root path only.
pub fn check_staff_origin(origin: &str) -> Result<(), &'static str> {
    if is_loopback_origin(origin) { Ok(()) } else { Err("share.staff_origin must be an http:// loopback IP address and port") }
}

/// `http://` plus a literal loopback IP and port, root path only.
pub fn is_loopback_origin(origin: &str) -> bool {
    // `SocketAddr` parses only literal IPs, so a hostname is refused here.
    origin
        .strip_prefix("http://")
        .map(|authority| authority.strip_suffix('/').unwrap_or(authority))
        .and_then(|authority| authority.parse::<std::net::SocketAddr>().ok())
        .is_some_and(|address| address.ip().is_loopback())
}

/// Validates `public_origin`: `https://` host with no path, or loopback http.
pub fn check_public_origin(origin: &str) -> Result<(), &'static str> {
    let msg = "share.public_origin must be an https:// origin with no path";
    if origin.starts_with("https://") {
        // A valid origin serialises back to itself: no userinfo, path, query, fragment or bad port.
        let url = url::Url::parse(origin).map_err(|_| msg)?;
        let same = url.origin().ascii_serialization() == origin.trim_end_matches('/');
        return if same && url.path() == "/" { Ok(()) } else { Err(msg) };
    }
    let loopback = origin.strip_prefix("http://").and_then(|r| r.parse::<std::net::SocketAddr>().ok()).is_some_and(|s| s.ip().is_loopback());
    if loopback { Ok(()) } else { Err(msg) }
}

/// Loads `<stem>.js` and `<stem>_bg.wasm` (Share and Sign modules). Refuses a missing, empty or oversized file, or a
/// wasm without the module magic. Errors name the file and never quote its contents.
pub struct ModuleFiles {
    pub js: ModuleFile,
    pub wasm: ModuleFile,
}

/// One module file, with its compressed form and a tag of its content. Both are made once, when the app starts.
pub struct ModuleFile {
    plain: Bytes,
    gzip: Bytes,
    tag: String,
}

impl ModuleFile {
    pub fn plain(&self) -> Bytes {
        self.plain.clone()
    }
    pub fn gzip(&self) -> Bytes {
        self.gzip.clone()
    }
    /// A weak entity tag, as `ETag` and `If-None-Match` write it.
    pub fn tag(&self) -> &str {
        &self.tag
    }
    pub fn new(plain: Vec<u8>) -> std::io::Result<Self> {
        let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gzip.write_all(&plain)?;
        let digest: String = Sha256::digest(&plain).iter().map(|b| format!("{b:02x}")).collect();
        Ok(Self { gzip: gzip.finish()?.into(), tag: format!("W/\"{digest}\""), plain: plain.into() })
    }
}

impl ModuleFiles {
    pub fn load(dir: &Path, stem: &str) -> Result<Self, String> {
        let js = read_module(&dir.join(format!("{stem}.js")))?;
        let wasm_path = dir.join(format!("{stem}_bg.wasm"));
        let wasm = read_module(&wasm_path)?;
        if !wasm.starts_with(b"\0asm") {
            return Err(format!("{} is not a WebAssembly module", wasm_path.display()));
        }
        let file = |bytes| ModuleFile::new(bytes).map_err(|e| format!("cannot compress the {stem} module: {}", e.kind()));
        Ok(Self { js: file(js)?, wasm: file(wasm)? })
    }
}

fn read_module(path: &Path) -> Result<Vec<u8>, String> {
    let size = std::fs::metadata(path).map_err(|e| format!("cannot read {}: {}", path.display(), e.kind()))?.len();
    if size == 0 {
        return Err(format!("{} is empty", path.display()));
    }
    if size > MAX_MODULE_FILE {
        return Err(format!("{} is over 16 MiB", path.display()));
    }
    std::fs::read(path).map_err(|e| format!("cannot read {}: {}", path.display(), e.kind()))
}

/// Share id: 22 characters of `[A-Za-z0-9_-]`.
pub fn valid_id(s: &str) -> bool {
    s.len() == 22 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Object or part index: decimal u32, at most 10 digits.
pub fn valid_index(s: &str) -> bool {
    !s.is_empty() && s.len() <= 10 && s.bytes().all(|b| b.is_ascii_digit()) && s.parse::<u32>().is_ok()
}
