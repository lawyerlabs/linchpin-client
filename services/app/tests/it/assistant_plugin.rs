//! Staff gateway coverage with a synthetic upstream. Set the executable for a cross-repo run.
use super::*;
use axum::{
    Json, Router,
    body::to_bytes,
    routing::{get, post},
};
use linchpin_app::{
    config::AssistantPluginConfig,
    plugins::{PluginForward, Upstream},
    router::{AssistantGateway, PluginState, routes_with_assistant_gateway},
    share::{ForwardError, Method, Reply},
};
use serde_json::{Value, json};
use std::{
    io::Write as _,
    process::{Child, Command, Stdio},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

const FIRM: &str = "12345678-1234-1234-1234-123456789abc";
const PANEL: &str = "/app/assistant/panel";
const ANSWER: &str = "The notice is 30 days [1]";

struct Admission(AtomicBool);
impl PluginForward for Admission {
    fn forward(&self, request: Upstream) -> Result<Reply, ForwardError> {
        assert_eq!(request.method, Method::Get);
        assert_eq!(request.bearer, plugins::DELEGATED);
        match request.path.as_str() {
            "/staff/v1/plugins" => Ok(Reply { status: 503, body: br#"{"error":{"code":"module_not_activated"}}"#.to_vec() }),
            "/staff/v1/apps/assistant" => Ok(Reply { status: if self.0.load(Ordering::SeqCst) { 204 } else { 403 }, body: vec![] }),
            path => panic!("unexpected plugin route {path}"),
        }
    }
}

struct Actor(Mutex<String>);

impl Exchange for Actor {
    fn exchange(&self, _: Secret) -> AuthResult<()> {
        Ok(())
    }

    fn exchange_identity(&self, _: Secret) -> AuthResult<(String, bool)> {
        Ok((self.0.lock().unwrap().clone(), false))
    }
}

struct ServiceProcess(Child);
impl Drop for ServiceProcess {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

async fn ask(app: &Router, path: &str, body: &str, origin: &str) -> (u16, String) {
    let request = Request::builder()
        .method(if body.is_empty() { "GET" } else { "POST" })
        .uri(path)
        .header(header::HOST, HOST)
        .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
        .header(header::ORIGIN, origin)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(body.to_owned()))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    if path == PANEL && status == 200 {
        let csp = response.headers()[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
        assert!(csp.contains("frame-ancestors 'self'") && csp.contains("form-action 'self'"));
    }
    (status, String::from_utf8(to_bytes(response.into_body(), 128 * 1024).await.unwrap().to_vec()).unwrap())
}

fn field<'a>(page: &'a str, name: &str) -> &'a str {
    page.split_once(&format!("name=\"{name}\" value=\"")).unwrap().1.split('"').next().unwrap()
}

fn submit(page: &str, source: &str, question: &str, action: &str) -> String {
    format!(
        "thread={}&request={}&revision={}&source={source}&question={question}&action={action}",
        field(page, "thread"),
        field(page, "request"),
        field(page, "revision")
    )
}

#[tokio::test]
async fn signed_admitted_assistant_right_panel_preserves_revision_and_checks_access_at_disclosure() {
    let admission = Arc::new(Admission(AtomicBool::new(false)));
    let calls = Arc::new(Mutex::new(Vec::<Value>::new()));
    let model = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let model_origin = format!("http://{}", model.local_addr().unwrap());
    let captured = Arc::clone(&calls);
    let model_gate = Arc::clone(&admission);
    let model_router = Router::new().route(
        "/v1/chat/completions",
        post(move |Json(body): Json<Value>| {
            let calls = Arc::clone(&captured);
            let gate = Arc::clone(&model_gate);
            async move {
                let serialized = body.to_string();
                calls.lock().unwrap().push(body);
                if serialized.contains("Revoke") {
                    gate.0.store(false, Ordering::SeqCst);
                }
                let answer = if serialized.contains("Insufficient") { "INSUFFICIENT_EVIDENCE" } else { ANSWER };
                let chunk = json!({"choices":[{"delta":{"content":answer},"finish_reason":"stop"}]});
                ([(header::CONTENT_TYPE, "text/event-stream")], format!("data: {chunk}\n\ndata: [DONE]\n\n"))
            }
        }),
    );
    let model_task = tokio::spawn(async move { axum::serve(model, model_router).await.unwrap() });

    let mut secret = tempfile::NamedTempFile::new().unwrap();
    let bearer = "d".repeat(64);
    writeln!(&mut secret, "{bearer}").unwrap();
    let runtime = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = runtime.local_addr().unwrap();
    let mut process = None;
    let mut stand_in = None;
    if let Some(binary) = std::env::var_os("LINCHPIN_TEST_ASSISTANT_EXECUTABLE") {
        drop(runtime);
        let settings = tempfile::NamedTempFile::new().unwrap();
        serde_json::to_writer(
            settings.as_file(),
            &json!({
                "listen":addr, "firm":FIRM, "credential_file":secret.path(), "model_origin":model_origin, "model":"synthetic"
            }),
        )
        .unwrap();
        let child = Command::new(binary).arg(settings.path()).stdin(Stdio::null()).spawn().unwrap();
        process = Some(ServiceProcess(child));
        let mut listening = false;
        for _ in 0..100 {
            if tokio::net::TcpStream::connect(addr).await.is_ok() {
                listening = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(listening, "Assistant fixture did not start");
    } else {
        let gate = Arc::clone(&admission);
        let captured = Arc::clone(&calls);
        let backend = Router::new().route("/healthz", get(|| async { StatusCode::NO_CONTENT })).route(
            "/v1/turn",
            post(move |headers: axum::http::HeaderMap, Json(turn): Json<Value>| {
                let gate = Arc::clone(&gate);
                let calls = Arc::clone(&captured);
                let bearer = bearer.clone();
                async move {
                    assert_eq!(headers[header::AUTHORIZATION], format!("Bearer {bearer}"));
                    assert_eq!(turn["firm"], FIRM);
                    assert_eq!(turn["staff"], ADMIN_ID);
                    assert_ne!(turn["session"], SESSION);
                    assert_eq!(turn["session"].as_str().unwrap().len(), 64);
                    let question = turn["question"].as_str().unwrap();
                    if question == "Revoke" {
                        gate.0.store(false, Ordering::SeqCst);
                    }
                    let revision = turn["revision"].as_u64().unwrap();
                    let reply = if question == "Insufficient" {
                        json!({"revision":revision,"answer":null,"status":"insufficient"})
                    } else {
                        json!({"revision":revision+1,"answer":ANSWER,"status":"complete"})
                    };
                    calls.lock().unwrap().push(turn);
                    Json(reply)
                }
            }),
        );
        stand_in = Some(tokio::spawn(async move { axum::serve(runtime, backend).await.unwrap() }));
    }

    let gateway =
        AssistantGateway::configured(AssistantPluginConfig { origin: format!("http://{addr}"), credential_file: secret.path().into() }).unwrap();
    let origin = format!("https://{HOST}");
    let desk = draft::Desk::new(true);
    let document = desk.sample().await;
    let mut state = make_staff_state_with_plan(assistant::plan_stub_with_chat(true));
    let identity = Arc::new(Actor(Mutex::new(ADMIN_ID.into())));
    state.bridge = identity.clone();
    state.assistant = linchpin_app::assistant::AssistantState::loopback(&model_origin, "synthetic");
    state.auth_installation_id = FIRM.into();
    state.draft = Some(desk.draft.clone());
    state.plugins = Some(Arc::new(PluginState {
        catalogue: None,
        not_activated: Default::default(),
        exchange: Arc::new(plugins::Exchange),
        staff: Some(Arc::new(plugins::Exchange)),
        forward: admission.clone(),
    }));
    let app = routes_with_assistant_gateway(state.clone(), true, Some(gateway.clone()));
    if let Ok(port) = std::env::var("ASSISTANT_BROWSER_PORT") {
        admission.0.store(true, Ordering::SeqCst);
        let listener = tokio::net::TcpListener::bind(format!("127.0.0.1:{port}")).await.unwrap();
        println!("Assistant browser fixture listening on {}; sample {document}", listener.local_addr().unwrap());
        axum::serve(listener, app).await.unwrap();
        return;
    }
    assert!(!ask(&app, "/app/", "", &origin).await.1.contains(PANEL));
    assert_eq!(ask(&app, PANEL, "", &origin).await.0, 403);
    for path in ["/app/assistant/api/preflight", "/app/assistant/api/runs", "/app/assistant/api/v1/chat"] {
        assert_eq!(ask(&app, path, "synthetic=1", &origin).await.0, 405);
    }
    admission.0.store(true, Ordering::SeqCst);
    state.plan = Some(assistant::plan_stub_with_chat(false));
    let unlicensed = routes_with_assistant_gateway(state, false, Some(gateway));
    assert_eq!(ask(&unlicensed, PANEL, "", &origin).await.0, 403);
    assert!(calls.lock().unwrap().is_empty());

    let (_, shell) = ask(&app, "/app/", "", &origin).await;
    assert!(shell.contains("id=\"tool-assistant\"") && shell.contains(PANEL));
    assert!(!shell.contains("href=\"/app/chat\""));
    let (status, draft) = ask(&app, "/app/draft/open", &format!("id={document}"), &origin).await;
    assert_eq!(status, 200);
    assert!(draft.contains("id=\"draft-editor\""));
    assert_eq!(draft.matches("id=\"tool-assistant\"").count(), 1);
    assert_eq!(draft.matches(PANEL).count(), 1);
    let (status, opened) = ask(&app, PANEL, "", &origin).await;
    assert_eq!(status, 200);
    let first = submit(&opened, "agreement-v1-p2", "Notice", "send");
    assert_eq!(ask(&app, PANEL, &first, "https://different.invalid").await.0, 403);
    assert!(calls.lock().unwrap().is_empty());

    let (status, answered) = ask(&app, PANEL, &first, &origin).await;
    assert_eq!(status, 200);
    assert!(answered.contains(ANSWER));
    assert!(answered.contains("Review sample excerpts") && answered.contains("Clause 12 requires 30 days’ written notice."));
    assert!(!answered.contains(&addr.to_string()) && !answered.contains(SESSION) && !answered.contains(&"d".repeat(64)));
    assert_eq!(field(&answered, "revision"), "1");
    *identity.0.lock().unwrap() = "22222222222222222222222222222222".into();
    let (status, other_staff) = ask(&app, PANEL, "", &origin).await;
    assert_eq!(status, 200);
    assert!(!other_staff.contains(ANSWER));
    assert_ne!(field(&other_staff, "thread"), field(&answered, "thread"));
    *identity.0.lock().unwrap() = ADMIN_ID.into();
    assert_eq!(ask(&app, PANEL, &first, &origin).await.0, 409);

    let refused = submit(&answered, "agreement-v1-p2", "Insufficient", "send");
    let (status, unchanged) = ask(&app, PANEL, &refused, &origin).await;
    assert_eq!(status, 200, "{unchanged}");
    assert!(unchanged.contains("does not support an answer"));
    assert_eq!(field(&unchanged, "revision"), "1");
    let changed = submit(&unchanged, "time-v1-e4", "Another", "send");
    let (status, changed) = ask(&app, PANEL, &changed, &origin).await;
    assert_eq!(status, 200);
    assert_ne!(field(&changed, "thread"), field(&unchanged, "thread"));
    assert_eq!(field(&changed, "revision"), "1");
    let mut full = changed.clone();
    for index in 2..=8 {
        let next = submit(&full, "time-v1-e4", &format!("Question{index}"), "send");
        let (status, page) = ask(&app, PANEL, &next, &origin).await;
        assert_eq!(status, 200);
        assert_eq!(field(&page, "revision"), index.to_string());
        full = page;
    }
    assert!(full.contains("This temporary chat is full."));
    let clear = submit(&full, "", "", "clear");
    let (status, fresh) = ask(&app, PANEL, &clear, &origin).await;
    assert_eq!(status, 200);
    assert_ne!(field(&fresh, "thread"), field(&changed, "thread"));
    assert_eq!(field(&fresh, "revision"), "0");

    let last = submit(&fresh, "agreement-v1-p2", "Revoke", "send");
    let (status, denied) = ask(&app, PANEL, &last, &origin).await;
    assert_eq!(status, 403);
    assert!(!denied.contains(ANSWER));
    assert_eq!(calls.lock().unwrap().len(), 11);
    assert!(!plugins::logs().lock().unwrap().contains(&"d".repeat(64)));
    model_task.abort();
    if let Some(task) = stand_in {
        task.abort();
    }
    drop(process);
}
