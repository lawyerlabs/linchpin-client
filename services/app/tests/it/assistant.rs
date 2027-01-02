//! Integration tests for the `answer-from-sources` assistant routes
//! (B2 mock + B5 fail-closed behaviour). Synthetic sources only.

use super::*;
use axum::body::to_bytes;
use linchpin_app::assistant::AssistantState;
use serde_json::{Value, json};

fn assistant_state() -> AppState {
    let mut s = make_staff_state();
    s.assistant = Some(AssistantState::mock());
    s
}

fn assistant_state_shared(assistant: &std::sync::Arc<AssistantState>) -> AppState {
    let mut s = make_staff_state();
    s.assistant = Some(assistant.clone());
    s
}

async fn post(state: AppState, path: &str, body: &str, origin: Option<&str>, cookie: Option<&str>) -> (StatusCode, String) {
    let mut b = Request::builder().method("POST").uri(path).header(header::HOST, HOST).header(header::CONTENT_TYPE, "application/json");
    if let Some(o) = origin {
        b = b.header(header::ORIGIN, o);
    }
    if let Some(c) = cookie {
        b = b.header(header::COOKIE, c);
    }
    let r = routes(state).oneshot(b.body(Body::from(body.to_owned())).unwrap()).await.unwrap();
    let status = r.status();
    let bytes = to_bytes(r.into_body(), usize::MAX).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

fn session() -> String {
    format!("__Host-auth-session={SESSION}")
}

async fn preflight_token() -> (String, String, std::sync::Arc<AssistantState>) {
    let assistant = AssistantState::mock();
    let (s, body) = post(
        assistant_state_shared(&assistant),
        "/app/assistant/api/preflight",
        r#"{"source_ids":["doc_7f3a","doc_91c2"]}"#,
        Some(&format!("https://{HOST}")),
        Some(&session()),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["workflow"], "answer-from-sources");
    assert_eq!(v["sources"][0]["usable"], true);
    assert_eq!(v["sources"][0]["title"], "Lease draft v3.pdf");
    (v["preflight_token"].as_str().unwrap().to_owned(), v["policy_revision"].as_str().unwrap().to_owned(), assistant)
}

async fn run(assistant: &std::sync::Arc<AssistantState>, token: &str, revision: &str, question: &str) -> (StatusCode, String) {
    post(
        assistant_state_shared(assistant),
        "/app/assistant/api/runs",
        &serde_json::to_string(&json!({
            "preflight_token": token,
            "policy_revision": revision,
            "source_ids": ["doc_7f3a", "doc_91c2"],
            "question": question,
        }))
        .unwrap(),
        Some(&format!("https://{HOST}")),
        Some(&session()),
    )
    .await
}

#[tokio::test]
async fn preflight_reports_usable_and_denied_sources() {
    let (s, body) = post(
        assistant_state(),
        "/app/assistant/api/preflight",
        r#"{"source_ids":["doc_7f3a","doc_denied"]}"#,
        Some(&format!("https://{HOST}")),
        Some(&session()),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["sources"][1]["usable"], false);
    assert_eq!(v["sources"][1]["reason"], "source_denied");
    assert!(v["sources"][1].get("title").is_none(), "denied source must not leak metadata");
}

#[tokio::test]
async fn preflight_requires_session_and_exact_origin() {
    let (s, body) =
        post(assistant_state(), "/app/assistant/api/preflight", r#"{"source_ids":["doc_7f3a"]}"#, Some(&format!("https://{HOST}")), None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["reason"], "session_expired");
    let (s, body) =
        post(assistant_state(), "/app/assistant/api/preflight", r#"{"source_ids":["doc_7f3a"]}"#, Some("https://evil.example"), Some(&session()))
            .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["reason"], "forbidden_origin");
}

#[tokio::test]
async fn preflight_rejects_unknown_fields() {
    let (s, body) = post(
        assistant_state(),
        "/app/assistant/api/preflight",
        r#"{"source_ids":["doc_7f3a"],"model":"other"}"#,
        Some(&format!("https://{HOST}")),
        Some(&session()),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["reason"], "invalid_request");
}

#[tokio::test]
async fn run_returns_supported_answer_with_citation() {
    let (token, revision, assistant) = preflight_token().await;
    let (s, body) = run(&assistant, &token, &revision, "When does the lease end?").await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert!(body.contains("event: delta"), "{body}");
    assert!(body.contains("event: done"), "{body}");
    assert!(body.contains("\"support\":\"supported\""), "{body}");
    assert!(body.contains("\"source_id\":\"doc_7f3a\""), "{body}");
}

async fn fresh_run(assistant: &std::sync::Arc<AssistantState>, question: &str) -> (StatusCode, String) {
    let (token, revision, _) = preflight_token_with(assistant).await;
    run(assistant, &token, &revision, question).await
}

async fn preflight_token_with(assistant: &std::sync::Arc<AssistantState>) -> (String, String, std::sync::Arc<AssistantState>) {
    let (s, body) = post(
        assistant_state_shared(assistant),
        "/app/assistant/api/preflight",
        r#"{"source_ids":["doc_7f3a","doc_91c2"]}"#,
        Some(&format!("https://{HOST}")),
        Some(&session()),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    (v["preflight_token"].as_str().unwrap().to_owned(), v["policy_revision"].as_str().unwrap().to_owned(), assistant.clone())
}

#[tokio::test]
async fn run_mock_scenarios() {
    let assistant = AssistantState::mock();
    let (_, body) = fresh_run(&assistant, "mock:unsupported").await;
    assert!(body.contains("\"support\":\"unsupported\""), "{body}");
    let (_, body) = fresh_run(&assistant, "mock:partial").await;
    assert!(body.contains("\"support\":\"partial\""), "{body}");
    assert!(body.contains("\"removed_citations\":1"), "{body}");
    let (_, body) = fresh_run(&assistant, "mock:notice:conversion_incomplete").await;
    assert!(body.contains("conversion_incomplete"), "{body}");
}

#[tokio::test]
async fn run_error_pre_and_post() {
    let assistant = AssistantState::mock();
    let (s, body) = fresh_run(&assistant, "mock:error-pre:model_unavailable").await;
    assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["reason"], "model_unavailable");
    let (s, body) = fresh_run(&assistant, "mock:error-post:timeout").await;
    assert_eq!(s, StatusCode::OK);
    assert!(body.contains("event: error"), "{body}");
    assert!(body.contains("\"reason\":\"timeout\""), "{body}");
}

#[tokio::test]
async fn run_rejects_unknown_token_and_stale_revision() {
    let (_, revision, assistant) = preflight_token().await;
    let (s, body) = run(&assistant, "no-such-token", &revision, "hi").await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["reason"], "preflight_expired");
    let (token, _, assistant) = preflight_token().await;
    let (s, body) = run(&assistant, &token, "stale", "hi").await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["reason"], "policy_stale");
}

