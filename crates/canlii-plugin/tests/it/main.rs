use linchpin_canlii_plugin::{MANIFEST, CanliiService, OperationBinding};
use linchpin_mcp_client::{
    Admission, AdmissionGate, AuthKind, ClientError, CredentialProvider, McpClient, ServerConfig,
    Transport,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Records every transport call; returns a synthetic result.
struct FakeTransport {
    calls: Arc<Mutex<Vec<(String, String)>>>, // (method, tool name from params)
    fail: bool,
}
impl Transport for FakeTransport {
    fn request(
        &self,
        _server: &ServerConfig,
        _credential: Option<&str>,
        method: &str,
        params: Value,
    ) -> Result<Value, ClientError> {
        if self.fail {
            return Err(ClientError::Unavailable("synthetic outage".into()));
        }
        let tool = params
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        self.calls.lock().unwrap().push((method.to_string(), tool));
        Ok(json!({"jsonrpc": "2.0", "id": 1, "result": {"hits": []}}))
    }
}

struct StaticCred(Option<&'static str>);
impl CredentialProvider for StaticCred {
    fn credential(&self, _server: &ServerConfig) -> Result<String, ClientError> {
        self.0.map(str::to_string).ok_or(ClientError::NoCredential)
    }
}

struct AllowAll;
impl AdmissionGate for AllowAll {
    fn check(&self, _agent: &str, _staff: &str) -> Admission {
        Admission::Allowed
    }
}

struct DenyAll;
impl AdmissionGate for DenyAll {
    fn check(&self, _agent: &str, _staff: &str) -> Admission {
        Admission::Denied
    }
}

fn service(transport: FakeTransport, cred: StaticCred, gate: impl AdmissionGate) -> CanliiService<FakeTransport, StaticCred, impl AdmissionGate> {
    let cfg = ServerConfig {
        id: "canlii".into(),
        endpoint: "https://canlii.example/mcp".into(),
        auth: AuthKind::HeaderKey,
        header_name: Some("X-CanLII-Token".into()),
        timeout: Duration::from_secs(5),
        allowlist: BTreeSet::from(["canlii_search".to_string()]),
    };
    let client = McpClient::new(vec![cfg], transport, cred, gate).unwrap();
    CanliiService::new(
        client,
        "canlii".into(),
        vec![OperationBinding {
            operation: "canlii.search",
            tool: "canlii_search".into(),
        }],
    )
}

fn request() -> Value {
    json!({"version": 1, "operation": "canlii.search",
           "inputs": {"query": "synthetic case", "jurisdiction": "on"}})
}

#[test]
fn manifest_has_no_endpoint_or_credential() {
    let m: Value = serde_json::from_str(MANIFEST).unwrap();
    assert_eq!(m["schema"], json!(1));
    assert_eq!(m["id"], json!("firm.canlii"));
    assert_eq!(m["service"], json!("firm-canlii"));
    let text = MANIFEST.to_lowercase();
    for forbidden in ["http", "token", "api_key", "apikey", "bearer"] {
        assert!(!text.contains(forbidden), "manifest contains {forbidden}");
    }
}

#[test]
fn search_accepted_through_adapter() {
    let svc = service(FakeTransport { calls: Arc::new(Mutex::new(vec![])), fail: false }, StaticCred(Some("synthetic-key")), AllowAll);
    let (status, body) = svc.handle(&request(), "agent-1", "staff-1");
    assert_eq!(status, 200);
    assert_eq!(body["result"]["status"], json!("accepted"));
}

#[test]
fn unadmitted_agent_makes_no_transport_call() {
    let calls = Arc::new(Mutex::new(vec![]));
    let svc = service(
        FakeTransport { calls: Arc::clone(&calls), fail: false },
        StaticCred(Some("k")),
        DenyAll,
    );
    let (status, body) = svc.handle(&request(), "agent-1", "staff-1");
    assert_eq!(status, 403);
    assert_eq!(body["error"]["code"], json!("not_authorized"));
    assert!(calls.lock().unwrap().is_empty(), "denial must precede transport");
}

#[test]
fn missing_byok_key_is_unavailable_not_fabricated() {
    let svc = service(FakeTransport { calls: Arc::new(Mutex::new(vec![])), fail: false }, StaticCred(None), AllowAll);
    let (status, body) = svc.handle(&request(), "agent-1", "staff-1");
    assert_eq!(status, 503);
    assert_eq!(body["error"]["code"], json!("unavailable"));
}

#[test]
fn server_outage_is_unavailable() {
    let svc = service(FakeTransport { calls: Arc::new(Mutex::new(vec![])), fail: true }, StaticCred(Some("k")), AllowAll);
    let (status, _) = svc.handle(&request(), "agent-1", "staff-1");
    assert_eq!(status, 503);
}

#[test]
fn unknown_operation_is_unavailable() {
    let svc = service(FakeTransport { calls: Arc::new(Mutex::new(vec![])), fail: false }, StaticCred(Some("k")), AllowAll);
    let (status, body) = svc.handle(&json!({"version":1,"operation":"canlii.delete","inputs":{}}), "a", "s");
    assert_eq!(status, 404);
    assert_eq!(body["error"]["code"], json!("operation_unavailable"));
}
