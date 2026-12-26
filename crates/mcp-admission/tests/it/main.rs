use chrono::{Duration, Utc};
use linchpin_mcp_admission::{AdmissionRegistry, AuditedMcpClient, ByokStore, RegistryGate};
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
    let transport = CountingTransport;
    let client = AuditedMcpClient::new(vec![server("legalx")], transport, ByokStore::new(), reg).unwrap();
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

/// Shared connector acceptance against an original synthetic MCP stub.
#[test]
fn shared_connector_acceptance() {
    use linchpin_mcp_http_transport::HttpTransport;
    use std::io::{ErrorKind, Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let stub = listener.try_clone().unwrap();
    let handle = std::thread::spawn(move || {
        let body = r#"{"jsonrpc":"2.0","id":1,"result":{"content":[{"type":"text","text":"synthetic-ok"}]}}"#;
        [("200 OK", body), ("503 Service Unavailable", "synthetic failure")].map(|(status, body)| {
            let (mut stream, _) = stub.accept().unwrap();
            stream.set_read_timeout(Some(StdDuration::from_secs(5))).unwrap();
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
            write!(
                stream,
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            String::from_utf8(buf).unwrap()
        })
    });

    let registry = Arc::new(AdmissionRegistry::new());
    registry.grant("agent-1", "staff-a", "admin-1", None);
    let store = ByokStore::new();
    store.set_key("staff-a", "stub", "synthetic-key");
    let mut config = server("stub");
    config.endpoint = format!("http://{addr}/mcp");
    let client = AuditedMcpClient::new(vec![config], HttpTransport::new(), store, registry.clone()).unwrap();
    let call = |agent, tool| client.call_tool("stub", tool, json!({"q": "synthetic input"}), agent, "staff-a");

    let result = call("agent-1", "research").unwrap();
    assert_eq!((result.server_id.as_str(), result.tool.as_str()), ("stub", "research"));
    assert_eq!(result.result["content"][0]["text"], "synthetic-ok");
    assert_eq!(call("unadmitted-agent", "research"), Err(ClientError::Denied));
    assert_eq!(call("agent-1", "unknown"), Err(ClientError::ToolDenied("unknown".into())));
    assert!(matches!(call("agent-1", "research"), Err(ClientError::Unavailable(_))));
    assert!(registry.revoke("agent-1", "staff-a"));
    assert_eq!(call("agent-1", "research"), Err(ClientError::Denied));

    for request in handle.join().unwrap() {
        assert!(request.to_ascii_lowercase().contains("x-api-key: synthetic-key"));
        let (_, body) = request.split_once("\r\n\r\n").unwrap();
        let envelope: Value = serde_json::from_str(body).unwrap();
        assert_eq!(envelope["method"], "tools/call");
        assert_eq!(envelope["params"]["name"], "research");
    }
    listener.set_nonblocking(true).unwrap();
    assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);

    let events = registry.audit_events();
    let expected = [
        ("agent-1", "allowed", "success"),
        ("unadmitted-agent", "denied", "not_admitted"),
        ("agent-1", "denied", "unknown_tool"),
        ("agent-1", "unavailable", "server_unavailable"),
        ("agent-1", "denied", "not_admitted"),
    ];
    assert_eq!(events.len(), expected.len());
    for (event, (agent, decision, reason)) in events.iter().zip(expected) {
        assert_eq!(
            serde_json::to_value(event).unwrap(),
            json!({
                "timestamp": event.timestamp,
                "agent_id": agent,
                "staff_member_id": "staff-a",
                "server": "stub",
                "decision": decision,
                "reason": reason,
            })
        );
    }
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
    let client = AuditedMcpClient::new(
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
        reg,
    )
    .unwrap();
    let init = client.initialize("live", "agent-live", "staff-live").expect("initialize failed");
    assert!(init.is_object(), "initialize result not an object: {init}");
    let tools = client.list_tools("live", "agent-live", "staff-live").expect("tools/list failed");
    assert!(!tools.is_empty(), "server returned no tools");
    eprintln!("live OK: {} tools listed", tools.len());
}

/// Calls one read-only tool on a real server through the full stack and
/// returns its JSON payload. Each service reads its own token variable,
/// so `--ignored` never sends one service's bearer to another.
fn live_tool_json(server: &str, endpoint: &str, token_var: &str, tool: &str, args: Value) -> Value {
    use linchpin_mcp_http_transport::HttpTransport;

    let token = std::env::var(token_var).unwrap_or_else(|_| panic!("set {token_var} for a test subscriber"));
    assert!(!token.trim().is_empty(), "{token_var} is empty");
    let reg = Arc::new(AdmissionRegistry::new());
    reg.grant("agent-live", "staff-live", "admin", None);
    let store = ByokStore::new();
    store.set_key("staff-live", server, token.trim());
    let client = AuditedMcpClient::new(
        vec![ServerConfig {
            id: server.into(),
            endpoint: endpoint.into(),
            auth: AuthKind::Bearer,
            header_name: None,
            timeout: StdDuration::from_secs(20),
            allowlist: BTreeSet::from([tool.into()]),
        }],
        HttpTransport::new(),
        store,
        reg,
    )
    .unwrap();

    client.initialize(server, "agent-live", "staff-live").expect("initialize failed");
    let tools = client.list_tools(server, "agent-live", "staff-live").expect("tools/list failed");
    assert!(tools.iter().any(|t| t.name == tool), "{server} does not offer {tool} to this subscriber");
    let call = client.call_tool(server, tool, args, "agent-live", "staff-live").expect("tools/call failed");
    assert_eq!((call.server_id.as_str(), call.tool.as_str()), (server, tool));
    assert_ne!(call.result["isError"], json!(true), "{server} reported a tool error");

    // FastMCP wraps non-object results as `{"result": …}`; the text block
    // then carries the payload.
    let structured = &call.result["structuredContent"];
    if structured.is_object() && structured.get("result").is_none() {
        return structured.clone();
    }
    let text = call.result["content"]
        .as_array()
        .and_then(|items| items.iter().find_map(|item| item["text"].as_str()))
        .expect("no structured or text content");
    serde_json::from_str(text).expect("text content is not JSON")
}

#[test]
#[ignore = "live: requires LEGALX_MCP_TOKEN"]
fn live_legalx_list_instruments() {
    let content = live_tool_json("legalx", "https://mcp.legalx.ca/mcp", "LEGALX_MCP_TOKEN", "list_instruments", json!({}));
    let instruments = content["instruments"].as_array().expect("no instruments array");
    assert!(!instruments.is_empty(), "LegalX returned no instruments");
    assert!(instruments.iter().all(|i| i["slug"].as_str().is_some_and(|s| !s.is_empty())), "instrument without a slug");
}

#[test]
#[ignore = "live: requires SIGNALX_MCP_TOKEN"]
fn live_signalx_contract_explore() {
    let topic = "commercial-lease";
    let content = live_tool_json("signalx", "https://mcp.signallawyers.ca/mcp", "SIGNALX_MCP_TOKEN", "contract_explore", json!({ "topic": topic }));
    assert!(content["error"].is_null(), "SignalX returned a business error");
    assert!(content["domain"] == "contract" && content["topic"] == topic, "unexpected SignalX result");
    for field in ["overview", "disclaimer"] {
        assert!(content[field].as_str().is_some_and(|v| !v.trim().is_empty()), "SignalX result missing {field}");
    }
}
