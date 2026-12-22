//! WordCraft handoff: the validated artifact reference handed to the
//! WordCraft consumer.
//!
//! The consumer must create a new local draft for each handoff — never
//! overwrite an existing version without explicit user confirmation.
//! A failed save leaves the previous version intact and retryable; the
//! consumer surfaces [`HandoffError`] to the caller for retry instead of
//! promoting a partial write.
//!
//! Validation here covers only artifact-URL presence and provenance:
//! the URL carries no format, so DOCX format is verified by the WordCraft
//! consumer on download, not here. `review_required` is always `true` —
//! the handoff is a draft, never an automatic save.

use crate::client::{ArtifactUrl, DraftRef};
use crate::request::Provenance;

/// A generated artifact ready for WordCraft, with its provenance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handoff {
    pub draft: DraftRef,
    pub artifact_url: ArtifactUrl,
    pub provenance: Vec<Provenance>,
    pub review_required: bool,
}

/// Validation failures for a [`Handoff`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandoffError {
    MissingArtifactUrl,
    MissingProvenance,
}

impl std::fmt::Display for HandoffError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingArtifactUrl => write!(f, "handoff requires a non-empty artifact URL"),
            Self::MissingProvenance => write!(f, "handoff requires provenance"),
        }
    }
}
impl std::error::Error for HandoffError {}

impl Handoff {
    pub fn new(draft: DraftRef, artifact_url: ArtifactUrl, provenance: Vec<Provenance>) -> Result<Self, HandoffError> {
        if artifact_url.url.trim().is_empty() {
            return Err(HandoffError::MissingArtifactUrl);
        }
        if provenance.is_empty() {
            return Err(HandoffError::MissingProvenance);
        }
        Ok(Self { draft, artifact_url, provenance, review_required: true })
    }
}
