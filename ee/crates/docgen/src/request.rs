//! Inbound document-generation requests and their limits.
//!
//! Validation runs before any guard or upstream call, and errors carry a
//! contract reason only — never request content.

use serde::{Deserialize, Serialize};

/// Maximum serialized `facts` payload, in bytes.
pub const MAX_FACTS_BYTES: usize = 64 * 1024;
/// Maximum template identifier length, in Unicode scalar values.
pub const MAX_TEMPLATE_ID_CHARS: usize = 128;

/// Validation failures for a [`GenerationRequest`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocgenError {
    FactsTooLarge,
    TemplateIdTooLong,
    EmptyMatterRef,
}

/// Provenance of generated content: where it came from and whether it has
/// been verified. Unverified content must not be presented as verified.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Provenance {
    pub source: String,
    pub verified: bool,
}

/// A single document-generation request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GenerationRequest {
    pub request_id: String,
    pub matter_ref: String,
    pub template_id: String,
    pub facts: serde_json::Value,
    pub requested_by: String,
}

impl GenerationRequest {
    /// Check the request against field limits. The facts limit applies to
    /// the serialized JSON payload that would be sent upstream.
    pub fn validate(&self) -> Result<(), DocgenError> {
        if self.matter_ref.trim().is_empty() {
            return Err(DocgenError::EmptyMatterRef);
        }
        if self.template_id.chars().count() > MAX_TEMPLATE_ID_CHARS {
            return Err(DocgenError::TemplateIdTooLong);
        }
        let serialized = serde_json::to_string(&self.facts).map_err(|_| DocgenError::FactsTooLarge)?;
        if serialized.len() > MAX_FACTS_BYTES {
            return Err(DocgenError::FactsTooLarge);
        }
        Ok(())
    }
}
