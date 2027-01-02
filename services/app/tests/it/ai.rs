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

pub(super) struct Access(pub(super) Option<Phase>);
impl TestAccess for Access {
    fn management_actor(&self, subject: &Secret, phase: Phase, _: linchpin_auth_client::admission::AiOperation) -> Option<String> {
        self.actor(subject, phase)
    }
    fn delegate(&self, _: Secret) -> Option<Secret> {
        Some(Secret::from_string("b".repeat(64)))
    }
    fn actor(&self, _: &Secret, phase: Phase) -> Option<String> {
        if self.0 == Some(phase) { None } else { Some(ADMIN_ID.to_owned()) }
    }
}

pub(super) async fn post(state: AppState, origin: &str, body: &'static str) -> (StatusCode, String) {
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

use linchpin_app::{
    plugins::{PluginForward, Upstream},
    router::PluginState,
    share::{ForwardError, Method, Reply},
};
use std::sync::atomic::AtomicBool;

const PRIVATE_ASSISTANT_FIRM: &str = "lpa_12345678123412341234123456789abc";
struct PrivateAssistantPackage(AtomicBool);
impl PluginForward for PrivateAssistantPackage {
    fn forward(&self, request: Upstream) -> Result<Reply, ForwardError> {
        assert_eq!(request.method, Method::Get);
        assert_eq!(request.bearer, plugins::DELEGATED);
        assert_eq!(request.path, "/staff/v1/apps/assistant");
        Ok(Reply { status: if self.0.load(Ordering::SeqCst) { 204 } else { 403 }, body: Vec::new() })
    }
}

fn private_admin_state(admin: bool, grant: bool, package: Arc<PrivateAssistantPackage>) -> AppState {
    let plan = assistant::plan_stub_with_chat(grant);
    let mut state = if admin { make_state_with_plan(true, plan) } else { make_staff_state_with_plan(plan) };
    state.auth_installation_id = PRIVATE_ASSISTANT_FIRM.into();
    state.plugins = Some(Arc::new(PluginState {
        catalogue: None,
        not_activated: Default::default(),
        exchange: Arc::new(plugins::Exchange),
        staff: Some(Arc::new(plugins::Exchange)),
        forward: package,
    }));
    state
}

async fn private_admin_http(app: axum::Router, path: &str, method: &str, origin: &str, body: &str) -> (StatusCode, String) {
    let response = app
        .oneshot(
            Request::builder()
                .uri(path)
                .method(method)
                .header(header::HOST, HOST)
                .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
                .header(header::ORIGIN, origin)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(body.to_owned()))
                .unwrap(),
        )
        .await
        .unwrap();
    (response.status(), String::from_utf8(axum::body::to_bytes(response.into_body(), 65536).await.unwrap().to_vec()).unwrap())
}

