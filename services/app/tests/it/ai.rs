use super::*;
use linchpin_app::assistant::AssistantState;

async fn read(state: AppState, search: bool) -> (StatusCode, String) {
    let request = Request::builder().header(header::HOST, HOST).header(header::COOKIE, format!("__Host-auth-session={SESSION}"));
    let request = if search {
        request
            .method("POST")
            .uri("/app/search")
            .header(header::ORIGIN, format!("https://{HOST}"))
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from("q=AI"))
    } else {
        request.uri("/app/admin/ai").body(Body::empty())
    };
    let response = routes(state).oneshot(request.unwrap()).await.unwrap();
    (response.status(), String::from_utf8(axum::body::to_bytes(response.into_body(), 65536).await.unwrap().to_vec()).unwrap())
}

#[tokio::test]
async fn local_configuration_is_read_only() {
    for (assistant, grant, expected) in [
        (None, None, "No AI model is configured"),
        (Some(AssistantState::disabled()), None, "No AI model is configured"),
        (Some(AssistantState::mock()), None, "Answers are samples"),
        (AssistantState::loopback("http://127.0.0.1:1", "sample:7b"), None, "cannot check your plan"),
        (AssistantState::loopback("http://127.0.0.1:1", "sample:7b"), Some(false), "does not include"),
        (AssistantState::loopback("http://127.0.0.1:1", "sample:7b"), Some(true), "sample:7b"),
        (AssistantState::loopback("http://127.0.0.1:1", "/private/<marker>?token=hidden-value"), Some(true), "Name hidden"),
    ] {
        let mut state = make_state(true);
        state.assistant = assistant;
        state.plan = grant.map(assistant::plan_stub_with_chat);
        let (status, html) = read(state, false).await;
        assert_eq!(status, StatusCode::OK);
        assert!(html.contains(expected), "{expected}");
        assert_eq!(html.matches("aria-current=\"page\"").count(), 1);
        assert_eq!(html.contains("Not tested on this page"), grant == Some(true));
        for forbidden in ["127.0.0.1", "/private", "marker", "hidden-value", "<form"] {
            assert!(!html.contains(forbidden), "{forbidden}");
        }
    }
}

#[tokio::test]
async fn only_admins_find_ai() {
    for (state, visible) in [(make_state(true), true), (make_staff_state(), false)] {
        let (status, html) = read(state, true).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(html.contains("/app/admin/ai"), visible);
    }
}

#[tokio::test]
async fn auth_outage_hides_configuration() {
    struct Offline;
    impl Exchange for Offline {
        fn exchange(&self, _: Secret) -> AuthResult<()> {
            Err(AuthError::Unavailable)
        }
        fn exchange_identity(&self, _: Secret) -> AuthResult<(String, bool)> {
            Err(AuthError::Unavailable)
        }
    }
    let mut state = make_state(true);
    state.bridge = Arc::new(Offline);
    let (status, html) = read(state, false).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(!html.contains("No AI model"));
}

use linchpin_app::assistant::TestAccess;
use linchpin_auth_client::admission::Phase;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Access(Option<Phase>);
impl TestAccess for Access {
    fn delegate(&self, _: Secret) -> Option<Secret> {
        Some(Secret::from_string("b".repeat(64)))
    }
    fn actor(&self, _: &Secret, phase: Phase) -> Option<String> {
        if self.0 == Some(phase) { None } else { Some(ADMIN_ID.to_owned()) }
    }
}

async fn post(state: AppState, origin: &str, body: &'static str) -> (StatusCode, String) {
    let request = Request::post("/app/admin/ai/test")
        .header(header::HOST, HOST)
        .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
        .header(header::ORIGIN, origin)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(body))
        .unwrap();
    let response = routes(state).oneshot(request).await.unwrap();
    (response.status(), String::from_utf8(axum::body::to_bytes(response.into_body(), 65536).await.unwrap().to_vec()).unwrap())
}

