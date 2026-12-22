use std::cell::Cell;
use std::rc::Rc;

use linchpin_docgen::{
    ArtifactUrl, AssemblyRecord, ClientError, Component, ComponentError, ComponentKind, ComponentLibrary, Connector, DenyReason, DocgenError,
    DraftRef, DraftStatus, GenerationRequest, Handoff, HandoffError, LegalXClient, MAX_FACTS_BYTES, MAX_TEMPLATE_ID_CHARS, McpTool, McpTransport,
    Provenance, RunError, RunOutcome, Workflow, WorkflowError,
};
use linchpin_guard::{BlockCode, Decision, FailMode, GuardError, GuardRequest, Message, Pipeline, Role, Stage, StageOutcome};

struct FakeClient {
    status: DraftStatus,
    create_calls: Cell<usize>,
    submit_calls: Cell<usize>,
    status_calls: Cell<usize>,
    artifact_calls: Cell<usize>,
}

impl FakeClient {
    fn new(status: DraftStatus) -> Self {
        Self { status, create_calls: Cell::new(0), submit_calls: Cell::new(0), status_calls: Cell::new(0), artifact_calls: Cell::new(0) }
    }
}

impl LegalXClient for FakeClient {
    fn create_draft(&self, _req: &GenerationRequest) -> Result<DraftRef, ClientError> {
        self.create_calls.set(self.create_calls.get() + 1);
        Ok(DraftRef { document_id: "doc-1".to_string() })
    }
    fn status(&self, _draft: &DraftRef) -> Result<DraftStatus, ClientError> {
        self.status_calls.set(self.status_calls.get() + 1);
        Ok(self.status)
    }
    fn submit_for_review(&self, _draft: &DraftRef) -> Result<(), ClientError> {
        self.submit_calls.set(self.submit_calls.get() + 1);
        Ok(())
    }
    fn artifact_url(&self, _draft: &DraftRef) -> Result<ArtifactUrl, ClientError> {
        self.artifact_calls.set(self.artifact_calls.get() + 1);
        Ok(ArtifactUrl { url: "https://example.invalid/doc-1.docx".to_string(), expires_at: Some("2026-12-22T00:00:00Z".to_string()) })
    }
}

struct DenyAll;
impl Stage for DenyAll {
    fn name(&self) -> &'static str {
        "deny-all"
    }
    fn run(&self, _request: GuardRequest) -> Result<StageOutcome, GuardError> {
        Ok(StageOutcome::Block(BlockCode::STAGE_REFUSED))
    }
}

struct CountingStage {
    calls: Rc<Cell<usize>>,
}
impl Stage for CountingStage {
    fn name(&self) -> &'static str {
        "counting"
    }
    fn run(&self, request: GuardRequest) -> Result<StageOutcome, GuardError> {
        self.calls.set(self.calls.get() + 1);
        Ok(StageOutcome::Continue(request))
    }
}
fn workflow_with(client: &FakeClient, pipeline: Pipeline) -> Workflow<&FakeClient> {
    Workflow::new(pipeline, client).expect("fail-closed pipeline")
}

fn deny_pipeline() -> Pipeline {
    Pipeline::builder().stage(DenyAll).fail_mode(FailMode::FailClosed).build()
}
fn allow_pipeline() -> Pipeline {
    Pipeline::default()
}

#[test]
fn guard_denial_returns_guard_denied_and_client_never_called() {
    let client = FakeClient::new(DraftStatus::PendingReview);
    let workflow = workflow_with(&client, deny_pipeline());
    assert_eq!(workflow.run(valid_request()), Err(RunError::GuardDenied));
    assert_eq!(client.create_calls.get(), 0);
    assert_eq!(client.submit_calls.get(), 0);
    assert_eq!(client.status_calls.get(), 0);
    assert_eq!(client.artifact_calls.get(), 0);
}

#[test]
fn pending_review_awaits_review_without_artifact_url() {
    let client = FakeClient::new(DraftStatus::PendingReview);
    let workflow = workflow_with(&client, allow_pipeline());
    assert_eq!(workflow.run(valid_request()), Ok(RunOutcome::AwaitingReview(DraftRef { document_id: "doc-1".to_string() })));
    assert_eq!(client.artifact_calls.get(), 0);
    assert_eq!(client.create_calls.get(), 1);
    assert_eq!(client.submit_calls.get(), 1);
}

#[test]
fn approved_returns_ready_handoff_with_artifact_url() {
    let client = FakeClient::new(DraftStatus::Approved);
    let workflow = workflow_with(&client, allow_pipeline());
    let outcome = workflow.run(valid_request()).expect("approved");
    match outcome {
        RunOutcome::Ready(handoff) => {
            assert_eq!(handoff.draft.document_id, "doc-1");
            assert_eq!(handoff.artifact_url.url, "https://example.invalid/doc-1.docx");
        }
        other => panic!("expected Ready, got {other:?}"),
    }
    assert_eq!(client.artifact_calls.get(), 1);
}

