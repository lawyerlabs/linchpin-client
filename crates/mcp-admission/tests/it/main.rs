use chrono::{Duration, Utc};
use linchpin_mcp_admission::{AdmissionRegistry, AuditEvent, ByokStore, RegistryGate};
use linchpin_mcp_client::{Admission, AdmissionGate, AuthKind, ClientError, CredentialProvider, ServerConfig, Transport};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration as StdDuration;

fn server(id: &str) -> ServerConfig {
    ServerConfig {
        id: id.into(),
        endpoint: "http://127.0.0.1:9/mcp".into(),
        auth: AuthKind::HeaderKey,
        header_name: Some("X-Api-Key".into()),
        timeout: StdDuration::from_secs(5),
        allowlist: BTreeSet::from(["research".into()]),
    }
}

/// Transport that never succeeds; a call would surface as Unavailable.
#[derive(Default)]
struct CountingTransport;
impl Transport for CountingTransport {
    fn request(&self, _s: &ServerConfig, _c: Option<&str>, _m: &str, _p: Value) -> Result<Value, ClientError> {
        Err(ClientError::Unavailable("synthetic down".into()))
    }
}

#[test]
fn admitted_for_a_refused_for_b_before_transport() {
    let reg = Arc::new(AdmissionRegistry::new());
    reg.grant("agent-1", "staff-a", "admin-1", None);
    let transport = CountingTransport::default();
    let client = linchpin_mcp_client::McpClient::new(vec![server("legalx")], transport, ByokStore::new(), RegistryGate::new(reg.clone())).unwrap();
    // staff-a: admission passes, then NoCredential (no key) — still zero transport calls.
    assert_eq!(client.initialize("legalx", "agent-1", "staff-a"), Err(ClientError::NoCredential));
    // staff-b: denied before transport.
    assert_eq!(client.initialize("legalx", "agent-1", "staff-b"), Err(ClientError::Denied));
    // NoCredential (not Unavailable) above proves credential lookup
    // ran before transport; the counting transport would have
    // returned Unavailable if it had been called.
}

#[test]
fn revoked_refused_next_attempt_and_expired_refused() {
    let reg = Arc::new(AdmissionRegistry::new());
    reg.grant("agent-1", "staff-a", "admin-1", None);
    let gate = RegistryGate::new(reg.clone());
    assert_eq!(gate.check("agent-1", "staff-a"), Admission::Allowed);
    assert!(reg.revoke("agent-1", "staff-a"));
    assert_eq!(gate.check("agent-1", "staff-a"), Admission::Denied);
    reg.grant("agent-2", "staff-a", "admin-1", Some(Utc::now() - Duration::hours(1)));
    assert_eq!(gate.check("agent-2", "staff-a"), Admission::Denied);
    assert_eq!(gate.check("unknown", "staff-a"), Admission::Denied);
}

#[test]
fn byok_per_user_missing_and_removed_is_no_credential() {
    let store = ByokStore::new();
    store.set_key("staff-a", "legalx", "key-a");
    store.set_key("staff-b", "legalx", "key-b");
    assert_eq!(store.credential(&server("legalx"), "staff-a").unwrap(), "key-a");
    assert_eq!(store.credential(&server("legalx"), "staff-c"), Err(ClientError::NoCredential));
    assert!(store.remove_key("staff-a", "legalx"));
    assert_eq!(store.credential(&server("legalx"), "staff-a"), Err(ClientError::NoCredential));
    assert_eq!(store.credential(&server("legalx"), "staff-b").unwrap(), "key-b");
}

#[test]
fn audit_event_carries_only_gate2_fields() {
    let reg = AdmissionRegistry::new();
    reg.record_audit(AuditEvent {
        timestamp: Utc::now(),
        agent_id: "agent-1".into(),
        staff_member_id: "staff-a".into(),
        server: "legalx".into(),
        decision: "denied".into(),
        reason: "not admitted".into(),
    });
    let serialized = serde_json::to_string(&reg.audit_events()[0]).unwrap();
    assert!(!serialized.contains("key"), "audit must never contain credentials");
    assert!(serialized.contains("\"server\":\"legalx\""));
}

