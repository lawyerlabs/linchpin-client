//! Staff assistant (`answer-from-sources`) HTTP surface.
//!
//! Implements `docs/specs/assistant-answer-contract.md`: preflight and
//! runs under `/app/assistant/api/`, every failure normalized to
//! `{"reason": ...}`. The browser never sends a provider endpoint,
//! model, route or credential; dispatch is server-side only.
//!
//! Modes:
//! - `Disabled` (default): preflight and runs return `not_entitled`
//!   with zero model calls.
//! - `Loopback` additionally requires a verified `chat` module grant
//!   (ADR 0019) read through the plan bridge; any read failure or
//!   missing grant fails closed with `not_entitled` and zero model
//!   calls. `Mock` is a synthetic-only development mode and is not
//!   entitlement-gated.
//! - `Mock`: B2 contract mock over synthetic sources only, selected
//!   by `mock:*` prefixes in the question.
//! - `Loopback`: real runs through the `linchpin-assistant` workflow
//!   core to a firm-hosted local model runtime via the pinned
//!   `linchpin-llm-openai` crate (loopback-only by default, no credentials). The
//!   Go completion endpoint remains the binding-verified seam for the
//!   OpenRouter route, where credentials must stay server-side.

use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use linchpin_assistant::{AnswerRequest, Answerer, ChatProvider, ProviderError, ProviderErrorKind, ProviderMessage, Source};
use linchpin_guard::Pipeline;
use linchpin_llm::{ClientConfig, Message, ProviderErrorKind as LlmProviderErrorKind};
use linchpin_llm_openai::OpenAiClient;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::router::{AppState, now_secs, session_cookie, session_tag};
use linchpin_auth_client::Secret;
use linchpin_auth_client::admission::PlanProduct;
use linchpin_auth_client::entitlement::ModuleId;

pub const POLICY_REVISION: &str = "assistant-p1";
const TOKEN_TTL_SECS: u64 = 15 * 60;
const MAX_SOURCE_ID_BYTES: usize = 64;
const MAX_BODY_BYTES: usize = 64 * 1024;
const MAX_SOURCE_BYTES: usize = 64 * 1024;
const MODEL_TIMEOUT: Duration = Duration::from_secs(60);
/// Calls to the local model at one time: staff answers and the administrator's test together.
const MODEL_CALLS: usize = 4;

#[derive(Clone)]
pub enum AssistantMode {
    Disabled,
    Mock,
    Loopback { client: Arc<OpenAiClient>, model: String },
}

pub struct AssistantState {
    pub mode: AssistantMode,
    tokens: Mutex<HashMap<String, Binding>>,
    pub(crate) test: Option<Arc<tokio::sync::Mutex<Box<dyn TestAccess>>>>,
    workers: Arc<tokio::sync::Semaphore>,
}

#[derive(Clone)]
struct Binding {
    user_id: String,
    session: String,
    source_ids: Vec<String>,
    versions: Vec<String>,
    notices: Vec<SourceNotice>,
    issued_at: u64,
}

#[derive(Clone)]
struct SourceNotice {
    id: String,
    codes: Vec<String>,
    skipped_pages: Vec<u64>,
}

// The runtime also accepts paths and URLs. Only display short model identifiers.
fn display_name(model: &str) -> &str {
    let (name, tag) = model.split_once(':').unwrap_or((model, ""));
    if model.len() <= 96
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && !name.starts_with("sk-")
        && !model.contains("..")
        && name.bytes().chain(tag.bytes()).all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    {
        model
    } else {
        "Name hidden"
    }
}

impl AssistantState {
    pub(crate) fn label(&self) -> &str {
        match &self.mode {
            AssistantMode::Disabled => "Disabled",
            AssistantMode::Mock => "Synthetic sample",
            AssistantMode::Loopback { model, .. } => model,
        }
    }

    pub fn disabled() -> Arc<Self> {
        Arc::new(Self {
            mode: AssistantMode::Disabled,
            test: None,
            tokens: Mutex::new(HashMap::new()),
            workers: Arc::new(tokio::sync::Semaphore::new(MODEL_CALLS)),
        })
    }

