//! Caller-supplied LegalX client boundary. No HTTP implementation here.

use crate::request::GenerationRequest;

/// Reference to a draft created upstream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftRef {
    pub document_id: String,
}

/// Artifact location only — never document bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactUrl {
    pub url: String,
    pub expires_at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DraftStatus {
    PendingReview,
    Approved,
    Rejected,
    Generated,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientError(pub String);

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "LegalX client error: {}", self.0)
    }
}
impl std::error::Error for ClientError {}

pub trait LegalXClient {
    fn create_draft(&self, req: &GenerationRequest) -> Result<DraftRef, ClientError>;
    fn status(&self, draft: &DraftRef) -> Result<DraftStatus, ClientError>;
    fn submit_for_review(&self, draft: &DraftRef) -> Result<(), ClientError>;
    fn artifact_url(&self, draft: &DraftRef) -> Result<ArtifactUrl, ClientError>;
}

impl<T: LegalXClient + ?Sized> LegalXClient for &T {
    fn create_draft(&self, req: &GenerationRequest) -> Result<DraftRef, ClientError> {
        (**self).create_draft(req)
    }
    fn status(&self, draft: &DraftRef) -> Result<DraftStatus, ClientError> {
        (**self).status(draft)
    }
    fn submit_for_review(&self, draft: &DraftRef) -> Result<(), ClientError> {
        (**self).submit_for_review(draft)
    }
    fn artifact_url(&self, draft: &DraftRef) -> Result<ArtifactUrl, ClientError> {
        (**self).artifact_url(draft)
    }
}
