//! Append-only audit events. The type has no free-text field, so document text,
//! party names and file names cannot be passed into an event.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuditAction {
    Create,
    Read,
    List,
    Save,
    Apply,
    VersionRead,
    Delete,
    Recover,
    Purge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuditKind {
    Draft,
    Proceeding,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuditResult {
    Ok,
    Conflict,
    NotFound,
    Refused,
    Damaged,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditEvent {
    pub person: String,
    pub at: DateTime<Utc>,
    pub action: AuditAction,
    pub kind: AuditKind,
    pub record_id: String,
    pub result: AuditResult,
}
