//! Outbound firm-template Assistant calls. The browser receives no connection credentials.
pub mod screen;

use std::time::Duration;

use linchpin_auth_client::{Secret, Server};
use serde_json::Value;
use ureq::http::StatusCode;

const REPLY_LIMIT: u64 = 16 * 1024 * 1024;

pub enum Request<'a> {
    Upload { name: &'a str, docx: &'a [u8] },
    Read,
    Message(Value),
    Accept(Value),
    Cancel,
}

pub struct Reply {
    pub status: StatusCode,
    pub body: Value,
}

/// The hosted boundary is replaceable by a synthetic service in integration tests.
pub trait Hosted: Send + Sync {
    fn call(&self, id: &str, request: Request<'_>) -> Option<Reply>;
}

pub struct Client {
    http: ureq::Agent,
    server: Server,
    deployment: String,
    credential: Secret,
}

impl Client {
    pub fn new(server: Server, deployment: String, credential: Secret) -> Self {
        let http = ureq::Agent::config_builder()
            .proxy(None)
            .https_only(true)
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_global(Some(Duration::from_secs(180)))
            .http_status_as_error(false)
            .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
            .build()
            .into();
        Self { http, server, deployment, credential }
    }
}

impl Hosted for Client {
    fn call(&self, id: &str, request: Request<'_>) -> Option<Reply> {
        if !valid_uuid(id) {
            return None;
        }
        let authorization = format!("Bearer {}", self.credential.expose());
        let uri = format!("{}v1/conversions/{id}", self.server.as_str());
        let suffix = if matches!(request, Request::Message(_)) { "messages" } else { "accept" };
        let mut reply = match request {
            Request::Upload { name, docx } => self
                .http
                .put(&uri)
                .query("name", name)
                .header("authorization", &authorization)
                .header("x-linchpin-deployment", &self.deployment)
                .header("content-type", "application/vnd.openxmlformats-officedocument.wordprocessingml.document")
                .send(docx),
            Request::Read => self.http.get(&uri).header("authorization", &authorization).header("x-linchpin-deployment", &self.deployment).call(),
            Request::Message(body) | Request::Accept(body) => self
                .http
                .post(format!("{uri}/{suffix}"))
                .header("authorization", &authorization)
                .header("x-linchpin-deployment", &self.deployment)
                .header("content-type", "application/json")
                .send(serde_json::to_vec(&body).ok()?),
            Request::Cancel => self
                .http
                .delete(&uri)
                .config()
                .timeout_global(Some(Duration::from_secs(10)))
                .build()
                .header("authorization", &authorization)
                .header("x-linchpin-deployment", &self.deployment)
                .call(),
        }
        .ok()?;
        let status = reply.status();
        let body = if status == StatusCode::NO_CONTENT {
            Value::Null
        } else {
            let bytes = reply.body_mut().with_config().limit(REPLY_LIMIT).read_to_vec().ok()?;
            serde_json::from_slice(&bytes).ok()?
        };
        Some(Reply { status, body })
    }
}

pub fn valid_uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { matches!(b, b'0'..=b'9' | b'a'..=b'f') })
}
