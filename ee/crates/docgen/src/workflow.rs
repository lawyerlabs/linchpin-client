//! Guarded generation workflow. One status read; callers re-invoke.

use linchpin_guard::{Decision, GuardRequest, Message, Pipeline, Role};

use crate::client::{ArtifactUrl, ClientError, DraftRef, DraftStatus, LegalXClient};
use crate::request::{DocgenError, GenerationRequest};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handoff {
    pub draft: DraftRef,
    pub artifact: ArtifactUrl,
}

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
}

pub struct Workflow<C: LegalXClient> {
    pub pipeline: Pipeline,
    pub client: C,
}

impl<C: LegalXClient> Workflow<C> {
    pub fn run(&self, req: GenerationRequest) -> Result<RunOutcome, RunError> {
        req.validate().map_err(RunError::Invalid)?;
        let facts_json = serde_json::to_string(&req.facts).map_err(|_| RunError::Invalid(DocgenError::FactsTooLarge))?;
        let guard_req = GuardRequest::new(req.request_id.clone(), vec![Message::new(Role::User, facts_json)]);
        let (decision, _) = self.pipeline.run(guard_req);
        if !matches!(decision, Decision::Allow) {
            return Err(RunError::GuardDenied);
        }
        let draft = self.client.create_draft(&req).map_err(RunError::Client)?;
        self.client.submit_for_review(&draft).map_err(RunError::Client)?;
        match self.client.status(&draft).map_err(RunError::Client)? {
            DraftStatus::PendingReview => Ok(RunOutcome::AwaitingReview(draft)),
            DraftStatus::Approved | DraftStatus::Generated => {
                let artifact = self.client.artifact_url(&draft).map_err(RunError::Client)?;
                Ok(RunOutcome::Ready(Handoff { draft, artifact }))
            }
            DraftStatus::Rejected => Err(RunError::RejectedByReviewer),
        }
    }
}
