//! Draft service: encrypted, versioned drafts and proceedings, and their staff routes.
//! The store is synchronous and has no Auth types; see `store.rs` for the write order
//! and `http.rs` for the order of the checks.

pub mod access;
pub mod apply_child;
pub mod assistant;
pub mod audit;
pub mod config;
pub mod docx;
pub mod error;
pub mod http;
pub mod ids;
pub mod records;
pub mod store;

pub use apply_child::{Applied, ApplyJob, ApplyRunner, Disconnected, Rebuilt};
pub use audit::{AuditAction, AuditEvent, AuditKind, AuditLog, AuditResult};
pub use docx::{MAX_DOCX_BYTES, MAX_ENTRIES, MAX_EXPANDED_BYTES, ScreenedParts, check_docx, screen_parts, strip_document_properties};
pub use error::Error;
pub use ids::Id;
pub use records::{
    Caption, ContentValues, DraftContent, DraftSummary, LinkedProceeding, ListOutcome, MAX_SOURCES_BYTES, ProceedingContent, ProceedingLink,
    ProceedingSummary, Source, ValuesFrom, VersionContent,
};
pub use store::{MAX_VERSIONS, RETENTION_DAYS, SaveKind, Store};