    pub fn mock() -> Arc<Self> {
        Arc::new(Self {
            mode: AssistantMode::Mock,
            test: None,
            tokens: Mutex::new(HashMap::new()),
            workers: Arc::new(tokio::sync::Semaphore::new(MODEL_CALLS)),
        })
    }

    /// Loopback mode only for a literal loopback IP base URL with a
    /// non-empty model; anything else is refused at construction,
    /// never at request time. The `OpenAiClient` re-validates the
    /// endpoint as a literal loopback IP over plain HTTP.
    pub fn loopback(base_url: &str, model: &str) -> Option<Arc<Self>> {
        Self::configured(base_url, model, None)
    }

    pub fn configured(base_url: &str, model: &str, access: Option<Box<dyn TestAccess>>) -> Option<Arc<Self>> {
        let client = OpenAiClient::new(base_url, model, ClientConfig { read_timeout: MODEL_TIMEOUT, ..ClientConfig::default() }).ok()?;
        Some(Arc::new(Self {
            mode: AssistantMode::Loopback { client: Arc::new(client), model: display_name(model).to_owned() },
            test: access.map(|access| Arc::new(tokio::sync::Mutex::new(access))),
            tokens: Mutex::new(HashMap::new()),
            workers: Arc::new(tokio::sync::Semaphore::new(MODEL_CALLS)),
        }))
    }
}

// ── synthetic sources (mock / preflight registry) ─────────────────────────

struct RegistrySource {
    id: &'static str,
    title: &'static str,
    version: &'static str,
    text: &'static str,
    notices: &'static [&'static str],
    skipped_pages: &'static [u64],
}

const REGISTRY: &[RegistrySource] = &[
    RegistrySource {
        id: "doc_7f3a",
        title: "Lease draft v3.pdf",
        version: "v3",
        text: "The lease ends on 31 March 2027. Rent is reviewed annually on the anniversary date.",
        notices: &["unredacted", "ocr_approximate"],
        skipped_pages: &[4],
    },
    RegistrySource {
        id: "doc_91c2",
        title: "Insurance schedule.pdf",
        version: "v1",
        text: "The property is insured for fire and theft. The policy renews on 1 January each year.",
        notices: &[],
        skipped_pages: &[],
    },
];

fn registry_source(id: &str) -> Option<&'static RegistrySource> {
    REGISTRY.iter().find(|s| s.id == id)
}

/// Unusable-source reason for ids outside the registry.
fn unusable_reason(id: &str) -> &'static str {
    match id {
        "doc_revoked" => "source_revoked",
        "doc_unredacted" => "redaction_unavailable",
        "doc_ocr" => "ocr_unavailable",
        "doc_binary" => "unsupported_format",
        _ => "source_denied",
    }
}

// ── reason mapping ─────────────────────────────────────────────────────────

