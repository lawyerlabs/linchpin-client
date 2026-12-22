//! Linchpin document-generation workflow core.
//!
//! Pure request types, validation, guarded workflow, and handoff types
//! for the generation slice. No HTTP client, no network calls, no UI, and
//! no WordCraft integration: callers supply guard policy and transport.

pub mod client;
pub mod components;
pub mod connector;
pub mod handoff;
pub mod request;
pub mod workflow;

pub use client::{ArtifactUrl, ClientError, DraftRef, DraftStatus, LegalXClient};
pub use components::{AssemblyRecord, Component, ComponentError, ComponentInstance, ComponentKind, ComponentLibrary};
pub use connector::{ConnectionState, Connector, DenyReason, McpTool, McpTransport};
pub use handoff::{Handoff, HandoffError};
pub use request::{DocgenError, GenerationRequest, MAX_FACTS_BYTES, MAX_TEMPLATE_ID_CHARS, Provenance};
pub use workflow::{RunError, RunOutcome, Workflow, WorkflowError};