#[tokio::test]
async fn run_consumes_token_first_use_reuse_returns_expired() {
    let (token, revision, assistant) = preflight_token().await;
    let (s, body) = run(&assistant, &token, &revision, "When does the lease end?").await;
    assert_eq!(s, StatusCode::OK, "first use must succeed: {body}");
    let (s, body) = run(&assistant, &token, &revision, "When does the lease end?").await;
    assert_eq!(s, StatusCode::CONFLICT, "reuse must fail: {body}");
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["reason"], "preflight_expired");
}

#[tokio::test]
async fn assistant_disabled_fails_closed_with_not_entitled() {
    let (s, body) = post(
        make_staff_state(),
        "/app/assistant/api/preflight",
        r#"{"source_ids":["doc_7f3a"]}"#,
        Some(&format!("https://{HOST}")),
        Some(&session()),
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["reason"], "not_entitled");
}

#[test]
fn loopback_mode_requires_literal_loopback_host() {
    assert!(AssistantState::loopback("http://example.com", "test-model").is_none());
    assert!(AssistantState::loopback("http://127.0.0.1:8096", "test-model").is_some());
    assert!(AssistantState::loopback("http://[::1]:8096", "test-model").is_some());
}

pub(super) fn plan_stub_with_chat(chat: bool) -> Arc<dyn PlanExchange> {
    struct Stub {
        chat: bool,
    }
    impl PlanExchange for Stub {
        fn read(&self, _product: PlanProduct, _session: Secret) -> Result<PlanSnapshot, PlanBridgeError> {
            let modules = if self.chat {
                Some(vec![linchpin_auth_client::entitlement::ModuleRow {
                    module: linchpin_auth_client::entitlement::ModuleId::Chat,
                    state: linchpin_auth_client::entitlement::ModuleState::Included,
                    expires_at: Some(9_999_999_999),
                    used: None,
                    limit: None,
                    remaining: None,
                    resets_at: None,
                }])
            } else {
                None
            };
            Ok(PlanSnapshot {
                plan: linchpin_auth_client::plan::PlanKind::Free,
                used: 0,
                limit: Some(5),
                remaining: Some(5),
                resets_at: 9_999_999_999,
                observed_at: 1_000_000,
                entitlement_expires_at: None,
                modules,
            })
        }
        fn activate(&self, _product: PlanProduct, _session: Secret, _receipt: &str) -> Result<PlanSnapshot, PlanBridgeError> {
            Err(PlanBridgeError::Unavailable)
        }
        fn admit_activation(&self, _product: PlanProduct, _session: Secret) -> Result<(), PlanBridgeError> {
            Err(PlanBridgeError::Unavailable)
        }
    }
    Arc::new(Stub { chat })
}

