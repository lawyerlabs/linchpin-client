//! Linchpin document-generation workflow core.
//!
//! Pure request types and validation for the generation slice. No HTTP
//! client, no network calls, no UI, and no WordCraft integration: callers
//! supply guard policy and transport.

pub mod request;

pub use request::{DocgenError, GenerationRequest, Provenance, MAX_FACTS_BYTES, MAX_TEMPLATE_ID_CHARS};