pub fn reason_status(reason: &str) -> StatusCode {
    match reason {
        "session_expired" => StatusCode::UNAUTHORIZED,
        "forbidden_origin" => StatusCode::FORBIDDEN,
        "ai_off" | "denied" | "source_denied" | "source_revoked" => StatusCode::FORBIDDEN,
        "not_entitled" => StatusCode::NOT_FOUND,
        "source_changed" | "preflight_expired" | "policy_stale" => StatusCode::CONFLICT,
        "redaction_unavailable" | "ocr_unavailable" | "unsupported_format" | "guard_refused" => StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_request" => StatusCode::BAD_REQUEST,
        "too_large" => StatusCode::PAYLOAD_TOO_LARGE,
        "model_unavailable" => StatusCode::SERVICE_UNAVAILABLE,
        "timeout" => StatusCode::GATEWAY_TIMEOUT,
        "busy" => StatusCode::TOO_MANY_REQUESTS,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

fn json_response(status: StatusCode, value: Value) -> Response {
    let body = serde_json::to_vec(&value).unwrap_or_default();
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(body))
        .unwrap_or_else(|_| Response::new(axum::body::Body::empty()))
}

fn reason_response(reason: &str) -> Response {
    json_response(reason_status(reason), json!({"reason": reason}))
}

fn sse(events: &str) -> Response {
    ([(header::CONTENT_TYPE, "text/event-stream")], events.to_owned()).into_response()
}

fn sse_event(kind: &str, data: Value) -> String {
    format!("event: {kind}\ndata: {}\n\n", serde_json::to_string(&data).unwrap_or_default())
}

fn done_event(answer: String, support: &str, citations: Value, notices: Value, removed: u64) -> String {
    sse_event("done", json!({"answer": answer, "support": support, "citations": citations, "notices": notices, "removed_citations": removed}))
}

fn notices_value(notices: &[SourceNotice]) -> Value {
    notices.iter().map(|n| json!({"source_id": n.id, "codes": n.codes, "skipped_pages": n.skipped_pages})).collect()
}

// ── auth helpers ───────────────────────────────────────────────────────────

async fn assistant_identity(state: &AppState, headers: &HeaderMap) -> Result<(String, Secret), Box<Response>> {
    let Some(token) = session_cookie(headers) else {
        return Err(Box::new(reason_response("session_expired")));
    };
    let bridge = state.bridge.clone();
    let session = Secret::from_string(token.clone());
    match tokio::task::spawn_blocking(move || bridge.exchange_identity(session)).await {
        Ok(Ok((user_id, _is_admin))) => Ok((user_id, Secret::from_string(token))),
        Ok(Err(linchpin_auth_client::Error::Denied)) => Err(Box::new(reason_response("denied"))),
        Ok(Err(
            linchpin_auth_client::Error::Rejected
            | linchpin_auth_client::Error::Expired
            | linchpin_auth_client::Error::AccountDisabled
            | linchpin_auth_client::Error::DeviceRevoked,
        )) => Err(Box::new(reason_response("session_expired"))),
        _ => Err(Box::new(reason_response("internal"))),
    }
}

/// Real (loopback) runs require a verified `chat` module grant (ADR 0019),
/// read from the Share plan snapshot. Fail closed on any error.
pub(crate) async fn assistant_entitled(state: &AppState, assistant: &AssistantState, session: Secret) -> bool {
    if !matches!(assistant.mode, AssistantMode::Loopback { .. }) {
        return true;
    }
    chat_grant(state, session).await == Some(true)
}

pub(crate) async fn chat_grant(state: &AppState, session: Secret) -> Option<bool> {
    let plan = state.plan.clone()?;
    let snapshot = tokio::task::spawn_blocking(move || plan.read(PlanProduct::Share, session)).await.ok()?.ok()?;
    Some(snapshot.has_module(ModuleId::Chat))
}

/// The checks both assistant endpoints start with. Returns the assistant, the signed-in user ID and a tag of the session.
async fn admit(state: &AppState, headers: &HeaderMap) -> Result<(Arc<AssistantState>, String, String), Box<Response>> {
    let refuse = |reason| Err(Box::new(reason_response(reason)));
    let Some(assistant) = state.assistant.clone() else { return refuse("not_entitled") };
    if !exact_origin(headers, &state.expected_hostname) {
        return refuse("forbidden_origin");
    }
    let (user_id, session) = assistant_identity(state, headers).await?;
    let tag = session_tag(session.expose());
    if matches!(assistant.mode, AssistantMode::Disabled) || !assistant_entitled(state, &assistant, session).await {
        return refuse("not_entitled");
    }
    Ok((assistant, user_id, tag))
}

fn exact_origin(headers: &HeaderMap, host: &str) -> bool {
    let mut values = headers.get_all(header::ORIGIN).iter();
    let Some(value) = values.next() else { return false };
    values.next().is_none() && value.to_str().is_ok_and(|o| o == format!("https://{host}"))
}

fn parse_strict(body: &Bytes, allowed: &[&str]) -> Option<Value> {
    if body.len() > MAX_BODY_BYTES {
        return None;
    }
    let value: Value = serde_json::from_slice(body).ok()?;
    let obj = value.as_object()?;
    if obj.keys().any(|k| !allowed.contains(&k.as_str())) {
        return None;
    }
    Some(value)
}

fn string_array(value: Option<&Value>) -> Option<Vec<String>> {
    let arr = value?.as_array()?;
    if arr.is_empty() || arr.iter().any(|v| !v.is_string()) {
        return None;
    }
    Some(arr.iter().map(|v| v.as_str().unwrap().to_owned()).collect())
}

fn new_token() -> String {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("os rng");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

// ── preflight ──────────────────────────────────────────────────────────────

pub async fn preflight(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    let (assistant, user_id, session) = match admit(&state, &headers).await {
        Ok(admitted) => admitted,
        Err(r) => return *r,
    };
    let Some(value) = parse_strict(&body, &["source_ids"]) else {
        return reason_response("invalid_request");
    };
    let Some(source_ids) = string_array(value.get("source_ids")) else {
        return reason_response("invalid_request");
    };
    if source_ids.len() > linchpin_assistant::MAX_SOURCES || source_ids.iter().any(|id| id.len() > MAX_SOURCE_ID_BYTES) {
        return reason_response("invalid_request");
    }
    let mut sources = Vec::new();
    let mut binding_notices = Vec::new();
    let mut versions = Vec::new();
    for id in &source_ids {
        match registry_source(id) {
            Some(src) => {
                versions.push(src.version.to_owned());
                binding_notices.push(SourceNotice {
                    id: src.id.to_owned(),
                    codes: src.notices.iter().map(|c| c.to_string()).collect(),
                    skipped_pages: src.skipped_pages.to_vec(),
                });
                sources.push(json!({
                    "id": src.id, "title": src.title, "usable": true,
                    "notices": src.notices, "skipped_pages": src.skipped_pages,
                }));
            }
            None => {
                versions.push(String::new());
                sources.push(json!({"id": id, "usable": false, "reason": unusable_reason(id)}));
            }
        }
    }
    let token = new_token();
    let now = now_secs();
    let mut tokens = assistant.tokens.lock().unwrap();
    tokens.retain(|_, binding| now.saturating_sub(binding.issued_at) <= TOKEN_TTL_SECS);
    tokens.insert(token.clone(), Binding { user_id, session, source_ids, versions, notices: binding_notices, issued_at: now });
    drop(tokens);
    json_response(
        StatusCode::OK,
        json!({
            "workflow": "answer-from-sources",
            "workflow_version": 1,
            "preflight_token": token,
            "policy_revision": POLICY_REVISION,
            "model_label": assistant.label(),
            "processing_host_label": "Firm processing host",
            "limits": {"max_sources": linchpin_assistant::MAX_SOURCES, "max_question_chars": linchpin_assistant::MAX_QUESTION_CHARS},
            "sources": sources,
        }),
    )
}

/// A run that passed every check. Its token is used, and it has a place at the model.
struct Accepted {
    binding: Binding,
    sources: Vec<Source>,
    permit: Option<tokio::sync::OwnedSemaphorePermit>,
}

impl AssistantState {
    /// Checks the token, takes a place at the model and removes the token, as one step. A refusal leaves the token as it was:
    /// another person or session cannot use up the token, and `busy` comes only after the refusals that a retry cannot correct.
    fn accept(
        &self,
        token: &str,
        (user, session): (&str, &str),
        revision: &str,
        source_ids: &[String],
        question: &str,
    ) -> Result<Accepted, &'static str> {
        let mut tokens = self.tokens.lock().unwrap();
        let binding = tokens.get(token).ok_or("preflight_expired")?;
        if binding.user_id != user
            || binding.session != session
            || binding.source_ids != source_ids
            || now_secs().saturating_sub(binding.issued_at) > TOKEN_TTL_SECS
        {
            return Err("preflight_expired");
        }
        if revision != POLICY_REVISION {
            return Err("policy_stale");
        }
        // Unusable or changed sources fail before any model call.
        let mut sources: Vec<Source> = Vec::new();
        for (id, version) in source_ids.iter().zip(binding.versions.iter()) {
            match registry_source(id) {
                Some(src) if src.version == version => sources.push(Source::new(src.id, src.text)),
                Some(_) => return Err("source_changed"),
                None => return Err(unusable_reason(id)),
            }
        }
        if sources.iter().map(|s| s.text.len()).sum::<usize>() > MAX_SOURCE_BYTES {
            return Err("too_large");
        }
        let permit = match &self.mode {
            AssistantMode::Loopback { .. } => Some(Arc::clone(&self.workers).try_acquire_owned().map_err(|_| "busy")?),
            AssistantMode::Mock if question == "mock:error-pre:busy" => return Err("busy"),
            AssistantMode::Mock | AssistantMode::Disabled => None,
        };
        let binding = tokens.remove(token).ok_or("preflight_expired")?;
        Ok(Accepted { binding, sources, permit })
    }
}

// ── runs ───────────────────────────────────────────────────────────────────

pub async fn runs(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    let (assistant, user_id, session) = match admit(&state, &headers).await {
        Ok(admitted) => admitted,
        Err(r) => return *r,
    };
    let Some(value) = parse_strict(&body, &["preflight_token", "policy_revision", "source_ids", "question"]) else {
        return reason_response("invalid_request");
    };
    let (Some(token), Some(revision), Some(source_ids), Some(question)) = (
        value.get("preflight_token").and_then(Value::as_str),
        value.get("policy_revision").and_then(Value::as_str),
        string_array(value.get("source_ids")),
        value.get("question").and_then(Value::as_str),
    ) else {
        return reason_response("invalid_request");
    };
    if question.trim().is_empty()
        || question.chars().count() > linchpin_assistant::MAX_QUESTION_CHARS
        || source_ids.len() > linchpin_assistant::MAX_SOURCES
    {
        return reason_response("invalid_request");
    }
    let accepted = match assistant.accept(token, (&user_id, &session), revision, &source_ids, question) {
        Ok(accepted) => accepted,
        Err(reason) => return reason_response(reason),
    };
    let Accepted { binding, sources: resolved, permit } = accepted;
    match &assistant.mode {
        AssistantMode::Disabled => reason_response("not_entitled"),
        AssistantMode::Mock => mock_run(question, &resolved, &binding),
        // The model call blocks for up to its read timeout, so it must not hold a server thread.
        AssistantMode::Loopback { client, .. } => {
            let (client, question) = (client.clone(), question.to_owned());
            let result = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                loopback_run(&client, &question, &resolved, &binding)
            })
            .await
            .unwrap_or_else(|_| reason_response("internal"));
            // Re-check entitlement after model call; access may have been revoked.
            let Ok((_, session)) = assistant_identity(&state, &headers).await else {
                return reason_response("not_entitled");
            };
            if !assistant_entitled(&state, &assistant, session).await {
                return reason_response("not_entitled");
            }
            result
        }
    }
}

