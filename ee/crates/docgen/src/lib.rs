//! Linchpin document-generation workflow core.
//!
//! Pure request types and validation for the generation slice. No HTTP
//! client, no network calls, no UI, and no WordCraft integration: callers
//! supply guard policy and transport.

pub mod client;
pub mod request;
pub mod workflow;

pub use client::{ArtifactUrl, ClientError, DraftRef, DraftStatus, LegalXClient};
pub use request::{DocgenError, GenerationRequest, MAX_FACTS_BYTES, MAX_TEMPLATE_ID_CHARS, Provenance};
pub use workflow::{Handoff, RunError, RunOutcome, Workflow, WorkflowError};
