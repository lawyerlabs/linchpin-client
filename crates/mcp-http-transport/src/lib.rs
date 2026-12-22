//! Streamable-HTTP [`Transport`] for the I/O-free `linchpin-mcp-client`
//! core (lawyerlabs/linchpin-libs).
//!
//! One JSON-RPC POST per call, to exactly the server named in the
//! request. Replies may be plain JSON or an SSE stream; the first
//! JSON-RPC payload wins. The per-server `timeout` bounds the whole
//! request. There is no retry and no fallback: a failure is
//! [`ClientError::Unavailable`], never a call to another server and
//! never a fabricated response.
//!
//! Session handling: servers that issue an `Mcp-Session-Id` on
//! `initialize` require it on subsequent requests, and require a
//! `notifications/initialized` before other methods. The transport
//! captures the session id from response headers, sends it on later
//! requests to the same server, and sends `notifications/initialized`
//! immediately after a successful `initialize`.

#![forbid(unsafe_code)]

use linchpin_mcp_client::{AuthKind, ClientError, ServerConfig, Transport, build_request, parse_response_body};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

/// HTTP transport for the MCP client core. Tracks one session per
/// server id; safe to share.
#[derive(Debug)]
pub struct HttpTransport {
    next_id: AtomicU64,
    sessions: Mutex<HashMap<String, String>>,
}

impl Default for HttpTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpTransport {
    pub fn new() -> Self {
        Self { next_id: AtomicU64::new(1), sessions: Mutex::new(HashMap::new()) }
    }

    fn session_for(&self, server_id: &str) -> Option<String> {
        self.sessions.lock().ok().and_then(|s| s.get(server_id).cloned())
    }

    fn post(
        &self,
        server: &ServerConfig,
        credential: Option<&str>,
        body: &str,
        session: Option<&str>,
    ) -> Result<(u16, Option<String>, String), ClientError> {
        let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(server.timeout)).max_redirects(0).build().into();
        let mut req = agent.post(&server.endpoint).header("Accept", "application/json, text/event-stream").header("Content-Type", "application/json");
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
        if let Some(sid) = session {
            req = req.header("Mcp-Session-Id", sid);
        }
        let resp = req.send(body.to_string()).map_err(|e| ClientError::Unavailable(format!("request failed: {e}")))?;
        let status = resp.status().as_u16();
        let session_id = resp.headers().get("mcp-session-id").and_then(|v| v.to_str().ok()).map(str::to_string);
        let text = resp.into_body().read_to_string().map_err(|e| ClientError::Unavailable(format!("read response: {e}")))?;
        Ok((status, session_id, text))
    }
}

impl Transport for HttpTransport {
    fn request(&self, server: &ServerConfig, credential: Option<&str>, method: &str, params: Value) -> Result<Value, ClientError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let body = serde_json::to_string(&build_request(id, method, params)).map_err(|e| ClientError::Unavailable(format!("encode request: {e}")))?;
        let (status, session_id, text) = self.post(server, credential, &body, self.session_for(&server.id).as_deref())?;
        if !(200..300).contains(&status) {
            return Err(ClientError::Unavailable(format!("HTTP {status}")));
        }
        if let Some(sid) = &session_id {
            if let Ok(mut sessions) = self.sessions.lock() {
                sessions.insert(server.id.clone(), sid.clone());
            }
        }
        let parsed = parse_response_body(&text).ok_or_else(|| ClientError::Unavailable("no JSON-RPC payload in response".into()))?;
        if method == "initialize" {
            if let Some(sid) = &session_id {
                let (s, _, _) = self.post(server, credential, r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#, Some(sid))?;
                if !(200..300).contains(&s) {
                    return Err(ClientError::Unavailable(format!("notifications/initialized: HTTP {s}")));
                }
            }
        }
        Ok(parsed)
    }
}
