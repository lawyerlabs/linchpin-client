use linchpin_mcp_client::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn server(id: &str, auth: AuthKind, allow: &[&str]) -> ServerConfig {
    ServerConfig {
        id: id.into(),
        endpoint: format!("https://example.test/{id}/mcp"),
        auth,
        header_name: if auth == AuthKind::HeaderKey { Some("X-CanLII-Token".into()) } else { None },
        timeout: Duration::from_secs(10),
        allowlist: allow.iter().map(|s| s.to_string()).collect(),
    }
}

struct FakeTransport {
    calls: Arc<Mutex<Vec<(String, String)>>>,
}
impl Transport for FakeTransport {
    fn request(&self, server: &ServerConfig, _cred: Option<&str>, method: &str, _params: Value) -> Result<Value, ClientError> {
        self.calls.lock().unwrap().push((server.id.clone(), method.to_string()));
        if method == "tools/list" { Ok(json!({"tools": [{"name": "get_case", "description": "metadata"}]})) } else { Ok(json!({"ok": true})) }
    }
}

struct MapCreds(BTreeMap<String, String>);
impl CredentialProvider for MapCreds {
    fn credential(&self, server: &ServerConfig) -> Result<String, ClientError> {
        self.creds_get(server)
    }
}
impl MapCreds {
    fn creds_get(&self, server: &ServerConfig) -> Result<String, ClientError> {
        self.0.get(&server.id).cloned().ok_or(ClientError::NoCredential)
    }
}

struct AllowOne {
    agent: String,
    staff: String,
}
impl AdmissionGate for AllowOne {
    fn check(&self, agent: &str, staff: &str) -> Admission {
        if agent == self.agent && staff == self.staff { Admission::Allowed } else { Admission::Denied }
    }
}

fn client(_result: Value) -> (McpClient<FakeTransport, MapCreds, AllowOne>, Arc<Mutex<Vec<(String, String)>>>) {
    let mut creds = BTreeMap::new();
    creds.insert("canlii".into(), "k".into());
    let calls = Arc::new(Mutex::new(Vec::new()));
    let client = McpClient::new(
        vec![server("canlii", AuthKind::HeaderKey, &["get_case"]), server("legalx", AuthKind::Bearer, &["search"])],
        FakeTransport { calls: Arc::clone(&calls) },
        MapCreds(creds),
        AllowOne { agent: "agent-1".into(), staff: "staff-a".into() },
    )
    .unwrap();
    (client, calls)
}

#[test]
fn admitted_call_returns_provenanced_result() {
    let (c, _calls) = client(json!({}));
    let r = c.call_tool("canlii", "get_case", json!({}), "agent-1", "staff-a").unwrap();
    assert_eq!(r.server_id, "canlii");
    assert_eq!(r.tool, "get_case");
}

#[test]
fn unadmitted_agent_refused_before_transport() {
    let (c, calls) = client(json!({}));
    assert_eq!(c.call_tool("canlii", "get_case", json!({}), "agent-1", "staff-b").unwrap_err(), ClientError::Denied);
    assert!(calls.lock().unwrap().is_empty(), "no transport call on denial");
}

#[test]
fn tool_outside_allowlist_refused() {
    let (c, _calls) = client(json!({}));
    assert!(matches!(c.call_tool("canlii", "list_cases", json!({}), "agent-1", "staff-a").unwrap_err(), ClientError::ToolDenied(_)));
}

#[test]
fn unknown_server_is_registry_error() {
    let (c, _calls) = client(json!({}));
    assert!(matches!(c.call_tool("nope", "get_case", json!({}), "agent-1", "staff-a").unwrap_err(), ClientError::Registry(_)));
}

#[test]
fn missing_credential_is_explicit_not_fabricated() {
    // legalx has no credential in the map.
    let (c, _calls) = client(json!({}));
    assert_eq!(c.call_tool("legalx", "search", json!({}), "agent-1", "staff-a").unwrap_err(), ClientError::NoCredential);
}

#[test]
fn deny_all_gate_refuses_everything() {
    let c = McpClient::new(
        vec![server("canlii", AuthKind::HeaderKey, &["get_case"])],
        FakeTransport { calls: Arc::new(Mutex::new(Vec::new())) },
        MapCreds(BTreeMap::new()),
        DenyAllGate,
    )
    .unwrap();
    assert_eq!(c.initialize("canlii", "agent-1", "staff-a").unwrap_err(), ClientError::Denied);
}

#[test]
fn list_tools_parses_advertised_tools() {
    let (c, _calls) = client(json!({}));
    let tools = c.list_tools("canlii", "agent-1", "staff-a").unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].name, "get_case");
}

#[test]
fn header_key_server_without_header_name_rejected() {
    let mut s = server("canlii", AuthKind::HeaderKey, &[]);
    s.header_name = None;
    assert!(s.validate().is_err());
}
