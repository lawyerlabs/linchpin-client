//! HTTPS calls to the service with strict share-v1 decoding. Every answer is either the expected
//! status with a body that parses strictly and validates, or a valid share-v1 error body.
//! Anything else is `Protocol`: the bridge fails closed.

use crate::error::{ClientError, Result};
use crate::server::ServerUrl;
use linchpin_share_workflow::strict_json;
use linchpin_share_workflow::wire::ErrorBody;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::time::Duration;

/// The largest JSON answer the bridge reads.
const MAX_JSON: u64 = 1024 * 1024;
/// How long one call may take, end to end.
const CALL_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Method {
    Get,
    Post,
    Put,
    Delete,
}

pub(crate) struct Transport {
    agent: ureq::Agent,
    server: ServerUrl,
}

impl Transport {
    pub(crate) fn new(server: ServerUrl) -> Self {
        let tls = ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
        let config = ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).timeout_global(Some(CALL_TIMEOUT)).tls_config(tls);
        // ServerUrl permits plain HTTP only for a literal loopback address.
        // Keep local test traffic on this machine, even with a proxy configured.
        let config = if server.as_str().starts_with("http://") { config.proxy(None) } else { config };
        Self { agent: config.build().into(), server }
    }

    /// Sends `body` as JSON (or nothing) and decodes the answer. `expect` lists the statuses
    /// that mean success.
    pub(crate) fn json<B: Serialize, T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        authorization: Option<&str>,
        body: Option<&B>,
        expect: &[u16],
    ) -> Result<T> {
        let (status, bytes) = self.send(method, path, authorization, json_body(body)?)?;
        if expect.contains(&status) {
            return strict_json::from_slice::<T>(&bytes).map_err(|_| ClientError::Protocol);
        }
        Err(error_from(status, &bytes))
    }

    /// Like `json`, for answers with no body (`204`).
    pub(crate) fn empty<B: Serialize>(&self, method: Method, path: &str, authorization: Option<&str>, body: Option<&B>) -> Result<()> {
        let (status, bytes) = self.send(method, path, authorization, json_body(body)?)?;
        match status {
            204 if bytes.is_empty() => Ok(()),
            204 => Err(ClientError::Protocol),
            _ => Err(error_from(status, &bytes)),
        }
    }

    /// Uploads raw bytes, such as one part of one object. Success is exactly `204`; the body is
    /// ignored.
    pub(crate) fn put_bytes(&self, path: &str, authorization: &str, bytes: &[u8]) -> Result<()> {
        let mut response = self.call(Method::Put, path, Some(authorization), Some(("application/octet-stream", bytes.to_vec())))?;
        let status = response.status().as_u16();
        let body = Self::body(&mut response, MAX_JSON)?;
        match status {
            204 => Ok(()),
            _ => Err(error_from(status, &body)),
        }
    }

    /// Downloads exactly `len` bytes. Any other status, or any other body length, fails closed.
    pub(crate) fn get_bytes(&self, path: &str, authorization: &str, len: u64) -> Result<Vec<u8>> {
        let mut response = self.call(Method::Get, path, Some(authorization), None)?;
        let status = response.status().as_u16();
        if status != 200 {
            let body = Self::body(&mut response, MAX_JSON)?;
            return Err(error_from(status, &body));
        }
        // One byte more than wanted, so an answer that is too long is seen, not truncated.
        let bytes = Self::body(&mut response, len.saturating_add(1))?;
        if bytes.len() as u64 != len {
            return Err(ClientError::Protocol);
        }
        Ok(bytes)
    }

    /// Sends the request (a body with its content type, or nothing) and returns the raw answer.
    fn call(
        &self,
        method: Method,
        path: &str,
        authorization: Option<&str>,
        body: Option<(&str, Vec<u8>)>,
    ) -> Result<ureq::http::Response<ureq::Body>> {
        let url = self.server.join(path);
        let response = match (method, body) {
            (Method::Get, _) => with_auth(self.agent.get(&url), authorization).call(),
            (Method::Delete, _) => with_auth(self.agent.delete(&url), authorization).call(),
            (Method::Post, None) => with_auth(self.agent.post(&url), authorization).send_empty(),
            (Method::Post, Some((kind, bytes))) => with_auth(self.agent.post(&url), authorization).content_type(kind).send(bytes.as_slice()),
            (Method::Put, None) => with_auth(self.agent.put(&url), authorization).send_empty(),
            (Method::Put, Some((kind, bytes))) => with_auth(self.agent.put(&url), authorization).content_type(kind).send(bytes.as_slice()),
        };
        response.map_err(|e| {
            log::warn!("share service call failed: {}", error_kind(&e));
            ClientError::Transport
        })
    }

    /// The answer's body, at most `limit` bytes.
    fn body(response: &mut ureq::http::Response<ureq::Body>, limit: u64) -> Result<Vec<u8>> {
        response.body_mut().with_config().limit(limit).read_to_vec().map_err(|_| ClientError::Protocol)
    }

    /// Sends a request and reads its answer, at most MAX_JSON bytes.
    fn send(&self, method: Method, path: &str, authorization: Option<&str>, body: Option<(&str, Vec<u8>)>) -> Result<(u16, Vec<u8>)> {
        let mut response = self.call(method, path, authorization, body)?;
        let status = response.status().as_u16();
        let bytes = Self::body(&mut response, MAX_JSON)?;
        Ok((status, bytes))
    }
}

/// The JSON bytes of an optional request body.
fn json_body<B: Serialize>(body: Option<&B>) -> Result<Option<(&'static str, Vec<u8>)>> {
    match body {
        None => Ok(None),
        Some(body) => serde_json::to_vec(body).map(|bytes| Some(("application/json", bytes))).map_err(|_| ClientError::InvalidInput),
    }
}

fn with_auth<Any>(request: ureq::RequestBuilder<Any>, authorization: Option<&str>) -> ureq::RequestBuilder<Any> {
    match authorization {
        Some(value) => request.header("authorization", value),
        None => request,
    }
}

/// The share-v1 error in a non-success answer, or `Protocol` when the answer is not one.
fn error_from(status: u16, bytes: &[u8]) -> ClientError {
    match strict_json::from_slice::<ErrorBody>(bytes) {
        Ok(body) if body.validate().is_ok() && body.error.status() == status => {
            ClientError::Service { code: body.error, attempts_remaining: body.attempts_remaining }
        }
        _ => ClientError::Protocol,
    }
}

/// A short label for a transport failure, with no URL, header or body in it.
fn error_kind(e: &ureq::Error) -> &'static str {
    match e {
        ureq::Error::Io(_) => "io",
        ureq::Error::Timeout(_) => "timeout",
        ureq::Error::HostNotFound => "host not found",
        ureq::Error::ConnectionFailed => "connection failed",
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) => "tls",
        _ => "other",
    }
}