fn mock_run(question: &str, sources: &[Source], binding: &Binding) -> Response {
    let notices = notices_value(&binding.notices);
    let first = sources.first().map(|s| s.id.clone()).unwrap_or_default();
    if let Some(reason) = question.strip_prefix("mock:error-pre:") {
        return reason_response(if reason.is_empty() { "internal" } else { reason });
    }
    if let Some(reason) = question.strip_prefix("mock:error-post:") {
        let mut out = sse_event("delta", json!({"text": "Partial "}));
        out.push_str(&sse_event("error", json!({"reason": if reason.is_empty() { "internal" } else { reason }})));
        return sse(&out);
    }
    let (answer, support, citations, removed) = if question.starts_with("mock:unsupported") {
        ("The sources do not answer this question.".to_owned(), "unsupported", json!([]), 0)
    } else if question.starts_with("mock:partial") {
        (
            "The lease ends on 31 March 2027 [1]. The rent figure is not stated in the sources.".to_owned(),
            "partial",
            json!([{"marker": 1, "source_id": first, "pages": [2]}]),
            1,
        )
    } else if let Some(code) = question.strip_prefix("mock:notice:") {
        let mut n = binding.notices.clone();
        if let Some(first_notice) = n.first_mut()
            && !first_notice.codes.iter().any(|c| c == code)
        {
            first_notice.codes.push(code.to_owned());
        }
        return sse(&done_event(
            "The lease ends on 31 March 2027 [1].".to_owned(),
            "supported",
            json!([{"marker": 1, "source_id": first, "pages": [2]}]),
            notices_value(&n),
            0,
        ));
    } else {
        ("The lease ends on 31 March 2027 [1].".to_owned(), "supported", json!([{"marker": 1, "source_id": first, "pages": [2]}]), 0)
    };
    if question.starts_with("mock:slow") {
        let mut out = String::new();
        for word in ["The ", "lease ", "ends ", "on ", "31 March 2027 [1]."] {
            std::thread::sleep(Duration::from_millis(20));
            out.push_str(&sse_event("delta", json!({"text": word})));
        }
        out.push_str(&done_event(answer, support, citations, notices, removed));
        return sse(&out);
    }
    let mut out = sse_event("delta", json!({"text": answer}));
    out.push_str(&done_event(answer, support, citations, notices, removed));
    sse(&out)
}

