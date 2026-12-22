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
    let client = linchpin_mcp_client::McpClient::new(
        vec![server("legalx")],
        transport,
        ByokStore::for_staff_arc(&Arc::new(ByokStore::new()), "staff-a"),
        RegistryGate::new(reg.clone()),
    )
    .unwrap();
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
    let store = Arc::new(ByokStore::new());
    store.set_key("staff-a", "legalx", "key-a");
    store.set_key("staff-b", "legalx", "key-b");
    let pa = ByokStore::for_staff_arc(&store, "staff-a");
    assert_eq!(pa.credential(&server("legalx")).unwrap(), "key-a");
    assert_eq!(ByokStore::for_staff_arc(&store, "staff-c").credential(&server("legalx")), Err(ClientError::NoCredential));
    assert!(store.remove_key("staff-a", "legalx"));
    assert_eq!(pa.credential(&server("legalx")), Err(ClientError::NoCredential));
    assert_eq!(ByokStore::for_staff_arc(&store, "staff-b").credential(&server("legalx")).unwrap(), "key-b");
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