#[test]
fn rejected_returns_rejected_by_reviewer() {
    let client = FakeClient::new(DraftStatus::Rejected);
    let workflow = workflow_with(&client, allow_pipeline());
    assert_eq!(workflow.run(valid_request()), Err(RunError::RejectedByReviewer));
    assert_eq!(client.artifact_calls.get(), 0);
}

#[test]
fn invalid_request_fails_before_guard_and_client() {
    let mut req = valid_request();
    req.matter_ref = "  ".to_string();
    let client = FakeClient::new(DraftStatus::Approved);
    let calls = Rc::new(Cell::new(0usize));
    let pipeline = Pipeline::builder().stage(CountingStage { calls: calls.clone() }).fail_mode(FailMode::FailClosed).build();
    let workflow = workflow_with(&client, pipeline);
    assert!(matches!(workflow.run(req), Err(RunError::Invalid(DocgenError::EmptyMatterRef))));
    assert_eq!(calls.get(), 0, "guard must not run for invalid request");
    assert_eq!(client.create_calls.get(), 0);
    let _ = (Decision::Allow, Role::User, Message::new(Role::User, "{}"));
}

#[test]
fn fail_open_pipeline_is_rejected_before_any_client_call() {
    let client = FakeClient::new(DraftStatus::Approved);
    let pipeline = Pipeline::builder().fail_mode(FailMode::FailOpen).build();
    assert_eq!(Workflow::new(pipeline, &client).err(), Some(WorkflowError::FailOpenPipeline));
    assert_eq!(client.create_calls.get(), 0);
}

#[test]
fn generated_maps_to_ready_with_artifact_url() {
    let client = FakeClient::new(DraftStatus::Generated);
    let workflow = workflow_with(&client, allow_pipeline());
    assert!(matches!(workflow.run(valid_request()), Ok(RunOutcome::Ready(_))));
    assert_eq!(client.artifact_calls.get(), 1);
}

fn valid_request() -> GenerationRequest {
    GenerationRequest {
        request_id: "req-1".to_string(),
        matter_ref: "matter-1".to_string(),
        template_id: "tpl-1".to_string(),
        facts: serde_json::json!({"party": "Acme"}),
        requested_by: "user-1".to_string(),
    }
}

#[test]
fn valid_request_passes_and_round_trips_through_serde_json() {
    let request = valid_request();
    assert_eq!(request.validate(), Ok(()));
    let serialized = serde_json::to_string(&request).expect("serialize");
    let decoded: GenerationRequest = serde_json::from_str(&serialized).expect("deserialize");
    assert_eq!(decoded, request);
}

#[test]
fn oversized_facts_are_rejected() {
    let mut request = valid_request();
    request.facts = serde_json::json!({"blob": "x".repeat(MAX_FACTS_BYTES)});
    assert!(serde_json::to_string(&request.facts).unwrap().len() > MAX_FACTS_BYTES);
    assert_eq!(request.validate(), Err(DocgenError::FactsTooLarge));
}

#[test]
fn template_id_over_limit_is_rejected() {
    let mut request = valid_request();
    request.template_id = "t".repeat(MAX_TEMPLATE_ID_CHARS + 1);
    assert_eq!(request.validate(), Err(DocgenError::TemplateIdTooLong));
}

#[test]
fn empty_matter_ref_is_rejected() {
    let mut request = valid_request();
    request.matter_ref = "   ".to_string();
    assert_eq!(request.validate(), Err(DocgenError::EmptyMatterRef));
}

#[test]
fn provenance_round_trips() {
    let provenance = Provenance { source: "legalx".to_string(), verified: false };
    let serialized = serde_json::to_string(&provenance).unwrap();
    assert_eq!(serde_json::from_str::<Provenance>(&serialized).unwrap(), provenance);
}

fn valid_artifact() -> ArtifactUrl {
    ArtifactUrl { url: "https://example.invalid/doc-1.docx".to_string(), expires_at: None }
}
fn valid_provenance() -> Vec<Provenance> {
    vec![Provenance { source: "legalx".to_string(), verified: false }]
}
fn valid_draft() -> DraftRef {
    DraftRef { document_id: "doc-1".to_string() }
}

#[test]
fn handoff_rejects_empty_url() {
    let artifact = ArtifactUrl { url: "   ".to_string(), expires_at: None };
    assert_eq!(Handoff::new(valid_draft(), artifact, valid_provenance()), Err(HandoffError::MissingArtifactUrl));
}
#[test]
fn handoff_rejects_empty_provenance() {
    assert_eq!(Handoff::new(valid_draft(), valid_artifact(), Vec::new()), Err(HandoffError::MissingProvenance));
}
#[test]
fn handoff_valid_requires_review() {
    let handoff = Handoff::new(valid_draft(), valid_artifact(), valid_provenance()).expect("valid handoff");
    assert!(handoff.review_required);
    assert_eq!(handoff.draft, valid_draft());
    assert_eq!(handoff.artifact_url, valid_artifact());
    assert_eq!(handoff.provenance, valid_provenance());
}

