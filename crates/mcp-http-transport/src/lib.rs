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
    direct_limit: Option<u64>,
}

impl Default for HttpTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpTransport {
    pub fn new() -> Self {
        Self { next_id: AtomicU64::new(1), sessions: Mutex::new(HashMap::new()), direct_limit: None }
    }

    /// A bounded direct connection to a host-admitted endpoint. Ignore environment proxies.
    pub fn direct(max_body_bytes: u64) -> Self {
        Self { direct_limit: Some(max_body_bytes), ..Self::new() }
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
        let config = ureq::Agent::config_builder().timeout_global(Some(server.timeout)).max_redirects(0);
        let config = if self.direct_limit.is_some() { config.proxy(None) } else { config };
        let agent: ureq::Agent = config.build().into();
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
        if self.direct_limit.is_some() {
            req = req.header("MCP-Protocol-Version", "2025-03-26");
        }
        if let Some(sid) = session {
            req = req.header("Mcp-Session-Id", sid);
        }
        let resp = req.send(body.to_string()).map_err(|e| ClientError::Unavailable(format!("request failed: {e}")))?;
        let status = resp.status().as_u16();
        let session_id = resp.headers().get("mcp-session-id").and_then(|v| v.to_str().ok()).map(str::to_string);
        if self.direct_limit.is_some()
            && session_id.as_ref().is_some_and(|sid| sid.is_empty() || sid.len() > 128 || !sid.bytes().all(|b| b.is_ascii_graphic()))
        {
            return Err(ClientError::Unavailable("invalid session id".into()));
        }
        let mut body = resp.into_body();
        let text = match self.direct_limit {
            Some(limit) => body.with_config().limit(limit).read_to_string(),
            None => body.read_to_string(),
        }
        .map_err(|e| ClientError::Unavailable(format!("read response: {e}")))?;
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
        if let Some(sid) = &session_id
            && let Ok(mut sessions) = self.sessions.lock()
        {
            sessions.insert(server.id.clone(), sid.clone());
        }
        let parsed = parse_response_body(&text).ok_or_else(|| ClientError::Unavailable("no JSON-RPC payload in response".into()))?;
        if self.direct_limit.is_some()
            && (parsed.get("jsonrpc").and_then(Value::as_str) != Some("2.0") || parsed.get("id").and_then(Value::as_u64) != Some(id))
        {
            return Err(ClientError::Unavailable("unexpected JSON-RPC response".into()));
        }
        if method == "initialize" && (session_id.is_some() || self.direct_limit.is_some()) {
            let (s, _, _) = self.post(server, credential, r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#, session_id.as_deref())?;
            if !(200..300).contains(&s) {
                return Err(ClientError::Unavailable(format!("notifications/initialized: HTTP {s}")));
            }
        }
        Ok(parsed)
    }
}
