//! Draft service storage: encrypted, versioned drafts and proceedings.
//! Synchronous, no Auth types. See `store.rs` for the write order.

pub mod apply_child;
pub mod audit;
pub mod docx;
pub mod error;
pub mod ids;
pub mod records;
pub mod store;

pub use apply_child::{ApplyJob, ApplyRunner};
pub use audit::{AuditAction, AuditEvent, AuditKind, AuditLog, AuditResult};
pub use docx::{MAX_DOCX_BYTES, MAX_ENTRIES, MAX_EXPANDED_BYTES, check_docx};
pub use error::Error;
pub use ids::Id;
pub use records::{ContentValues, DraftContent, DraftSummary, ListOutcome, ProceedingContent, ProceedingSummary, VersionContent};
pub use store::{MAX_VERSIONS, RETENTION_DAYS, SaveKind, Store};