fn loopback_state(plan: Option<Arc<dyn PlanExchange>>) -> AppState {
    let mut s = make_staff_state();
    s.plan = plan;
    s.assistant = AssistantState::loopback("http://127.0.0.1:1", "test-model");
    s
}

#[tokio::test]
async fn loopback_preflight_fails_closed_without_chat_grant() {
    for plan in [None, Some(plan_stub_with_chat(false))] {
        let (s, body) = post(
            loopback_state(plan),
            "/app/assistant/api/preflight",
            r#"{"source_ids":["doc_7f3a"]}"#,
            Some(&format!("https://{HOST}")),
            Some(&session()),
        )
        .await;
        assert_eq!(s, StatusCode::NOT_FOUND, "{body}");
        assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["reason"], "not_entitled");
    }
}

#[tokio::test]
async fn loopback_preflight_passes_entitlement_gate_with_chat_grant() {
    let (s, body) = post(
        loopback_state(Some(plan_stub_with_chat(true))),
        "/app/assistant/api/preflight",
        r#"{"source_ids":["doc_7f3a"]}"#,
        Some(&format!("https://{HOST}")),
        Some(&session()),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["model_label"], "test-model");
    assert!(v["preflight_token"].as_str().is_some_and(|t| !t.is_empty()));
}

#[tokio::test]
async fn preflight_rejects_a_long_source_id() {
    let body = json!({"source_ids": ["x".repeat(65)]}).to_string();
    let (s, body) = post(assistant_state(), "/app/assistant/api/preflight", &body, Some(&format!("https://{HOST}")), Some(&session())).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["reason"], "invalid_request");
}

