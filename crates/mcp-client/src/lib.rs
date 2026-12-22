//! Server-agnostic outbound MCP client.
//!
//! One client for every external MCP server (SignalX, LegalX, Canlii, …).
//! Servers differ only in registry entry, credential provider, and tool
//! allowlist — never in client code. Admission runs before any transport,
//! the allowlist runs before any `tools/call`, and every outcome is a
//! typed value: unavailable and denied are explicit, never substituted
//! with a local or placeholder result.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

/// Which credential kind a server uses. The provider supplies the actual
/// secret at call time; secrets never live in the registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuthKind {
    /// OAuth 2.1 bearer token (e.g. SignalX, LegalX via Logto).
    Bearer,
    /// Server-specific header key (e.g. Canlii `X-CanLII-Token`).
    HeaderKey,
    /// No credential (local/unauthenticated probe only).
    None,
}

/// A server entry. `header_name` is required iff `auth == HeaderKey`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ServerConfig {
    pub id: String,
    pub endpoint: String,
    pub auth: AuthKind,
    pub header_name: Option<String>,
    pub timeout: Duration,
    /// Tools this app may call on this server. Empty = fail closed.
    pub allowlist: BTreeSet<String>,
}

impl ServerConfig {
    pub fn validate(&self) -> Result<(), ClientError> {
        if self.id.is_empty() || self.endpoint.is_empty() {
            return Err(ClientError::Registry("server id and endpoint must be non-empty"));
        }
        if self.auth == AuthKind::HeaderKey && self.header_name.as_deref().unwrap_or("").is_empty() {
            return Err(ClientError::Registry("HeaderKey servers need a header_name"));
        }
        Ok(())
    }
}

/// Supplies a credential for a server at call time. Implementations read
/// from the platform secret store; they return `Unavailable` when no
/// credential exists rather than inventing one.
pub trait CredentialProvider {
    fn credential(&self, server: &ServerConfig) -> Result<String, ClientError>;
}

/// Admission decision for one agent acting for one staff member.
/// `Unavailable` fails closed, same as `Denied`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admission {
    Allowed,
    Denied,
    Unavailable,
}

pub trait AdmissionGate {
    fn check(&self, agent: &str, staff: &str) -> Admission;
}

/// Fail-closed default: no gate configured means nobody is admitted.
#[derive(Debug, Default)]
pub struct DenyAllGate;

impl AdmissionGate for DenyAllGate {
    fn check(&self, _agent: &str, _staff: &str) -> Admission {
        Admission::Denied
    }
}

/// Typed outcome of every client operation. No variant is a success
/// unless it carries a real server result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientError {
    /// Unknown server id, or invalid registry entry.
    Registry(&'static str),
    /// Admission refused before transport.
    Denied,
    /// Admission state unknown; fail closed.
    AdmissionUnavailable,
    /// Tool not in the server's allowlist.
    ToolDenied(String),
    /// Credential missing or provider failed.
    NoCredential,
    /// Transport/protocol failure; the server did not answer usefully.
    Unavailable(String),
    /// Server returned a JSON-RPC error.
    ServerError(String),
}

/// A real tool result, attributed to its server and tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProvenancedResult {
    pub server_id: String,
    pub tool: String,
    pub result: Value,
    pub fetched_at: DateTime<Utc>,
}

/// One tool as advertised by `tools/list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolInfo {
    pub name: String,
    pub description: Option<String>,
}

/// Transport: sends one JSON-RPC request, returns the parsed response.
/// Implementations must not retry into a different server or fabricate
/// responses on failure.
pub trait Transport {
    fn request(&self, server: &ServerConfig, credential: Option<&str>, method: &str, params: Value) -> Result<Value, ClientError>;
}

/// Streamable-HTTP transport (POST JSON-RPC; accepts JSON or SSE bodies).
pub struct HttpTransport;

impl Transport for HttpTransport {
    fn request(&self, server: &ServerConfig, credential: Option<&str>, method: &str, params: Value) -> Result<Value, ClientError> {
        let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(server.timeout)).build().into();
        let mut req = agent.post(&server.endpoint).header("content-type", "application/json").header("accept", "application/json, text/event-stream");
        if let Some(cred) = credential {
            match server.auth {
                AuthKind::Bearer => {
                    req = req.header("authorization", &format!("Bearer {cred}"));
                }
                AuthKind::HeaderKey => {
                    if let Some(name) = &server.header_name {
                        req = req.header(name, cred);
                    }
                }
                AuthKind::None => {}
            }
        }
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        let resp = req.send(body.to_string()).map_err(|e| ClientError::Unavailable(format!("{method} transport failed: {e}")))?;
        let text = resp.into_body().read_to_string().map_err(|e| ClientError::Unavailable(format!("{method} body read failed: {e}")))?;
        let parsed = parse_response_body(&text).ok_or_else(|| ClientError::Unavailable(format!("{method} unparseable response")))?;
        if let Some(err) = parsed.get("error") {
            return Err(ClientError::ServerError(err.to_string()));
        }
        parsed.get("result").cloned().ok_or_else(|| ClientError::Unavailable(format!("{method} response had no result")))
    }
}

