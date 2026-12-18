//! Opt-in loopback development transport. No redirects, proxies, retries or provider token.
use super::{Error, Intent, Reply, Result, Snapshot, State, VerifiedReply, hex, valid_destination};
use sha2::{Digest as _, Sha256};
use std::{net::SocketAddr, time::Duration};
use zeroize::Zeroizing;

#[derive(Clone)]
pub struct DevelopmentService {
    base: String,
    token: Zeroizing<String>,
    destination: String,
    identity: String,
    agent: ureq::Agent,
}
impl DevelopmentService {
    pub fn new(base: &str, token: String, destination: &str) -> Result<Self> {
        let token = Zeroizing::new(token);
        let uri: ureq::http::Uri = base.parse().map_err(|_| Error::Invalid("Use an HTTP loopback signing-service address with an explicit port."))?;
        let address: SocketAddr = uri
            .authority()
            .ok_or(Error::Invalid("The signing-service address has no authority."))?
            .as_str()
            .parse()
            .map_err(|_| Error::Invalid("Development signing requires a literal loopback address and port."))?;
        if uri.scheme_str() != Some("http")
            || !address.ip().is_loopback()
            || address.port() == 0
            || uri.path() != "/"
            || uri.query().is_some()
            || base.contains('#')
        {
            return Err(Error::Invalid("Development signing is restricted to HTTP on a literal loopback address."));
        }
        if token.is_empty() || !token.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"._~+/-=".contains(&byte)) {
            return Err(Error::Invalid("An explicit development caller credential is required."));
        }
        if !valid_destination(destination) {
            return Err(Error::Invalid("Configure an approved filing destination ID."));
        }
        let base = format!("http://{address}");
        let mut binding = Sha256::new();
        for part in [base.as_bytes(), &[0], token.as_bytes(), &[0], destination.as_bytes()] {
            binding.update(part);
        }
        let identity = hex(&binding.finalize());
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .proxy(None)
            .max_idle_connections(0)
            .timeout_global(Some(Duration::from_secs(45)))
            .build()
            .into();
        Ok(Self { base, token, destination: destination.to_owned(), identity, agent })
    }
    /// Call only for the explicit --development-signing mode. The default app reads no credentials.
    pub fn from_env() -> Result<Self> {
        let read = |name| std::env::var(name).map_err(|_| Error::Invalid("Development signing settings are incomplete."));
        Self::new(
            &read("LINCHPIN_SIGN_DEVELOPMENT_URL")?,
            read("LINCHPIN_SIGN_DEVELOPMENT_CALLER_TOKEN")?,
            &read("LINCHPIN_SIGN_DEVELOPMENT_DESTINATION")?,
        )
    }
    pub fn destination(&self) -> &str {
        &self.destination
    }
    pub fn identity(&self) -> &str {
        &self.identity
    }

    /// One initial dispatch only. A restored or already-dispatched intent must use `check`.
    pub fn submit(&self, intent: &mut Intent, snapshot: &Snapshot) -> Result<VerifiedReply> {
        intent.check_service(self)?;
        intent.check_pending()?;
        if intent.state != State::Pending || intent.snapshot_sha256 != snapshot.digest || intent.sha256 != snapshot.pdf_digest {
            return Err(Error::AlreadySubmitted);
        }
        intent.take_dispatch()?;
        // Consume the local permission before a single transport attempt, even when it fails.
        intent.state = State::Unknown;
        let url = format!("{}/v1/submissions/{}", self.base, intent.request_id);
        let response = self
            .agent
            .post(&url)
            .header("Authorization", self.authorization()?)
            .header("X-Sign-Snapshot-SHA256", &snapshot.digest)
            .header("Connection", "close")
            .content_type("application/json")
            .send(snapshot.body.as_slice())
            .map_err(|_| Error::Connection)?;
        self.decode(response, intent)
    }
    /// Read-only: this never creates, saves, distributes, clears or retries a request.
    pub fn check(&self, intent: &Intent) -> Result<VerifiedReply> {
        intent.check_service(self)?;
        let url = format!("{}/v1/submissions/{}", self.base, intent.request_id);
        let response = self
            .agent
            .get(&url)
            .header("Authorization", self.authorization()?)
            .header("Connection", "close")
            .call()
            .map_err(|_| Error::Connection)?;
        self.decode(response, intent)
    }
    fn authorization(&self) -> Result<ureq::http::HeaderValue> {
        let mut header: ureq::http::HeaderValue =
            format!("Bearer {}", self.token.as_str()).parse().map_err(|_| Error::Invalid("The development caller credential is invalid."))?;
        header.set_sensitive(true);
        Ok(header)
    }
    fn decode(&self, mut response: ureq::http::Response<ureq::Body>, intent: &Intent) -> Result<VerifiedReply> {
        let status = response.status().as_u16();
        if status == 401 || status == 403 {
            return Err(Error::Unauthorized);
        }
        let types = response.headers().get_all("content-type");
        if types.iter().count() != 1
            || !types
                .iter()
                .next()
                .and_then(|value| value.to_str().ok())
                .is_some_and(|value| value.split(';').next().is_some_and(|kind| kind.trim().eq_ignore_ascii_case("application/json")))
        {
            return Err(Error::Protocol);
        }
        let bytes = response.body_mut().with_config().limit(8192).read_to_vec().map_err(|_| Error::Protocol)?;
        let answer = Reply::verify(&bytes, intent)?;
        match answer.state {
            State::Accepted if status == 200 || status == 201 => Ok(answer),
            State::Unknown if status == 200 || status == 502 => Ok(answer),
            State::Rejected if matches!(status, 200 | 400 | 409 | 413 | 415 | 422 | 429 | 503) => Ok(answer),
            _ => Err(Error::Protocol),
        }
    }
}