// ── loopback dispatch ──────────────────────────────────────────────────────

struct LoopbackProvider {
    client: Arc<OpenAiClient>,
}

impl ChatProvider for LoopbackProvider {
    fn complete(&self, messages: &[ProviderMessage], sink: &mut dyn FnMut(&str) -> std::ops::ControlFlow<()>) -> Result<String, ProviderError> {
        let mapped: Vec<Message> = messages
            .iter()
            .map(|m| match m {
                ProviderMessage::System(text) => Message::System(text.clone()),
                ProviderMessage::User(text) => Message::User(text.clone()),
                ProviderMessage::Source { id, text, .. } => Message::Tool { id: id.clone(), text: text.clone() },
            })
            .collect();
        self.client.complete(&mapped, sink).map_err(|e| {
            ProviderError::new(match e.kind {
                LlmProviderErrorKind::Unavailable => ProviderErrorKind::Unavailable,
                LlmProviderErrorKind::BadResponse => ProviderErrorKind::BadResponse,
                LlmProviderErrorKind::Timeout => ProviderErrorKind::Timeout,
                LlmProviderErrorKind::TooLarge => ProviderErrorKind::TooLarge,
                LlmProviderErrorKind::Cancelled => ProviderErrorKind::Cancelled,
            })
        })
    }
}

