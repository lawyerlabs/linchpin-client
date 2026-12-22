//! Streamable-HTTP [`Transport`] for the I/O-free `linchpin-mcp-client`
//! core (lawyerlabs/linchpin-libs).
//!
//! One JSON-RPC POST per call, to exactly the server named in the
//! request. Replies may be plain JSON or an SSE stream; the first
//! JSON-RPC payload wins. The per-server `timeout` bounds the whole
//! request. There is no retry and no fallback: a failure is
//! [`ClientError::Unavailable`], never a call to another server and
//! never a fabricated response.

#![forbid(unsafe_code)]

use linchpin_mcp_client::{
    AuthKind, ClientError, ServerConfig, Transport, build_request, parse_response_body,
};
use serde_json::Value;
use std::sync::atomic::{AtomicU64, Ordering};

/// HTTP transport for the MCP client core. Stateless apart from the
/// JSON-RPC request id counter; safe to share.
#[derive(Debug, Default)]
pub struct HttpTransport {
    next_id: AtomicU64,
}

impl HttpTransport {
    pub fn new() -> Self {
        Self {
            next_id: AtomicU64::new(1),
        }
    }
}

impl Transport for HttpTransport {
    fn request(
        &self,
        server: &ServerConfig,
        credential: Option<&str>,
        method: &str,
        params: Value,
    ) -> Result<Value, ClientError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let body = serde_json::to_string(&build_request(id, method, params))
            .map_err(|e| ClientError::Unavailable(format!("encode request: {e}")))?;

        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(server.timeout))
            .max_redirects(0)
            .build()
            .into();
        let mut req = agent
            .post(&server.endpoint)
            .header("Accept", "application/json, text/event-stream")
            .header("Content-Type", "application/json");
        if let Some(cred) = credential {
            match server.auth {
                AuthKind::Bearer => {
                    req = req.header("Authorization", &format!("Bearer {cred}"));
                }
                AuthKind::HeaderKey => {
                    if let Some(name) = &server.header_name {
                        req = req.header(name.as_str(), cred);
                    }
                }
                AuthKind::None => {}
            }
        }
        let resp = req
            .send(body)
            .map_err(|e| ClientError::Unavailable(format!("request failed: {e}")))?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(ClientError::Unavailable(format!("HTTP {status}")));
        }
        let text = resp
            .into_body()
            .read_to_string()
            .map_err(|e| ClientError::Unavailable(format!("read response: {e}")))?;
        parse_response_body(&text)
            .ok_or_else(|| ClientError::Unavailable("no JSON-RPC payload in response".into()))
    }
}