struct FailingClient;

impl LegalXClient for FailingClient {
    fn create_draft(&self, _req: &GenerationRequest) -> Result<DraftRef, ClientError> {
        Err(ClientError("upstream 409".to_string()))
    }
    fn status(&self, _draft: &DraftRef) -> Result<DraftStatus, ClientError> {
        Err(ClientError("upstream 409".to_string()))
    }
    fn submit_for_review(&self, _draft: &DraftRef) -> Result<(), ClientError> {
        Err(ClientError("upstream 409".to_string()))
    }
    fn artifact_url(&self, _draft: &DraftRef) -> Result<ArtifactUrl, ClientError> {
        Err(ClientError("upstream 409".to_string()))
    }
}

struct CountingTransport {
    calls: Cell<usize>,
}
impl McpTransport for CountingTransport {
    fn call(&self, _tool: McpTool, _args: serde_json::Value) -> Result<serde_json::Value, DenyReason> {
        self.calls.set(self.calls.get() + 1);
        Ok(serde_json::json!({"ok": true}))
    }
}

#[test]
fn connector_denies_when_disconnected() {
    let mut c = Connector::new(CountingTransport { calls: Cell::new(0) });
    assert_eq!(c.call(McpTool::CasesSearch, serde_json::json!({})), Err(DenyReason::Disconnected));
    c.connect();
    assert!(c.call(McpTool::CasesSearch, serde_json::json!({})).is_ok());
    c.disconnect();
    assert_eq!(c.call(McpTool::CasesSearch, serde_json::json!({})), Err(DenyReason::Disconnected));
}

#[test]
fn connector_allowlist_covers_research_and_components_only() {
    for tool in [
        McpTool::CasesSearch,
        McpTool::LegislationSearch,
        McpTool::ClauseSearch,
        McpTool::PleadingsSearch,
        McpTool::CrossSearch,
        McpTool::ListComponents,
    ] {
        assert!(tool.is_allowed(), "{tool:?} must be allowlisted");
    }
}

fn sample_library() -> ComponentLibrary {
    ComponentLibrary::from_fetched(vec![
        Component {
            id: "headnote-standard".into(),
            version: "1".into(),
            kind: ComponentKind::Headnote,
            template_id: "pleading".into(),
            fields: vec!["court".into(), "case_name".into()],
        },
        Component {
            id: "headnote-standard".into(),
            version: "2".into(),
            kind: ComponentKind::Headnote,
            template_id: "pleading".into(),
            fields: vec!["court".into(), "case_name".into(), "file_number".into()],
        },
        Component {
            id: "body-statement".into(),
            version: "1".into(),
            kind: ComponentKind::Body,
            template_id: "pleading".into(),
            fields: vec!["text".into()],
        },
        Component {
            id: "backpage-solicitor".into(),
            version: "1".into(),
            kind: ComponentKind::Backpage,
            template_id: "pleading".into(),
            fields: vec!["name".into(), "lso".into()],
        },
    ])
    .unwrap()
}

#[test]
fn assembly_pins_current_versions_as_snapshot() {
    let lib = sample_library();
    let record = AssemblyRecord::assemble("doc-1", &lib, &["headnote-standard", "body-statement", "backpage-solicitor"]).unwrap();
    assert_eq!(record.instances[0].version, "2"); // current, not v1
    assert_eq!(record.instances[1].kind, ComponentKind::Body);
    assert_eq!(record.instances[2].position, 2);
    assert!(AssemblyRecord::assemble("doc-2", &lib, &["missing"]).is_err_and(|e| e == ComponentError::UnknownComponent));
    assert!(AssemblyRecord::assemble("doc-3", &lib, &["body-statement", "body-statement"]).is_err_and(|e| e == ComponentError::DuplicateInstance));
}

#[test]
fn library_browses_by_kind_and_gets_exact_version() {
    let lib = sample_library();
    assert_eq!(lib.by_kind(ComponentKind::Headnote).len(), 2);
    assert_eq!(lib.get("headnote-standard", "1").unwrap().version, "1");
    assert_eq!(lib.current("headnote-standard").unwrap().version, "2");
}

#[test]
fn client_error_propagates_as_run_error_client() {
    let client = FailingClient;
    let workflow = Workflow::new(allow_pipeline(), &client).expect("fail-closed pipeline");
    let err = workflow.run(valid_request()).unwrap_err();
    assert!(matches!(err, RunError::Client(_)));
}
