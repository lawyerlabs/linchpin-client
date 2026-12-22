//! Admission (agent x staff member) and BYOK credentials for the
//! outbound MCP client (issues #35 / #36, Gate 2 decision rev 2).
//!
//! - [`AdmissionRegistry`] is the admin surface's store: grant / revoke /
//!   list. [`RegistryGate`] implements the core's `AdmissionGate`,
//!   checked per attempt before any transport call. Fail closed:
//!   missing, revoked, or expired records are `Admission::Denied`.
//! - [`ByokStore`] holds per-user (per staff member) API keys for
//!   LegalX / SignalX / Canlii, entered on a setup page. Keys are never
//!   logged, audited, or returned in errors.
//!
//! Known core limitation: `CredentialProvider::credential` receives only
//! the `ServerConfig`, not the staff member, so per-user keys cannot be
//! selected inside `McpClient` as-is. [`ByokStore::for_staff`] returns a
//! staff-scoped [`StaffCredentialProvider`] view that the app constructs
//! per connection attempt. Upstream fix (tracked, not done here): add a
//! `staff` parameter to `CredentialProvider::credential`.

#![forbid(unsafe_code)]

use chrono::{DateTime, Utc};
use linchpin_mcp_client::{Admission, AdmissionGate, ClientError, CredentialProvider, ServerConfig};
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

/// One admission record: an agent admitted for one staff member.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AdmissionRecord {
    pub agent_id: String,
    pub staff_member_id: String,
    pub granted_by: String,
    pub granted_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub expires_at: Option<DateTime<Utc>>,
}

impl AdmissionRecord {
    fn active(&self, now: DateTime<Utc>) -> bool {
        self.revoked_at.is_none() && self.expires_at.map_or(true, |e| now < e)
    }
}

/// Audit event for one connection attempt. Contains only the Gate 2
/// §2.5 fields — never credentials, policy contents, or tool data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AuditEvent {
    pub timestamp: DateTime<Utc>,
    pub agent_id: String,
    pub staff_member_id: String,
    pub server: String,
    pub decision: String,
    pub reason: String,
}

#[derive(Debug, Default)]
pub struct AdmissionRegistry {
    records: RwLock<BTreeMap<(String, String), AdmissionRecord>>,
    audit: RwLock<Vec<AuditEvent>>,
}

impl AdmissionRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Grant (or re-grant) admission. Re-granting clears revocation.
    pub fn grant(&self, agent_id: &str, staff_member_id: &str, granted_by: &str, expires_at: Option<DateTime<Utc>>) -> AdmissionRecord {
        let rec = AdmissionRecord {
            agent_id: agent_id.to_string(),
            staff_member_id: staff_member_id.to_string(),
            granted_by: granted_by.to_string(),
            granted_at: Utc::now(),
            revoked_at: None,
            expires_at,
        };
        self.records.write().expect("admission registry lock").insert((agent_id.into(), staff_member_id.into()), rec.clone());
        rec
    }

    /// Revoke admission. Returns false if no record existed.
    pub fn revoke(&self, agent_id: &str, staff_member_id: &str) -> bool {
        let mut guard = self.records.write().expect("admission registry lock");
        match guard.get_mut(&(agent_id.into(), staff_member_id.into())) {
            Some(rec) if rec.revoked_at.is_none() => {
                rec.revoked_at = Some(Utc::now());
                true
            }
            Some(_) => true,
            None => false,
        }
    }

    /// All records, sorted by (agent, staff).
    pub fn list(&self) -> Vec<AdmissionRecord> {
        self.records.read().expect("admission registry lock").values().cloned().collect()
    }

    /// Record one connection-attempt audit event.
    pub fn record_audit(&self, event: AuditEvent) {
        self.audit.write().expect("audit lock").push(event);
    }

    pub fn audit_events(&self) -> Vec<AuditEvent> {
        self.audit.read().expect("audit lock").clone()
    }

    fn decision(&self, agent: &str, staff: &str) -> Admission {
        let guard = self.records.read().expect("admission registry lock");
        match guard.get(&(agent.to_string(), staff.to_string())) {
            Some(rec) if rec.active(Utc::now()) => Admission::Allowed,
            _ => Admission::Denied,
        }
    }
}

/// `AdmissionGate` backed by an [`AdmissionRegistry`]. Per-attempt
/// check: revocation takes effect on the next attempt, no caching.
#[derive(Clone, Debug)]
pub struct RegistryGate {
    registry: Arc<AdmissionRegistry>,
}

impl RegistryGate {
    pub fn new(registry: Arc<AdmissionRegistry>) -> Self {
        Self { registry }
    }
}

impl AdmissionGate for RegistryGate {
    fn check(&self, agent: &str, staff: &str) -> Admission {
        self.registry.decision(agent, staff)
    }
}

/// Per-user API keys, keyed by (staff member, server id). In-memory
/// reference implementation; production binds this to the platform
/// secret store behind the same API.
#[derive(Debug, Default)]
pub struct ByokStore {
    keys: RwLock<BTreeMap<(String, String), String>>,
}

// ByokStore is shared by reference via Arc in StaffCredentialProvider;
// keys are read live at call time, never cached beyond one attempt.

impl ByokStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Set (or replace) a user's key for a server. Setup-page save:
    /// validation is the caller's job; this only stores.
    pub fn set_key(&self, staff_member_id: &str, server_id: &str, key: &str) {
        self.keys.write().expect("byok store lock").insert((staff_member_id.into(), server_id.into()), key.to_string());
    }

    /// Remove a user's key. Next call for that server is `unavailable`.
    pub fn remove_key(&self, staff_member_id: &str, server_id: &str) -> bool {
        self.keys.write().expect("byok store lock").remove(&(staff_member_id.into(), server_id.into())).is_some()
    }

    pub fn has_key(&self, staff_member_id: &str, server_id: &str) -> bool {
        self.keys.read().expect("byok store lock").contains_key(&(staff_member_id.into(), server_id.into()))
    }

    /// Staff-scoped provider view for one connection attempt.
    /// Reads keys live from the store, so removal takes effect on
    /// the next call. Caller wraps the store in `Arc` once.
    pub fn for_staff_arc(store: &Arc<Self>, staff_member_id: &str) -> StaffCredentialProvider {
        StaffCredentialProvider { store: Arc::clone(store), staff_member_id: staff_member_id.to_string() }
    }
}

#[derive(Debug, Clone)]
pub struct StaffCredentialProvider {
    store: Arc<ByokStore>,
    staff_member_id: String,
}

impl CredentialProvider for StaffCredentialProvider {
    fn credential(&self, server: &ServerConfig) -> Result<String, ClientError> {
        self.store
            .keys
            .read()
            .expect("byok store lock")
            .get(&(self.staff_member_id.clone(), server.id.clone()))
            .cloned()
            .ok_or(ClientError::NoCredential)
    }
}