#[tokio::test]
async fn model_test_enforces_access_and_never_returns_text() {
    use tokio::sync::Notify;
    let calls = Arc::new(AtomicUsize::new(0));
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let model = {
        let (calls, started, release) = (calls.clone(), started.clone(), release.clone());
        axum::Router::new().route(
            "/v1/chat/completions",
            axum::routing::post(move |axum::Json(body): axum::Json<serde_json::Value>| async move {
                let n = calls.fetch_add(1, Ordering::SeqCst);
                assert_eq!(body["messages"], serde_json::json!([{"role":"user","content":"Reply with the word ready."}]));
                assert_eq!(body["model"], "sample");
                if n == 0 {
                    started.notify_one();
                    release.notified().await;
                }
                if n == 2 {
                    return "data: invalid\n".to_owned();
                }
                if n == 3 {
                    return "x".repeat(1024 * 1024 + 1);
                }
                "data: {\"choices\":[{\"delta\":{\"content\":\"private-marker\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".to_owned()
            }),
        )
    };
    let server = tokio::spawn(async move { axum::serve(listener, model).await.unwrap() });
    let origin = format!("https://{HOST}");
    let state = |deny| {
        let mut s = make_state_with_plan(true, assistant::plan_stub_with_chat(true));
        s.assistant = AssistantState::configured(&url, "sample", Some(Box::new(Access(deny))));
        s
    };
    let s = state(None);
    let settings = read(s.clone(), false).await.1;
    assert!(settings.contains("Local model configured.") && settings.contains("Not tested on this page"));
    assert!(settings.contains("checks permission and sends fixed text") && settings.contains("Test model sample"));
    assert!(!settings.contains("The model answered."));
    let mut staff = make_staff_state();
    staff.assistant = s.assistant.clone();
    staff.plan = s.plan.clone();
    let mut missing = s.clone();
    missing.plan = None;
    let mut excluded = s.clone();
    excluded.plan = Some(assistant::plan_stub_with_chat(false));
    for rejected in [staff, missing, excluded, state(Some(Phase::Admission)), state(Some(Phase::Effect))] {
        assert_eq!(post(rejected, &origin, "").await.0, StatusCode::FORBIDDEN);
    }
    assert_eq!(post(s.clone(), "https://wrong.invalid", "").await.0, StatusCode::FORBIDDEN);
    assert_eq!(post(s.clone(), &origin, "prompt=bad").await.0, StatusCode::BAD_REQUEST);
    for (uri, host, cookie, origins, kinds, expected) in [
        ("/app/admin/ai/test?retry=1", HOST, true, vec![origin.as_str()], vec!["application/x-www-form-urlencoded"], StatusCode::BAD_REQUEST),
        (
            "/app/admin/ai/test",
            "wrong.invalid",
            true,
            vec![origin.as_str()],
            vec!["application/x-www-form-urlencoded"],
            StatusCode::MISDIRECTED_REQUEST,
        ),
        ("/app/admin/ai/test", HOST, false, vec![origin.as_str()], vec!["application/x-www-form-urlencoded"], StatusCode::UNAUTHORIZED),
        ("/app/admin/ai/test", HOST, true, vec![], vec!["application/x-www-form-urlencoded"], StatusCode::FORBIDDEN),
        ("/app/admin/ai/test", HOST, true, vec![origin.as_str(), origin.as_str()], vec!["application/x-www-form-urlencoded"], StatusCode::FORBIDDEN),
        ("/app/admin/ai/test", HOST, true, vec![origin.as_str()], vec!["application/json"], StatusCode::BAD_REQUEST),
        (
            "/app/admin/ai/test",
            HOST,
            true,
            vec![origin.as_str()],
            vec!["application/x-www-form-urlencoded", "application/x-www-form-urlencoded"],
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let mut request = Request::post(uri).header(header::HOST, host);
        if cookie {
            request = request.header(header::COOKIE, format!("__Host-auth-session={SESSION}"));
        }
        for value in origins {
            request = request.header(header::ORIGIN, value);
        }
        for value in kinds {
            request = request.header(header::CONTENT_TYPE, value);
        }
        let response = routes(s.clone()).oneshot(request.body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(response.status(), expected, "{uri} {host}");
    }
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let first = s.clone();
    let task = tokio::spawn(async move { post(first, &format!("https://{HOST}"), "").await });
    tokio::time::timeout(std::time::Duration::from_secs(5), started.notified()).await.unwrap();
    assert_eq!(post(s, &origin, "").await.0, StatusCode::CONFLICT);
    release.notify_one();
    let (status, html) = task.await.unwrap();
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("The model answered.") && !html.contains("private-marker"));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let (status, html) = post(state(Some(Phase::Disclosure)), &origin, "").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(!html.contains("The model answered.") && !html.contains("private-marker"));
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    for expected in ["The answer was not valid.", "The answer was too large."] {
        let (status, html) = post(state(None), &origin, "").await;
        assert_eq!(status, StatusCode::BAD_GATEWAY);
        assert!(html.contains(expected));
    }
    server.abort();
    let _ = server.await;
    let (status, html) = post(state(None), &origin, "").await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert!(html.contains("The model is not reachable."));
}

#[tokio::test]
async fn test_result_requires_current_admin_and_chat_grant() {
    use std::sync::atomic::AtomicBool;
    use tokio::sync::Notify;

    struct Plan(Arc<AtomicUsize>);
    impl PlanExchange for Plan {
        fn read(&self, product: PlanProduct, session: Secret) -> Result<PlanSnapshot, PlanBridgeError> {
            match self.0.load(Ordering::SeqCst) {
                0 => Err(PlanBridgeError::Unavailable),
                1 => assistant::plan_stub_with_chat(true).read(product, session),
                _ => assistant::plan_stub_with_chat(false).read(product, session),
            }
        }
        fn activate(&self, _: PlanProduct, _: Secret, _: &str) -> Result<PlanSnapshot, PlanBridgeError> {
            Err(PlanBridgeError::Unavailable)
        }
        fn admit_activation(&self, _: PlanProduct, _: Secret) -> Result<(), PlanBridgeError> {
            Err(PlanBridgeError::Unavailable)
        }
    }
    struct Admin(Arc<AtomicBool>);
    impl Exchange for Admin {
        fn exchange(&self, _: Secret) -> AuthResult<()> {
            if self.0.load(Ordering::SeqCst) { Ok(()) } else { Err(AuthError::Rejected) }
        }
        fn exchange_identity(&self, _: Secret) -> AuthResult<(String, bool)> {
            if self.0.load(Ordering::SeqCst) { Ok((ADMIN_ID.to_owned(), true)) } else { Err(AuthError::Rejected) }
        }
    }

    for scenario in ["revoked", "signed-out", "plan-offline"] {
        let started = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let fake = {
            let (started, release) = (started.clone(), release.clone());
            axum::Router::new().route(
                "/v1/chat/completions",
                axum::routing::post(move || {
                    let (started, release) = (started.clone(), release.clone());
                    async move {
                        started.notify_one();
                        release.notified().await;
                        "data: {\"choices\":[{\"delta\":{\"content\":\"private-marker\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n"
                    }
                }),
            )
        };
        let server = tokio::spawn(async move { axum::serve(listener, fake).await.unwrap() });
        let allowed = Arc::new(AtomicUsize::new(1));
        let admin = Arc::new(AtomicBool::new(true));
        let mut state = make_state(true);
        state.plan = Some(Arc::new(Plan(allowed.clone())));
        state.bridge = Arc::new(Admin(admin.clone()));
        state.assistant = AssistantState::configured(&url, "sample", Some(Box::new(Access(None))));
        let run = tokio::spawn(async move { post(state, &format!("https://{HOST}"), "").await });
        tokio::time::timeout(std::time::Duration::from_secs(5), started.notified()).await.unwrap();
        match scenario {
            "revoked" => allowed.store(2, Ordering::SeqCst),
            "plan-offline" => allowed.store(0, Ordering::SeqCst),
            _ => admin.store(false, Ordering::SeqCst),
        }
        release.notify_one();
        let (status, html) = run.await.unwrap();
        assert_eq!(
            status,
            match scenario {
                "revoked" => StatusCode::FORBIDDEN,
                "plan-offline" => StatusCode::SERVICE_UNAVAILABLE,
                _ => StatusCode::UNAUTHORIZED,
            }
        );
        assert!(!html.contains("The model answered.") && !html.contains("private-marker"));
        server.abort();
    }
}