#[test]
fn list_shows_grants_and_revokes() {
    let reg = AdmissionRegistry::new();
    reg.grant("agent-1", "staff-a", "admin-1", None);
    reg.grant("agent-1", "staff-b", "admin-1", None);
    reg.revoke("agent-1", "staff-b");
    let list = reg.list();
    assert_eq!(list.len(), 2);
    assert!(list.iter().any(|r| r.staff_member_id == "staff-a" && r.revoked_at.is_none()));
    assert!(list.iter().any(|r| r.staff_member_id == "staff-b" && r.revoked_at.is_some()));
}

/// Full stack: McpClient + HttpTransport (real HTTP) + RegistryGate + ByokStore
/// against a local fake MCP server. Proves transport, admission-before-
/// transport, and per-user BYOK header injection together. This is the
/// local synthetic; the real-server V1 check still needs a live endpoint
/// and key (Gate 1).
#[test]
fn full_stack_admitted_call_over_http_with_byok_header() {
    use linchpin_mcp_http_transport::HttpTransport;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let n = stream.read(&mut chunk).unwrap();
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&buf[..pos]);
                let len: usize = headers
                    .lines()
                    .find(|l| l.to_ascii_lowercase().starts_with("content-length:"))
                    .and_then(|l| l.split(':').nth(1))
                    .and_then(|v| v.trim().parse().ok())
                    .unwrap_or(0);
                if buf.len() >= pos + 4 + len {
                    break;
                }
            }
        }
        let request = String::from_utf8_lossy(&buf).to_string();
        let body = r#"{"jsonrpc":"2.0","id":1,"result":{"content":[{"type":"text","text":"synthetic-ok"}]}}"#;
        write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}", body.len(), body)
            .unwrap();
        request
    });

    let reg = Arc::new(AdmissionRegistry::new());
    reg.grant("agent-1", "staff-a", "admin-1", None);
    let store = ByokStore::new();
    store.set_key("staff-a", "signalx", "staff-a-key");
    let client = linchpin_mcp_client::McpClient::new(
        vec![ServerConfig {
            id: "signalx".into(),
            endpoint: format!("http://{addr}/mcp"),
            auth: AuthKind::HeaderKey,
            header_name: Some("X-Api-Key".into()),
            timeout: StdDuration::from_secs(5),
            allowlist: BTreeSet::from(["research".into()]),
        }],
        HttpTransport::new(),
        store,
        RegistryGate::new(reg),
    )
    .unwrap();

    let result = client.call_tool("signalx", "research", json!({"q": "x"}), "agent-1", "staff-a").unwrap();
    assert_eq!(result.server_id, "signalx");
    assert_eq!(result.tool, "research");
    let request = handle.join().unwrap();
    assert!(request.contains("x-api-key: staff-a-key") || request.contains("X-Api-Key: staff-a-key"), "BYOK header missing: {request}");
    assert!(request.contains("\"tools/call\""), "expected tools/call envelope: {request}");
}

/// Live exercise only: initialize + tools/list against a real server
/// with a static bearer from the environment. Skipped unless
/// MCP_LIVE_URL and MCP_LIVE_TOKEN are set.
#[test]
fn live_server_initialize_and_list_tools() {
    let (Ok(url), Ok(token)) = (std::env::var("MCP_LIVE_URL"), std::env::var("MCP_LIVE_TOKEN")) else {
        eprintln!("skipping live test: MCP_LIVE_URL/MCP_LIVE_TOKEN not set");
        return;
    };
    use linchpin_mcp_http_transport::HttpTransport;
    let reg = Arc::new(AdmissionRegistry::new());
    reg.grant("agent-live", "staff-live", "admin", None);
    let store = ByokStore::new();
    store.set_key("staff-live", "live", &token);
    let client = linchpin_mcp_client::McpClient::new(
        vec![ServerConfig {
            id: "live".into(),
            endpoint: url,
            auth: AuthKind::Bearer,
            header_name: None,
            timeout: StdDuration::from_secs(20),
            allowlist: BTreeSet::from(["*".into()]),
        }],
        HttpTransport::new(),
        store,
        RegistryGate::new(reg),
    )
    .unwrap();
    let init = client.initialize("live", "agent-live", "staff-live").expect("initialize failed");
    assert!(init.is_object(), "initialize result not an object: {init}");
    let tools = client.list_tools("live", "agent-live", "staff-live").expect("tools/list failed");
    assert!(!tools.is_empty(), "server returned no tools");
    eprintln!("live OK: {} tools listed", tools.len());
}