/// Extract the first JSON-RPC payload from a plain JSON or SSE body.
fn parse_response_body(text: &str) -> Option<Value> {
    if let Ok(v) = serde_json::from_str::<Value>(text.trim()) {
        return Some(v);
    }
    for line in text.lines() {
        if let Some(data) = line.strip_prefix("data:")
            && let Ok(v) = serde_json::from_str::<Value>(data.trim())
        {
            return Some(v);
        }
    }
    None
}

pub struct McpClient<T: Transport, C: CredentialProvider, G: AdmissionGate> {
    servers: BTreeMap<String, ServerConfig>,
    transport: T,
    credentials: C,
    gate: G,
}

impl<T: Transport, C: CredentialProvider, G: AdmissionGate> McpClient<T, C, G> {
    pub fn new(servers: Vec<ServerConfig>, transport: T, credentials: C, gate: G) -> Result<Self, ClientError> {
        let mut map = BTreeMap::new();
        for s in servers {
            s.validate()?;
            if map.insert(s.id.clone(), s).is_some() {
                return Err(ClientError::Registry("duplicate server id"));
            }
        }
        Ok(Self { servers: map, transport, credentials, gate })
    }

    fn config(&self, server_id: &str) -> Result<&ServerConfig, ClientError> {
        self.servers.get(server_id).ok_or(ClientError::Registry("unknown server"))
    }

    fn authorize(&self, server_id: &str, agent: &str, staff: &str) -> Result<&ServerConfig, ClientError> {
        match self.gate.check(agent, staff) {
            Admission::Allowed => {}
            Admission::Denied => return Err(ClientError::Denied),
            Admission::Unavailable => return Err(ClientError::AdmissionUnavailable),
        }
        self.config(server_id)
    }

    fn credential_for(&self, server: &ServerConfig) -> Result<Option<String>, ClientError> {
        if server.auth == AuthKind::None {
            return Ok(None);
        }
        Ok(Some(self.credentials.credential(server)?))
    }

    pub fn initialize(&self, server_id: &str, agent: &str, staff: &str) -> Result<Value, ClientError> {
        let server = self.authorize(server_id, agent, staff)?;
        let cred = self.credential_for(server)?;
        self.transport.request(
            server,
            cred.as_deref(),
            "initialize",
            json!({
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": { "name": "linchpin-mcp-client", "version": "0.1.0" }
            }),
        )
    }

    pub fn list_tools(&self, server_id: &str, agent: &str, staff: &str) -> Result<Vec<ToolInfo>, ClientError> {
        let server = self.authorize(server_id, agent, staff)?;
        let cred = self.credential_for(server)?;
        let resp = self.transport.request(server, cred.as_deref(), "tools/list", json!({}))?;
        let tools =
            resp.get("tools").and_then(Value::as_array).ok_or_else(|| ClientError::Unavailable("tools/list result had no tools array".into()))?;
        tools
            .iter()
            .map(|t| {
                Ok(ToolInfo {
                    name: t.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
                    description: t.get("description").and_then(Value::as_str).map(str::to_string),
                })
            })
            .collect::<Result<Vec<_>, ClientError>>()
            .map_err(|_| ClientError::Unavailable("tools/list entry missing name".into()))
    }

    pub fn call_tool(&self, server_id: &str, tool: &str, args: Value, agent: &str, staff: &str) -> Result<ProvenancedResult, ClientError> {
        let server = self.authorize(server_id, agent, staff)?;
        if !server.allowlist.contains(tool) {
            return Err(ClientError::ToolDenied(tool.to_string()));
        }
        let cred = self.credential_for(server)?;
        let result = self.transport.request(server, cred.as_deref(), "tools/call", json!({ "name": tool, "arguments": args }))?;
        Ok(ProvenancedResult { server_id: server_id.to_string(), tool: tool.to_string(), result, fetched_at: Utc::now() })
    }
}