#[tokio::test]
async fn private_assistant_admin_admits_summary_and_fixed_test_with_distinct_credentials() {
    use axum::{Json, Router, http::HeaderMap, routing::post};
    use linchpin_app::{
        config::AssistantPluginConfig,
        router::{AssistantAdminGateway, AssistantGateway, routes_with_assistant_admin},
    };
    use serde_json::{Value, json};
    use std::io::Write as _;

    let mut staff_file = tempfile::NamedTempFile::new().unwrap();
    let mut admin_file = tempfile::NamedTempFile::new().unwrap();
    writeln!(&mut staff_file, "{}", "c".repeat(64)).unwrap();
    writeln!(&mut admin_file, "{}", "d".repeat(64)).unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let package = Arc::new(PrivateAssistantPackage(AtomicBool::new(true)));
    let revoke = Arc::new(AtomicBool::new(false));
    let captured = calls.clone();
    let connected = Arc::new(AtomicBool::new(false));
    let runtime_connected = connected.clone();
    let runtime_package = package.clone();
    let runtime_revokes = revoke.clone();
    let server = Router::new().route(
        "/v1/admin",
        post(move |headers: HeaderMap, Json(body): Json<Value>| {
            let calls = captured.clone();
            let package = runtime_package.clone();
            let connected = runtime_connected.clone();
            let revoke = runtime_revokes.clone();
            async move {
                calls.fetch_add(1, Ordering::SeqCst);
                assert_eq!(headers[header::AUTHORIZATION], format!("Bearer {}", "d".repeat(64)));
                assert!(!headers.contains_key(header::COOKIE));
                let action = body["action"]["kind"].as_str().unwrap();
                if action == "disconnect" {
                    assert_eq!(body["action"], json!({"kind":"disconnect","control":"a".repeat(64)}));
                    assert!(connected.swap(false, Ordering::SeqCst));
                    return Json(json!({"updated":true}));
                }
                if action == "select_model" {
                    assert_eq!(body["action"], json!({"kind":"select_model","current":"first","model":"second"}));
                    return Json(json!({"updated":true}));
                }
                assert_eq!(body, json!({"firm":PRIVATE_ASSISTANT_FIRM,"staff":ADMIN_ID,"action":{"kind":action}}));
                match action {
                    "summary" => Json(json!({
                        "local_configured":true,"local":{"models":["first","second"],"selected":"first"}, "cloud":{
                            "connected":connected.load(Ordering::SeqCst),"control":"a".repeat(64),
                            "model":"gpt-4o-mini-2024-07-18","policy_revision":"unrendered-policy",
                            "price":{"revision":"unrendered-price","input_nusd":1,"output_nusd":2,"maximum_input_tokens":10,
                                     "maximum_output_tokens":10,"firm_limit_nusd":300,"staff_limit_nusd":70},
                            "maximum_per_test_nusd":30,"exposure":6,"held":2,"settled":4,"count":2
                        }
                    })),
                    "local_test" => {
                        if revoke.load(Ordering::SeqCst) {
                            package.0.store(false, Ordering::SeqCst);
                        }
                        Json(json!({"answered":true}))
                    }
                    _ => panic!("Assistant admin sent an unsupported request"),
                }
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let runtime = tokio::spawn(async move { axum::serve(listener, server).await.unwrap() });
    let staff_gateway = AssistantGateway::configured(AssistantPluginConfig {
        origin: origin.clone(),
        credential_file: staff_file.path().into(),
        saved_copies: false,
        admin: None,
    })
    .unwrap();
    assert!(AssistantAdminGateway::configured(&origin, staff_file.path().into(), staff_file.path().into(), Box::new(Access(None))).is_err());
    let gateway =
        |deny| AssistantAdminGateway::configured(&origin, staff_file.path().into(), admin_file.path().into(), Box::new(Access(deny))).unwrap();
    let app = |state, access| routes_with_assistant_admin(state, true, Some(staff_gateway.clone()), access);
    let browser = format!("https://{HOST}");
    let valid = app(private_admin_state(true, false, package.clone()), Some(gateway(None)));
    let (status, summary) = private_admin_http(valid.clone(), "/app/admin/ai", "GET", &browser, "").await;
    assert_eq!(status, StatusCode::OK);
    assert!(summary.contains("Local model configured") && summary.contains("Test local model"));
    assert!(summary.contains("Cloud test budget") && summary.contains("USD 0.00000003") && summary.contains("USD 0.000000001"));
    assert!(summary.contains("Firm AI") && summary.contains("list-table"));
    assert_eq!(summary.matches("class=\"main-button\"").count(), 1);
    for private in [&origin, "unrendered-policy", "unrendered-price", SESSION, &"d".repeat(64)] {
        assert!(!summary.contains(private));
    }
    assert!(!summary.contains("The local model answered."));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let test = "/app/admin/ai/test";
    for denied in [
        app(private_admin_state(false, true, package.clone()), Some(gateway(None))),
        app(private_admin_state(true, true, package.clone()), Some(gateway(Some(Phase::Admission)))),
        app(private_admin_state(true, true, package.clone()), Some(gateway(Some(Phase::Effect)))),
        app(private_admin_state(true, true, package.clone()), None),
    ] {
        assert_eq!(private_admin_http(denied, test, "POST", &browser, "").await.0, StatusCode::FORBIDDEN);
    }
    assert_eq!(private_admin_http(valid.clone(), test, "POST", "https://other.invalid", "").await.0, StatusCode::FORBIDDEN);
    assert_eq!(private_admin_http(valid.clone(), test, "POST", &browser, "prompt=browser").await.0, StatusCode::BAD_REQUEST);
    package.0.store(false, Ordering::SeqCst);
    let (code, unavailable) = private_admin_http(valid.clone(), test, "POST", &browser, "").await;
    assert_eq!(code, StatusCode::FORBIDDEN);
    assert!(unavailable.contains("AI management is unavailable") && !unavailable.contains("Administrators only"));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    package.0.store(true, Ordering::SeqCst);
    let (status, result) = private_admin_http(valid.clone(), test, "POST", &browser, "").await;
    assert_eq!(status, StatusCode::OK);
    assert!(result.contains("The local model answered."));
    assert!(summary.contains("Save model") && summary.contains("Connect provider"));
    let path = "/app/admin/ai/configure";
    let select = "kind=select_model&current=first&model=second";
    for bad in [
        "kind=select_model&current=first&model=invalid%2Falias",
        "kind=select_model&current=first&model=second&model=first",
        "kind=connect&key=never",
    ] {
        assert_eq!(private_admin_http(valid.clone(), path, "POST", &browser, bad).await.0, StatusCode::BAD_REQUEST);
    }
    let denied = app(private_admin_state(true, true, package.clone()), Some(gateway(Some(Phase::Effect))));
    assert_eq!(private_admin_http(denied, path, "POST", &browser, select).await.0, StatusCode::FORBIDDEN);
    assert_eq!(private_admin_http(valid.clone(), path, "POST", &browser, select).await.0, StatusCode::OK);
    connected.store(true, Ordering::SeqCst);
    let (_, summary) = private_admin_http(valid.clone(), "/app/admin/ai", "GET", &browser, "").await;
    assert!(summary.contains("review_disconnect") && !summary.contains("name=\"confirm\""));
    let (status, review) = private_admin_http(valid.clone(), path, "POST", &browser, "kind=review_disconnect").await;
    assert_eq!(status, StatusCode::OK);
    assert!(review.contains("Cancel") && review.contains("name=\"confirm\"") && review.contains("danger-button"));
    let disconnect = format!("kind=disconnect&control={}", "a".repeat(64));
    assert_eq!(private_admin_http(valid.clone(), path, "POST", &browser, &disconnect).await.0, StatusCode::BAD_REQUEST);
    assert!(connected.load(Ordering::SeqCst));
    assert_eq!(private_admin_http(valid.clone(), path, "POST", &browser, &format!("{disconnect}&confirm=yes")).await.0, StatusCode::OK);
    assert!(!connected.load(Ordering::SeqCst));
    revoke.store(true, Ordering::SeqCst);
    let (status, result) = private_admin_http(valid, test, "POST", &browser, "").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(!result.contains("The local model answered."));
    assert_eq!(calls.load(Ordering::SeqCst), 7);
    runtime.abort();
}

#[tokio::test]
#[ignore = "requires the separately built private Assistant binary"]
async fn private_assistant_admin_interoperates_with_the_service() {
    use axum::{Json, Router, routing::post};
    use linchpin_app::{
        config::AssistantPluginConfig,
        router::{AssistantAdminGateway, AssistantGateway, routes_with_assistant_admin},
    };
    use serde_json::{Value, json};
    use std::{
        io::Write as _,
        process::{Child, Command, Stdio},
        time::Duration,
    };

    struct ServiceProcess(Child);
    impl Drop for ServiceProcess {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let executable = std::env::var_os("LINCHPIN_TEST_ASSISTANT_EXECUTABLE").expect("private Assistant fixture binary");
    let mut staff_file = tempfile::NamedTempFile::new().unwrap();
    let mut admin_file = tempfile::NamedTempFile::new().unwrap();
    writeln!(&mut staff_file, "{}", "c".repeat(64)).unwrap();
    writeln!(&mut admin_file, "{}", "d".repeat(64)).unwrap();

    let calls = Arc::new(AtomicUsize::new(0));
    let captured = calls.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let model_origin = format!("http://{}", listener.local_addr().unwrap());
    let model = Router::new().route(
        "/v1/chat/completions",
        post(move |Json(body): Json<Value>| {
            let calls = captured.clone();
            async move {
                assert_eq!(body["messages"], json!([{"role":"user","content":"Reply with the word ready."}]));
                calls.fetch_add(1, Ordering::SeqCst);
                (
                    [(header::CONTENT_TYPE, "text/event-stream")],
                    r#"data: {"choices":[{"delta":{"content":"synthetic-unrendered-model-output"},"finish_reason":"stop"}]}

data: [DONE]

"#,
                )
            }
        }),
    );
    let model_task = tokio::spawn(async move { axum::serve(listener, model).await.unwrap() });
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = socket.local_addr().unwrap();
    drop(socket);
    let models = tempfile::tempdir().unwrap();
    let config = tempfile::NamedTempFile::new().unwrap();
    serde_json::to_writer(
        config.as_file(),
        &json!({
            "listen":address,"firm":PRIVATE_ASSISTANT_FIRM,"credential_file":staff_file.path(),
            "admin":{"credential_file":admin_file.path()},"model":"sample","model_origin":model_origin,
            "local_models":{"directory":models.path().join("models"),"aliases":["sample","other"]},
        }),
    )
    .unwrap();
    let _runtime = ServiceProcess(Command::new(executable).arg(config.path()).stdin(Stdio::null()).spawn().unwrap());
    let mut ready = false;
    for _ in 0..100 {
        if tokio::net::TcpStream::connect(address).await.is_ok() {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(ready, "Assistant fixture did not start");
    let origin = format!("http://{address}");
    let staff = AssistantGateway::configured(AssistantPluginConfig {
        origin: origin.clone(),
        credential_file: staff_file.path().into(),
        saved_copies: false,
        admin: None,
    })
    .unwrap();
    let admin = AssistantAdminGateway::configured(&origin, staff_file.path().into(), admin_file.path().into(), Box::new(Access(None))).unwrap();
    let package = Arc::new(PrivateAssistantPackage(AtomicBool::new(true)));
    let app = routes_with_assistant_admin(private_admin_state(true, true, package), false, Some(staff), Some(admin));
    let browser = format!("https://{HOST}");
    let (status, summary) = private_admin_http(app.clone(), "/app/admin/ai", "GET", &browser, "").await;
    assert_eq!(status, StatusCode::OK);
    assert!(summary.contains("Local model configured.") && !summary.contains("The local model answered."));
    assert!(!summary.contains("Save model"));
    let revision = summary.split_once(r#"name="current" value=""#).unwrap().1.split('"').next().unwrap();
    let id = summary
        .split_once(r#"name="general""#)
        .unwrap()
        .1
        .split_once(r#"<option value="off">Off</option><option value=""#)
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    let path = "/app/admin/ai/configure";
    let form = format!("kind=set_task_policy&current={revision}&general={id}&general_allow={id}&research=off&writer={id}&confirm=yes");
    assert_eq!(private_admin_http(app.clone(), path, "POST", "https://other.invalid", &form).await.0, StatusCode::FORBIDDEN);
    for invalid in [form.replace("&confirm=yes", ""), form.replace("research=off", "research=off&research=off"), format!("{form}&extra=1")] {
        assert_eq!(private_admin_http(app.clone(), path, "POST", &browser, &invalid).await.0, StatusCode::BAD_REQUEST);
    }
    assert!(summary.contains("Fixed test model: sample"));
    let invalid = form.replace("research=off", &format!("research=off&research_allow={id}"));
    let (code, recovery) = private_admin_http(app.clone(), path, "POST", &browser, &invalid).await;
    assert_eq!(code, StatusCode::BAD_REQUEST);
    assert!(recovery.contains("Research: Choose a default") && recovery.contains(r#"class="reveal" open"#));
    assert_eq!(recovery.matches(&format!(r#"<option value="{id}" selected"#)).count(), 2);
    assert_eq!(private_admin_http(app.clone(), path, "POST", &browser, &form).await.0, StatusCode::OK);
    let stale = form.replace(&format!("writer={id}"), "writer=off");
    let (code, conflict) = private_admin_http(app.clone(), path, "POST", &browser, &stale).await;
    assert_eq!(code, StatusCode::CONFLICT);
    assert!(conflict.contains("Compare task settings") && conflict.contains("Your changes</strong> Off"));
    assert!(!conflict.contains("Save task policy") && !conflict.contains(revision));
    let (_, saved) = private_admin_http(app.clone(), "/app/admin/ai", "GET", &browser, "").await;
    assert_eq!(saved.matches(&format!(r#"<option value="{id}" selected"#)).count(), 2);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let (status, result) = private_admin_http(app, "/app/admin/ai/test", "POST", &browser, "").await;
    assert_eq!(status, StatusCode::OK);
    assert!(result.contains("The local model answered."));
    for private in [&origin, &model_origin, "synthetic-unrendered-model-output", &"d".repeat(64), SESSION] {
        assert!(!result.contains(private));
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    model_task.abort();
}
