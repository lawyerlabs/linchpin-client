//! Guarded generation workflow. One status read; callers re-invoke.

use linchpin_guard::{Decision, FailMode, GuardRequest, Message, Pipeline, Role};

use crate::client::{ClientError, DraftRef, DraftStatus, LegalXClient};
use crate::handoff::{Handoff, HandoffError};
use crate::request::{DocgenError, GenerationRequest, Provenance};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunOutcome {
    AwaitingReview(DraftRef),
    Ready(Handoff),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunError {
    Invalid(DocgenError),
    GuardDenied,
    RejectedByReviewer,
    Client(ClientError),
    Handoff(HandoffError),
    /// Serializing already-validated facts failed; not a size/validation error.
    Serialization,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkflowError {
    /// Only FailClosed pipelines may guard generation; FailOpen would let
    /// stage errors proceed to the client.
    FailOpenPipeline,
}

pub struct Workflow<C: LegalXClient> {
    pipeline: Pipeline,
    client: C,
}

impl<C: LegalXClient> Workflow<C> {
    pub fn new(pipeline: Pipeline, client: C) -> Result<Self, WorkflowError> {
        if pipeline.fail_mode() != FailMode::FailClosed {
            return Err(WorkflowError::FailOpenPipeline);
        }
        Ok(Self { pipeline, client })
    }
    pub fn run(&self, req: GenerationRequest) -> Result<RunOutcome, RunError> {
        req.validate().map_err(RunError::Invalid)?;
        let facts_json = serde_json::to_string(&req.facts).map_err(|_| RunError::Serialization)?;
        let guard_req = GuardRequest::new(req.request_id.clone(), vec![Message::new(Role::User, facts_json)]);
        let (decision, _) = self.pipeline.run(guard_req);
        if !matches!(decision, Decision::Allow) {
            return Err(RunError::GuardDenied);
        }
        let draft = self.client.create_draft(&req).map_err(RunError::Client)?;
        self.client.submit_for_review(&draft).map_err(RunError::Client)?;
        match self.client.status(&draft).map_err(RunError::Client)? {
            DraftStatus::PendingReview => Ok(RunOutcome::AwaitingReview(draft)),
            // Approved and Generated both mean the artifact is available:
            // fetch its URL (never bytes). Explicit mapping, tested.
            DraftStatus::Approved | DraftStatus::Generated => {
                let artifact = self.client.artifact_url(&draft).map_err(RunError::Client)?;
                // No upstream provenance payload is available at this
                // boundary; record the LegalX source as unverified rather
                // than presenting it as verified.
                let provenance = vec![Provenance { source: "legalx".to_string(), verified: false }];
                let handoff = Handoff::new(draft, artifact, provenance).map_err(RunError::Handoff)?;
                Ok(RunOutcome::Ready(handoff))
            }
            DraftStatus::Rejected => Err(RunError::RejectedByReviewer),
        }
    }
}