fn loopback_run(client: &Arc<OpenAiClient>, question: &str, sources: &[Source], binding: &Binding) -> Response {
    let provider = Box::new(LoopbackProvider { client: client.clone() });
    let pipeline = Pipeline::builder().max_len(MAX_SOURCE_BYTES + linchpin_assistant::MAX_QUESTION_CHARS * 4).build();
    let answerer = Answerer::new(provider, pipeline, MAX_SOURCE_BYTES);
    let request = AnswerRequest::new(question, sources.to_vec());
    let mut deltas: Vec<String> = Vec::new();
    let result = answerer.answer("assistant-run", &request, &mut |d: &str| {
        deltas.push(d.to_owned());
        std::ops::ControlFlow::Continue(())
    });
    let mut out = String::new();
    for d in &deltas {
        out.push_str(&sse_event("delta", json!({"text": d})));
    }
    match result {
        Ok(answer) => {
            let citations: Value = answer.citations.iter().map(|c| json!({"marker": c.marker, "source_id": c.source_id})).collect();
            out.push_str(&done_event(
                answer.text,
                answer.support.as_str(),
                citations,
                notices_value(&binding.notices),
                answer.removed_citations as u64,
            ));
            sse(&out)
        }
        Err(err) if deltas.is_empty() => reason_response(err.reason()),
        Err(err) => {
            out.push_str(&sse_event("error", json!({"reason": err.reason()})));
            sse(&out)
        }
    }
}

use linchpin_auth_client::{
    admission::{AiAdmission, Phase},
    session_bridge::SessionBridge,
};