/// This test has one server thread, so a model call that blocks it would delay the health check.
#[tokio::test]
async fn a_slow_model_does_not_stop_other_requests() {
    let model = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let state = AssistantState::loopback(&format!("http://{}", model.local_addr().unwrap()), "test-model");
    let (called, wait_for_call) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let stub = std::thread::spawn(move || {
        let connection = model.accept().unwrap();
        called.send(()).unwrap();
        // Holds the connection open without a reply.
        let held = released.recv_timeout(std::time::Duration::from_secs(5)).is_ok();
        drop(connection);
        held
    });
    let app = || {
        let mut s = loopback_state(Some(plan_stub_with_chat(true)));
        s.assistant = state.clone();
        s
    };
    let origin = format!("https://{HOST}");
    let (_, body) = post(app(), "/app/assistant/api/preflight", r#"{"source_ids":["doc_7f3a"]}"#, Some(&origin), Some(&session())).await;
    let token = serde_json::from_str::<Value>(&body).unwrap()["preflight_token"].as_str().unwrap().to_owned();
    let request = json!({
        "preflight_token": token,
        "policy_revision": linchpin_app::assistant::POLICY_REVISION,
        "source_ids": ["doc_7f3a"],
        "question": "When does the lease end?",
    })
    .to_string();
    let run_app = app();
    let run = tokio::spawn(async move { post(run_app, "/app/assistant/api/runs", &request, Some(&origin), Some(&session())).await });
    tokio::task::spawn_blocking(move || wait_for_call.recv().unwrap()).await.unwrap();
    let health = Request::builder().uri("/health").header(header::HOST, HOST).body(Body::empty()).unwrap();
    assert_eq!(routes(app()).oneshot(health).await.unwrap().status(), StatusCode::OK);
    let _ = release.send(());
    assert!(tokio::task::spawn_blocking(move || stub.join().unwrap()).await.unwrap(), "the health check waited for the model");
    run.await.unwrap();
}

/// A local model that answers only when the test releases the call. Calls wait in the order of their start.
struct Gated {
    assistant: Arc<AssistantState>,
    started: Arc<tokio::sync::Semaphore>,
    release: Arc<tokio::sync::Semaphore>,
}

const MODEL_ANSWER: &str = "The lease ends on 31 March 2027 [1]. Model marker.";

impl Gated {
    async fn new() -> Self {
        let (started, release) = (Arc::new(tokio::sync::Semaphore::new(0)), Arc::new(tokio::sync::Semaphore::new(0)));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (begun, gate) = (started.clone(), release.clone());
        let model = axum::Router::new().route(
            "/v1/chat/completions",
            axum::routing::post(move || {
                let (begun, gate) = (begun.clone(), gate.clone());
                async move {
                    begun.add_permits(1);
                    gate.acquire().await.unwrap().forget();
                    let chunk = json!({"choices": [{"delta": {"content": MODEL_ANSWER}, "finish_reason": "stop"}]});
                    format!("data: {chunk}\n\ndata: [DONE]\n\n")
                }
            }),
        );
        tokio::spawn(async move { axum::serve(listener, model).await.unwrap() });
        let assistant = AssistantState::configured(&url, "sample", Some(Box::new(ai::Access(None)))).unwrap();
        Self { assistant, started, release }
    }

    fn state(&self) -> AppState {
        let mut s = make_staff_state();
        s.plan = Some(plan_stub_with_chat(true));
        s.assistant = Some(self.assistant.clone());
        s
    }

    async fn wait_for_calls(&self, calls: u32) {
        let begun = tokio::time::timeout(std::time::Duration::from_secs(5), self.started.acquire_many(calls));
        begun.await.expect("the model did not get the calls").unwrap().forget();
    }

    /// Starts a run and waits until the model has the call.
    async fn start(&self) -> tokio::task::JoinHandle<(StatusCode, String)> {
        let body = run_body(&fresh_token(self.state()).await);
        let run = tokio::spawn(send_run(self.state(), body, session()));
        self.wait_for_calls(1).await;
        run
    }
}

async fn fresh_token(state: AppState) -> String {
    let (status, body) =
        post(state, "/app/assistant/api/preflight", r#"{"source_ids":["doc_7f3a"]}"#, Some(&format!("https://{HOST}")), Some(&session())).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    serde_json::from_str::<Value>(&body).unwrap()["preflight_token"].as_str().unwrap().to_owned()
}

fn run_body(token: &str) -> Value {
    json!({
        "preflight_token": token,
        "policy_revision": linchpin_app::assistant::POLICY_REVISION,
        "source_ids": ["doc_7f3a"],
        "question": "When does the lease end?",
    })
}

async fn send_run(state: AppState, body: Value, cookie: String) -> (StatusCode, String) {
    post(state, "/app/assistant/api/runs", &body.to_string(), Some(&format!("https://{HOST}")), Some(&cookie)).await
}

fn assert_refused((status, body): (StatusCode, String), expected: StatusCode, reason: &str) {
    assert_eq!((status, serde_json::from_str::<Value>(&body).unwrap()), (expected, json!({"reason": reason})));
}

#[tokio::test]
async fn a_fifth_call_is_busy_and_keeps_its_token() {
    let model = Gated::new().await;
    let fifth = run_body(&fresh_token(model.state()).await);
    let used = run_body(&fresh_token(model.state()).await);
    let mut runs = vec![tokio::spawn(send_run(model.state(), used.clone(), session()))];
    model.wait_for_calls(1).await;
    for _ in 0..3 {
        runs.push(model.start().await);
    }
    // A refusal that a retry cannot correct comes before `busy`.
    assert_refused(send_run(model.state(), run_body("unknown"), session()).await, StatusCode::CONFLICT, "preflight_expired");
    assert_refused(send_run(model.state(), used, session()).await, StatusCode::CONFLICT, "preflight_expired");
    let mut stale = fifth.clone();
    stale["policy_revision"] = "old".into();
    assert_refused(send_run(model.state(), stale, session()).await, StatusCode::CONFLICT, "policy_stale");
    assert_refused(send_run(model.state(), fifth.clone(), session()).await, StatusCode::TOO_MANY_REQUESTS, "busy");
    // The test of the administrator uses the same places.
    let mut admin = make_state_with_plan(true, plan_stub_with_chat(true));
    admin.assistant = Some(model.assistant.clone());
    assert_eq!(ai::post(admin, &format!("https://{HOST}"), "").await.0, StatusCode::CONFLICT);
    assert_eq!(model.started.available_permits(), 0, "a refused call came to the model");
    model.release.add_permits(4);
    for run in runs {
        assert_eq!(run.await.unwrap().0, StatusCode::OK);
    }
    model.release.add_permits(1);
    let (status, body) = send_run(model.state(), fifth.clone(), session()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains("event: done") && body.contains("Model marker."), "{body}");
    assert_refused(send_run(model.state(), fifth, session()).await, StatusCode::CONFLICT, "preflight_expired");
}

#[tokio::test]
async fn another_person_or_session_cannot_use_a_token_or_use_it_up() {
    struct Other;
    impl Exchange for Other {
        fn exchange(&self, _: Secret) -> AuthResult<()> {
            Ok(())
        }
        fn exchange_identity(&self, _: Secret) -> AuthResult<(String, bool)> {
            Ok(("another-person".to_owned(), false))
        }
    }
    let assistant = AssistantState::mock();
    let state = || assistant_state_shared(&assistant);
    let body = run_body(&fresh_token(state()).await);
    let mut person = state();
    person.bridge = Arc::new(Other);
    assert_refused(send_run(person, body.clone(), session()).await, StatusCode::CONFLICT, "preflight_expired");
    let cookie = format!("__Host-auth-session={}", "c".repeat(SESSION.len()));
    assert_ne!(cookie, session());
    assert_refused(send_run(state(), body.clone(), cookie).await, StatusCode::CONFLICT, "preflight_expired");
    assert_eq!(send_run(state(), body.clone(), session()).await.0, StatusCode::OK);
    assert_refused(send_run(state(), body, session()).await, StatusCode::CONFLICT, "preflight_expired");
}

#[tokio::test]
async fn the_mock_keeps_a_token_when_it_is_busy() {
    let (token, revision, assistant) = preflight_token().await;
    assert_refused(run(&assistant, &token, &revision, "mock:error-pre:busy").await, StatusCode::TOO_MANY_REQUESTS, "busy");
    assert_eq!(run(&assistant, &token, &revision, "When does the lease end?").await.0, StatusCode::OK);
}

/// A mutable plan that allows changing the chat grant at runtime.
struct MutableChatPlan {
    chat: Arc<std::sync::Mutex<bool>>,
}

impl PlanExchange for MutableChatPlan {
    fn read(&self, _product: PlanProduct, _session: Secret) -> Result<PlanSnapshot, PlanBridgeError> {
        let chat = *self.chat.lock().unwrap();
        let modules = if chat {
            Some(vec![linchpin_auth_client::entitlement::ModuleRow {
                module: linchpin_auth_client::entitlement::ModuleId::Chat,
                state: linchpin_auth_client::entitlement::ModuleState::Included,
                expires_at: Some(9_999_999_999),
                used: None,
                limit: None,
                remaining: None,
                resets_at: None,
            }])
        } else {
            None
        };
        Ok(PlanSnapshot {
            plan: linchpin_auth_client::plan::PlanKind::Free,
            used: 0,
            limit: Some(5),
            remaining: Some(5),
            resets_at: 9_999_999_999,
            observed_at: 1_000_000,
            entitlement_expires_at: None,
            modules,
        })
    }
    fn activate(&self, _product: PlanProduct, _session: Secret, _receipt: &str) -> Result<PlanSnapshot, PlanBridgeError> {
        Err(PlanBridgeError::Unavailable)
    }
    fn admit_activation(&self, _product: PlanProduct, _session: Secret) -> Result<(), PlanBridgeError> {
        Err(PlanBridgeError::Unavailable)
    }
}

#[tokio::test]
async fn access_removed_during_a_model_call_withholds_the_answer() {
    let model = Gated::new().await;
    let chat = Arc::new(std::sync::Mutex::new(true));
    let mut state = model.state();
    state.plan = Some(Arc::new(MutableChatPlan { chat: chat.clone() }));
    let body = run_body(&fresh_token(state.clone()).await);
    let run = tokio::spawn(send_run(state, body, session()));
    model.wait_for_calls(1).await;
    *chat.lock().unwrap() = false;
    // The model gives a complete answer, and the person does not get it.
    model.release.add_permits(1);
    assert_refused(run.await.unwrap(), StatusCode::NOT_FOUND, "not_entitled");
    assert_eq!(model.release.available_permits(), 0, "the model did not answer");
}

#[tokio::test]
async fn a_call_keeps_its_place_after_the_person_leaves() {
    let model = Gated::new().await;
    let left = model.start().await;
    let mut runs = Vec::new();
    for _ in 0..3 {
        runs.push(model.start().await);
    }
    let probe = run_body(&fresh_token(model.state()).await);
    left.abort();
    assert!(left.await.unwrap_err().is_cancelled());
    assert_refused(send_run(model.state(), probe.clone(), session()).await, StatusCode::TOO_MANY_REQUESTS, "busy");
    // Only the call that the person left ends. The other three still have their places.
    model.release.add_permits(1);
    let waiting = async {
        loop {
            let run = tokio::spawn(send_run(model.state(), probe.clone(), session()));
            tokio::select! {
                begun = model.started.acquire() => {
                    begun.unwrap().forget();
                    runs.push(run);
                    return;
                }
                () = async { while !run.is_finished() { tokio::time::sleep(std::time::Duration::from_millis(5)).await } } => {}
            }
            assert_refused(run.await.unwrap(), StatusCode::TOO_MANY_REQUESTS, "busy");
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(5), waiting).await.expect("the place stayed taken");
    assert!(runs.iter().all(|run| !run.is_finished()));
    model.release.add_permits(4);
    for run in runs {
        assert_eq!(run.await.unwrap().0, StatusCode::OK);
    }
}