pub trait TestAccess: Send + Sync {
    fn management_actor(&self, subject: &Secret, phase: Phase, op: linchpin_auth_client::admission::AiOperation) -> Option<String>;
    fn delegate(&self, session: Secret) -> Option<Secret>;
    fn actor(&self, subject: &Secret, phase: Phase) -> Option<String>;
}
pub struct ModelAccess {
    pub bridge: SessionBridge,
    pub admission: AiAdmission,
}
impl TestAccess for ModelAccess {
    fn management_actor(&self, subject: &Secret, phase: Phase, op: linchpin_auth_client::admission::AiOperation) -> Option<String> {
        self.admission.check_management(subject, phase, op).ok()
    }
    fn delegate(&self, session: Secret) -> Option<Secret> {
        self.bridge.exchange(session).ok().map(|d| d.token)
    }
    fn actor(&self, subject: &Secret, phase: Phase) -> Option<String> {
        self.admission.check_test(subject, phase).ok()
    }
}

pub(crate) enum TestResult {
    Answered,
    Busy,
    Retry,
    Denied,
    Unreachable,
    Timeout,
    Invalid,
    TooLarge,
}

impl AssistantState {
    pub(crate) async fn test_model(&self, session: Secret, user: String) -> TestResult {
        use TestResult::*;
        let (AssistantMode::Loopback { client, .. }, Some(lock)) = (&self.mode, &self.test) else { return Denied };
        let Ok(guard) = lock.clone().try_lock_owned() else { return Busy };
        let Ok(permit) = Arc::clone(&self.workers).try_acquire_owned() else { return Busy };
        let access = Arc::new(guard);
        let check = access.clone();
        let actor = user.clone();
        let admission = tokio::task::spawn_blocking(move || {
            let subject = check.delegate(session).ok_or(Retry)?;
            if check.actor(&subject, Phase::Admission).as_ref() != Some(&actor) {
                return Err(Denied);
            }
            Ok(subject)
        })
        .await
        .unwrap_or(Err(Denied));
        let subject = match admission {
            Ok(token) => Arc::new(token),
            Err(reason) => return reason,
        };
        let (check, token, actor, client) = (access.clone(), subject.clone(), user.clone(), client.clone());
        // A slow stream can outlive the page deadline. Keep the slot until the worker exits.
        let deadline = std::time::Instant::now() + MODEL_TIMEOUT;
        let worker = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            use linchpin_guard::{Decision, FailMode, GuardRequest, Message as GuardMessage, Role};
            const PROMPT: &str = "Reply with the word ready.";
            let pipeline = Pipeline::builder().build();
            let (decision, request) = pipeline.run(GuardRequest::new("ai-test", vec![GuardMessage::new(Role::User, PROMPT.to_owned())]));
            if pipeline.fail_mode() == FailMode::FailOpen
                || !matches!(decision, Decision::Allow)
                || !matches!(request.messages.as_slice(), [m] if m.role == Role::User && m.text == PROMPT)
                || check.actor(&token, Phase::Effect).as_ref() != Some(&actor)
            {
                return Denied;
            }
            if std::time::Instant::now() >= deadline {
                return Timeout;
            }
            let mut sink =
                |_: &str| if std::time::Instant::now() >= deadline { std::ops::ControlFlow::Break(()) } else { std::ops::ControlFlow::Continue(()) };
            match client.complete(&[Message::User(PROMPT.to_owned())], &mut sink) {
                Ok(text) if !text.trim().is_empty() => Answered,
                Ok(_) => Invalid,
                Err(e) => match e.kind {
                    LlmProviderErrorKind::Unavailable => Unreachable,
                    LlmProviderErrorKind::Timeout => Timeout,
                    LlmProviderErrorKind::TooLarge => TooLarge,
                    LlmProviderErrorKind::BadResponse => Invalid,
                    LlmProviderErrorKind::Cancelled => Timeout,
                },
            }
        });
        let outcome = match tokio::time::timeout_at(deadline.into(), worker).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => return Denied,
            Err(_) => Timeout,
        };
        tokio::task::spawn_blocking(move || if access.actor(&subject, Phase::Disclosure).as_ref() == Some(&user) { outcome } else { Denied })
            .await
            .unwrap_or(Denied)
    }
}
