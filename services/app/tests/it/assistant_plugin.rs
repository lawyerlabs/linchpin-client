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
    os::unix::fs::PermissionsExt,
    process::{Child, Command, Stdio},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

const FIRM: &str = "lpa_12345678123412341234123456789abc";
const PANEL: &str = "/app/assistant/panel";
const ANSWER: &str = "The notice is 30 days [1]";

struct Admission(AtomicBool, AtomicBool);
impl PluginForward for Admission {
    fn forward(&self, request: Upstream) -> Result<Reply, ForwardError> {
        assert_eq!(request.method, Method::Get);
        assert_eq!(request.bearer, plugins::DELEGATED);
        match request.path.as_str() {
            "/staff/v1/plugins" => Ok(Reply { status: 503, body: br#"{"error":{"code":"module_not_activated"}}"#.to_vec() }),
            "/staff/v1/apps/assistant" => {
                let status = match (self.0.load(Ordering::SeqCst), self.1.load(Ordering::SeqCst)) {
                    (_, false) => 503,
                    (false, true) => 403,
                    (true, true) => 204,
                };
                Ok(Reply { status, body: vec![] })
            }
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
    let admission = Arc::new(Admission(AtomicBool::new(false), AtomicBool::new(true)));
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
    let protected = std::env::var_os("LINCHPIN_TEST_ASSISTANT_PROTECTED_EXECUTABLE");
    let saved_copies = protected.is_some();
    let archive = tempfile::tempdir().unwrap();
    let mut archive_key = tempfile::NamedTempFile::new_in(archive.path()).unwrap();
    archive_key.write_all(&[23; 32]).unwrap();
    if let Some(binary) = protected.or_else(|| std::env::var_os("LINCHPIN_TEST_ASSISTANT_EXECUTABLE")) {
        drop(runtime);
        let settings = tempfile::NamedTempFile::new().unwrap();
        let mut options = json!({
            "listen":addr, "firm":FIRM, "credential_file":secret.path(), "model_origin":model_origin, "model":"synthetic"
        });
        if saved_copies {
            options["draft_fields"] = json!(true);
            options["copies"] = json!({
                "directory": archive.path().join("records"),
                "key_file": archive_key.path(),
                "checkpoint": archive.path().join("checkpoint"),
                "retention_days": 7
            });
        }
        serde_json::to_writer(settings.as_file(), &options).unwrap();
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

    let config: AssistantPluginConfig = serde_json::from_value(json!({
        "origin": format!("http://{addr}"), "credential_file": secret.path(), "saved_copies": saved_copies
    }))
    .unwrap();
    let gateway = AssistantGateway::configured(config).unwrap();
    let origin = format!("https://{HOST}");
    let desk = draft::Desk::new(true);
    let document = desk.sample().await;
    let mut state = make_staff_state();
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
        let document = if saved_copies && std::env::var("LINCHPIN_CHAT_DRAFT_CONTEXT").as_deref() == Ok("1") {
            *identity.0.lock().unwrap() = plugins::ADA.into();
            let sample = desk.chat_context_sample().await;
            desk.set_chat_link(true);
            sample
        } else {
            document
        };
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
    admission.1.store(false, Ordering::SeqCst);
    assert_eq!(ask(&app, PANEL, "", &origin).await.0, 503);
    assert!(!ask(&app, "/app/", "", &origin).await.1.contains(PANEL));
    admission.1.store(true, Ordering::SeqCst);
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
    let blank = submit(&answered, "agreement-v1-p2", "++++", "send");
    let before = calls.lock().unwrap().len();
    let (status, corrected) = ask(&app, PANEL, &blank, &origin).await;
    assert_eq!(status, 200);
    assert!(corrected.contains("Enter a question") && corrected.contains(ANSWER));
    assert_eq!(field(&corrected, "thread"), field(&answered, "thread"));
    assert_eq!(field(&corrected, "revision"), field(&answered, "revision"));
    assert_eq!(calls.lock().unwrap().len(), before);
    let long = "é".repeat(1100);
    let oversized = submit(&corrected, "agreement-v1-p2", &long, "send");
    let (status, answered) = ask(&app, PANEL, &oversized, &origin).await;
    assert_eq!(status, 200);
    assert!(answered.contains("Shorten your question") && answered.contains(&long) && answered.contains(ANSWER));
    assert_eq!(calls.lock().unwrap().len(), before);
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

    let fresh = if saved_copies {
        exercise_copies(&app, &origin, &identity, &fresh).await
    } else {
        assert_eq!(ask(&app, COPIES, "", &origin).await.0, 404);
        fresh
    };
    let last = submit(&fresh, "agreement-v1-p2", "Revoke", "send");
    let (status, denied) = ask(&app, PANEL, &last, &origin).await;
    assert_eq!(status, 403);
    assert!(!denied.contains(ANSWER));
    assert_eq!(calls.lock().unwrap().len(), if saved_copies { 12 } else { 11 });
    assert!(!plugins::logs().lock().unwrap().contains(&"d".repeat(64)));
    if saved_copies && std::env::var("LINCHPIN_CHAT_DRAFT_CONTEXT").as_deref() == Ok("1") {
        admission.0.store(true, Ordering::SeqCst);
        *identity.0.lock().unwrap() = plugins::ADA.into();
        let id = desk.chat_context_sample().await;
        let attach = format!("document={id}&revision=1&field=deponent_name");
        let path = "/app/assistant/panel/draft";
        assert_eq!(ask(&app, path, &attach, &origin).await.0, 403);
        desk.set_chat_link(true);
        let (status, panel) = ask(&app, path, &attach, &origin).await;
        assert_eq!(status, 200);
        assert!(panel.contains("Synthetic Deponent") && !panel.contains("City of Toronto"));
        assert_eq!(ask(&app, COPIES, "", &origin).await.0, 403);
        let source = "saved-draft-field";
        let (status, answer) = ask(&app, PANEL, &submit(&panel, source, "Notice", "send"), &origin).await;
        assert_eq!(status, 200);
        let sent = calls.lock().unwrap().last().unwrap().to_string();
        assert!(sent.contains("Synthetic Deponent") && !sent.contains("City of Toronto") && !sent.contains(&id));
        let (status, review) = ask(&app, PANEL, &submit(&answer, source, "Reviewed+synthetic+wording", "preview"), &origin).await;
        assert_eq!(status, 200);
        let append = submit(&answer, source, field(&review, "question"), "append");
        let (status, result) = ask(&app, PANEL, &append, &origin).await;
        assert_eq!(status, 200);
        assert!(result.contains("appended to the saved Draft"));
        assert_ne!(ask(&app, PANEL, &append, &origin).await.0, 200);
        assert_eq!(ask(&app, path, &attach, &origin).await.0, 409);
        desk.set_chat_link(false);
    }
    model_task.abort();
    if let Some(task) = stand_in {
        task.abort();
    }
    drop(process);
}

const COPIES: &str = "/app/assistant/panel/copies";

async fn exercise_copies(app: &Router, origin: &str, identity: &Actor, fresh: &str) -> String {
    let ask_copy = submit(fresh, "agreement-v1-p2", "Private+copy", "send");
    let (status, answered) = ask(app, PANEL, &ask_copy, origin).await;
    assert_eq!(status, 200);
    assert!(answered.contains("Save private copy") && answered.contains("Saved conversations"));
    let save = format!("command=save&source=agreement-v1-p2&thread={}&thread_revision={}", field(&answered, "thread"), field(&answered, "revision"));
    assert_eq!(ask(app, COPIES, &save, "https://different.invalid").await.0, 403);
    assert!(ask(app, COPIES, "", origin).await.1.contains("No saved conversations"));
    let (status, saved) = ask(app, COPIES, &save, origin).await;
    assert_eq!(status, 200);
    assert!(saved.contains("Saved a private copy."));
    assert!(ask(app, COPIES, &save, origin).await.1.contains("already saved"));

    let reference = organize_private_copy(app, origin, identity).await;
    let regen = resume_and_branch(app, origin, &reference, &answered).await;
    delete_private_copy(app, origin, &reference).await;
    let clear = submit(&regen, "", "", "clear");
    ask(app, PANEL, &clear, origin).await.1
}

async fn organize_private_copy(app: &Router, origin: &str, identity: &Actor) -> String {
    let search = "command=search&source=agreement-v1-p2&query=Private";
    let (status, found) = ask(app, COPIES, search, origin).await;
    assert_eq!(status, 200);
    let id = field(&found, "id");
    let revision = field(&found, "revision");
    let original = format!("source=agreement-v1-p2&id={id}&revision={revision}");
    let (status, named) = ask(app, COPIES, &format!("command=rename&{original}&title=Synthetic+name"), origin).await;
    assert_eq!(status, 200);
    assert!(named.contains("Synthetic name"));
    let (status, stale) = ask(app, COPIES, &format!("command=rename&{original}&title=Stale"), origin).await;
    assert_eq!(status, 409);
    assert!(stale.contains(&format!("href=\"{COPIES}\">Refresh saved conversations")));
    assert!(!stale.contains(ANSWER));
    let named_ref = format!("source=agreement-v1-p2&id={id}&revision={}", field(&named, "revision"));
    let (status, organized) = ask(app, COPIES, &format!("command=organize&{named_ref}&folder=Synthetic+folder"), origin).await;
    assert_eq!(status, 200);
    assert!(organized.contains("Synthetic folder"));
    let filter = format!("{search}&folder=Synthetic+folder");
    assert!(ask(app, COPIES, &filter, origin).await.1.contains("Synthetic name"));
    assert!(ask(app, COPIES, &format!("{search}&folder=Synthetic"), origin).await.1.contains("No matching conversations"));
    assert_eq!(ask(app, COPIES, &format!("{search}&folder=%0A"), origin).await.0, 400);
    let reference = format!("source=agreement-v1-p2&id={id}&revision={}", field(&organized, "revision"));
    assert!(!found.contains(ANSWER), "list must not disclose transcript");
    *identity.0.lock().unwrap() = "22222222222222222222222222222222".into();
    assert!(ask(app, COPIES, search, origin).await.1.contains("No matching conversations"));
    assert_eq!(ask(app, COPIES, &format!("command=resume&{reference}"), origin).await.0, 409);
    *identity.0.lock().unwrap() = ADMIN_ID.into();

    reference
}

async fn resume_and_branch(app: &Router, origin: &str, reference: &str, answered: &str) -> String {
    let (status, resumed) = ask(app, COPIES, &format!("command=resume&{reference}"), origin).await;
    assert_eq!(status, 200);
    assert!(resumed.contains(ANSWER) && resumed.contains("when its saved copy expires"));
    assert_ne!(field(answered, "thread"), field(&resumed, "thread"));
    let (status, branch) = ask(app, COPIES, &format!("command=branch&turn=1&{reference}"), origin).await;
    assert_eq!(status, 200);
    assert!(branch.contains(ANSWER) && branch.contains("Started a branch"));
    let (status, regen) = ask(app, COPIES, &format!("command=regenerate&turn=1&{reference}"), origin).await;
    assert_eq!(status, 200);
    assert!(regen.contains(">Private copy</textarea>") && !regen.contains(ANSWER));

    regen
}

async fn delete_private_copy(app: &Router, origin: &str, reference: &str) {
    assert_eq!(ask(app, COPIES, &format!("command=delete&{reference}"), origin).await.0, 409);
    let (status, confirmation) = ask(app, COPIES, &format!("command=confirm_delete&{reference}"), origin).await;
    assert_eq!(status, 200);
    assert!(confirmation.contains("Delete this private copy?") && confirmation.contains("Synthetic name"));
    let remove = format!("command=delete&{reference}&confirmation={}", field(&confirmation, "confirmation"));
    let (status, removed) = ask(app, COPIES, &remove, origin).await;
    assert_eq!(status, 200);
    assert!(removed.contains("Saved copy deleted.") && removed.contains("No saved conversations"));
    assert_eq!(ask(app, COPIES, &format!("command=resume&{reference}"), origin).await.0, 409);
}

#[tokio::test]
async fn personal_ai_connections() {
    use axum::http::{HeaderMap, StatusCode};
    struct AnySession;
    impl linchpin_app::plugins::PluginExchange for AnySession {
        fn delegate(&self, _: Secret) -> AuthResult<Secret> {
            Ok(Secret::from_string(plugins::DELEGATED.into()))
        }
    }
    let options_down = Arc::new(AtomicBool::new(false));
    let bad_models = Arc::new(AtomicBool::new(false));
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let admission = Arc::new(Admission(AtomicBool::new(true), AtomicBool::new(true)));
    let actor = Arc::new(Actor(Mutex::new(ADMIN_ID.into())));
    let calls = Arc::new(Mutex::new(Vec::<Value>::new()));
    let turns = Arc::new(Mutex::new(Vec::<Value>::new()));
    let log = calls.clone();
    let owner = Arc::new(Mutex::new(String::new()));
    let active = Arc::new(Mutex::new(Value::Null));
    let profiles = Arc::new(Mutex::new(Vec::<Value>::new()));
    let personal_limit = Arc::new(Mutex::new(Value::Null));
    let owner_server = owner.clone();
    let gate = admission.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let state = "s".repeat(43);
    let state_server = state.clone();
    let down_server = options_down.clone();
    let models_server = bad_models.clone();
    let fake = Router::new().route("/healthz", get(|| async { StatusCode::NO_CONTENT })).route("/v1/copies", post({ let calls = calls.clone(); move |Json(body): Json<Value>| { calls.lock().unwrap().push(body); async { Json(json!([])) } } })).route("/v1/turn", post({
        let started = started.clone(); let release = release.clone(); let turns = turns.clone();
        move |Json(body): Json<Value>| {
            let started = started.clone(); let release = release.clone(); let turns = turns.clone();
            async move {
                turns.lock().unwrap().push(body.clone());
                if body["question"] == "hold" { started.notify_one(); release.notified().await; }
                Json(json!({"revision":1,"status":"complete","answer":"synthetic old answer [1]"}))
            }
        }
    })).route(
        "/v1/personal-ai",
        post(move |Json(body): Json<Value>| {
            let action = body["action"]["kind"].as_str().unwrap().to_owned();
            log.lock().unwrap().push(body.clone());
            let owner = owner_server.clone();
            let active = active.clone();
            let profiles = profiles.clone();
            let personal_limit = personal_limit.clone();
            let state = state_server.clone();
            let gate = gate.clone();
            let options_down = down_server.clone();
            let bad_models = models_server.clone();
            async move {
                if action == "options" && options_down.load(Ordering::SeqCst) { return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({}))); }
                let current = { let a = active.lock().unwrap(); if a.is_null() { Value::Null } else { json!({"id":a["id"],"endpoint_id":a["endpoint_id"],"model":a["model"]}) } };
                let answer = match action.as_str() {
                    "options" => { let mut view=json!({"endpoints":[{"id":"firm_a","name":"Firm Local","models":["model-a"],"key_required":true},{"id":"firm_b","name":"Firm Shared","models":["model-b"],"key_required":false}],"openrouter_models":["vendor/model-a","vendor/model-b"],"active":current,"profiles":profiles.lock().unwrap().clone()});
                        if current["model"]=="model-b" || current["model"]=="vendor/model-b" {
                            let provider=if current["endpoint_id"]=="openrouter" {"OpenRouter"}else{"Firm Shared"};
                            view["tasks"]=json!({"revision":"b".repeat(64),"choices":(["general","writer"].map(|task|json!({
                                "task":task,"model":"a".repeat(64),"label":current["model"],"provider":provider,
                                "local":false,"default":true,"available":true
                            })))});
                        }
                        view
                    },
                    "connect_custom" => {
                        let id = if body["action"]["endpoint_id"] == "firm_a" { "1".repeat(32) } else { "2".repeat(32) };
                        let profile = json!({"id":id,"endpoint_id":body["action"]["endpoint_id"],"model":body["action"]["model"],"available":true});
                        profiles.lock().unwrap().retain(|p| p["id"] != profile["id"]);
                        profiles.lock().unwrap().push(profile.clone());
                        *active.lock().unwrap() = profile;
                        json!({"updated":true,"profile_id":id})
                    }
                    "disconnect" => { let current = std::mem::replace(&mut *active.lock().unwrap(), Value::Null); profiles.lock().unwrap().retain(|p| p["id"] != current["id"]); json!({"updated":true}) },
                    "select_profile" => { let id = &body["action"]["profile_id"]; let selected = profiles.lock().unwrap().iter().find(|p| p["id"] == *id && p["available"] == true).cloned(); let Some(selected) = selected else { return (StatusCode::FORBIDDEN, Json(json!({}))) }; *active.lock().unwrap() = selected; json!({"updated":true}) },
                    "remove_profile" => { let id = &body["action"]["profile_id"]; profiles.lock().unwrap().retain(|p| p["id"] != *id); if active.lock().unwrap()["id"] == *id { *active.lock().unwrap() = Value::Null; } json!({"updated":true}) },
                    "discover_models" => { let id = body["action"]["endpoint_id"].as_str().unwrap(); json!({"models":if bad_models.load(Ordering::SeqCst) { vec!["unapproved"] } else if id == "openrouter" { vec!["vendor/model-a"] } else if id == "firm_a" { vec!["model-a"] } else { vec!["model-b"] }}) },
                    "usage" => json!({"settled_nusd":1200000000_u64,"held_nusd":300000000_u64,"exposure_nusd":1500000000_u64,"run_count":2,"limit_nusd":personal_limit.lock().unwrap().clone(),"firm_limit_nusd":5000000000_u64}),
                    "set_limit" => { *personal_limit.lock().unwrap() = body["action"]["limit_nusd"].clone(); json!({"updated":true}) },
                    "openrouter_start" if body["action"]["model"] == "vendor/model-b" && current["endpoint_id"] == "openrouter" => {
                        let id = "4".repeat(32);
                        let next = json!({"id":id,"endpoint_id":"openrouter","model":"vendor/model-b","available":true});
                        let mut saved = profiles.lock().unwrap();
                        let previous = saved.iter_mut().find(|p| p["id"] == current["id"]).unwrap();
                        *previous = next.clone();
                        *active.lock().unwrap() = next;
                        json!({"updated":true,"profile_id":id})
                    }
                    "openrouter_start" => {
                        *owner.lock().unwrap() = body["session"].as_str().unwrap().into();
                        json!({"url":format!("https://openrouter.ai/auth?state={state}&code_challenge={}&code_challenge_method=S256&callback_url=https%3A%2F%2F{HOST}%2Fapp%2Fsettings%2Fai%2Fopenrouter%2Fcallback", "x".repeat(43))})
                    }
                    "openrouter_callback" if body["session"] == *owner.lock().unwrap() && body["action"]["state"] == state && body["action"]["code"] == "synthetic-code" => {
                        if body["staff"] == "22222222222222222222222222222222" { gate.0.store(false, Ordering::SeqCst); }
                        json!({"pending":"f".repeat(64)})
                    }
                    "openrouter_commit" if body["action"]["pending"] == "f".repeat(64) => { let id = "3".repeat(32); let profile = json!({"id":id,"endpoint_id":"openrouter","model":"vendor/model-a","available":true}); profiles.lock().unwrap().retain(|p| p["id"] != profile["id"]); profiles.lock().unwrap().push(profile.clone()); *active.lock().unwrap() = profile; json!({"updated":true,"profile_id":id}) },
                    _ => return (StatusCode::FORBIDDEN, Json(json!({}))),
                };
                (StatusCode::OK, Json(answer))
            }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, fake).await.unwrap() });
    let secret = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(secret.path(), "d".repeat(64)).unwrap();
    let config: AssistantPluginConfig =
        serde_json::from_value(json!({"origin":format!("http://{addr}"),"credential_file":secret.path(),"saved_copies":true})).unwrap();
    let gateway = AssistantGateway::configured(config).unwrap();
    let mut app_state = make_staff_state_with_plan(assistant::plan_stub_with_chat(true));
    app_state.bridge = actor.clone();
    app_state.auth_installation_id = FIRM.into();
    app_state.plugins = Some(Arc::new(PluginState {
        catalogue: None,
        not_activated: Default::default(),
        exchange: Arc::new(AnySession),
        staff: Some(Arc::new(AnySession)),
        forward: admission.clone(),
    }));
    let recordings = tempfile::tempdir().unwrap();
    app_state.capture = super::capture::capture_state(recordings.path()).capture;
    let app = routes_with_assistant_gateway(app_state, false, Some(gateway));
    if let Ok(port) = std::env::var("ASSISTANT_PERSONAL_BROWSER_PORT") {
        let listener = tokio::net::TcpListener::bind(format!("127.0.0.1:{port}")).await.unwrap();
        println!("Personal AI browser fixture listening on {}", listener.local_addr().unwrap());
        axum::serve(listener, app).await.unwrap();
        return;
    }
    let origin = format!("https://{HOST}");
    let (status, settings) = ask(&app, "/app/settings", "", &origin).await;
    assert_eq!(status, 200);
    assert!(settings.contains("AI connections"));
    let mine = settings.split_once("<h2>My settings</h2>").unwrap().1.split_once("</section>").unwrap().0;
    assert_eq!(mine.matches("data-settings-destination").count(), 2);
    assert!(mine.contains("My AI connections") && mine.contains("My recordings") && !mine.contains("<form"));
    let (status, page) = ask(&app, "/app/settings/ai", "", &origin).await;
    assert_eq!(status, 200);
    assert!(page.contains("<h1>My AI connections</h1>") && page.contains("OpenRouter") && page.contains("Custom endpoint"));
    assert!(page.find("OpenRouter").unwrap() < page.find("Custom endpoint").unwrap());
    assert_eq!(page.matches("type=\"password\"").count(), 1);
    assert!(page.contains("Usage and spending") && page.contains("USD 1.20") && !page.contains("1.200000000") && page.contains("Firm limit"));
    let (status, correction) = ask(&app, "/app/settings/ai", "action=set_limit&limit=-2%22%3C", &origin).await;
    assert_eq!(status, 400);
    assert!(correction.contains("-2&quot;&lt;"));
    for (raw, expected) in [("0", json!(0)), ("", json!(null))] {
        assert_eq!(ask(&app, "/app/settings/ai", &format!("action=set_limit&limit={raw}"), &origin).await.0, 303);
        assert_eq!(calls.lock().unwrap().last().unwrap()["action"]["limit_nusd"], expected);
    }
    assert_eq!(ask(&app, "/app/settings/ai", "action=set_limit&limit=1.25", &origin).await.0, 303);
    assert_eq!(calls.lock().unwrap().iter().rev().find(|v| v["action"]["kind"] == "set_limit").unwrap()["action"]["limit_nusd"], 1_250_000_000_u64);
    let (_, reloaded) = ask(&app, "/app/settings/ai", "", &origin).await;
    assert!(reloaded.contains(r#"aria-describedby="limit-help" value="1.25""#));
    assert_eq!(ask(&app, "/app/settings/ai", "action=discover_models&endpoint_id=firm_a", &origin).await.0, 200);
    bad_models.store(true, Ordering::SeqCst);
    assert_eq!(ask(&app, "/app/settings/ai", "action=discover_models&endpoint_id=firm_a", &origin).await.0, 502);
    bad_models.store(false, Ordering::SeqCst);
    assert!(!page.contains("http://127.0.0.1") && !page.contains("d".repeat(64).as_str()));
    let (_, chat) = ask(&app, PANEL, "", &origin).await;
    assert!(chat.contains("My AI connections"));
    let question = submit(&chat, "agreement-v1-p2", "synthetic+question", "send");
    assert!(ask(&app, PANEL, &question, &origin).await.1.contains("synthetic old answer [1]"));
    assert_eq!(
        ask(&app, "/app/settings/ai", "action=connect_custom&endpoint_id=firm_a&model=model-a&key=synthetic-key", "https://wrong.invalid").await.0,
        403
    );
    assert_eq!(ask(&app, "/app/settings/ai", "action=connect_custom&endpoint_id=firm_a&model=model-a&key=synthetic-key", &origin).await.0, 303);
    assert!(!ask(&app, PANEL, "", &origin).await.1.contains("synthetic old answer [1]"));
    let (_, fresh) = ask(&app, PANEL, "", &origin).await;
    let held = submit(&fresh, "agreement-v1-p2", "hold", "send");
    let underway = tokio::spawn({
        let app = app.clone();
        let origin = origin.clone();
        async move { ask(&app, PANEL, &held, &origin).await }
    });
    tokio::time::timeout(Duration::from_secs(3), started.notified()).await.unwrap();
    assert_eq!(ask(&app, "/app/settings/ai", "action=disconnect", &origin).await.0, 303);
    release.notify_one();
    let (status, stale) = underway.await.unwrap();
    assert_eq!(status, 403);
    assert!(!stale.contains("synthetic old answer [1]"));
    assert_eq!(ask(&app, "/app/settings/ai", "action=connect_custom&endpoint_id=firm_b&model=model-b&key=unexpected", &origin).await.0, 403);
    assert_eq!(ask(&app, "/app/settings/ai", "action=connect_custom&endpoint_id=firm_b&model=model-b", &origin).await.0, 303);
    assert_eq!(ask(&app, "/app/settings/ai", "action=connect_custom&endpoint_id=firm_a&model=model-a&key=synthetic-key", &origin).await.0, 303);
    let (_, profiles_page) = ask(&app, "/app/settings/ai", "", &origin).await;
    assert!(profiles_page.contains("model-a") && profiles_page.contains("model-b"));
    assert_eq!(ask(&app, "/app/settings/ai", &format!("action=select_profile&profile_id={}", "2".repeat(32)), &origin).await.0, 303);
    options_down.store(true, Ordering::SeqCst);
    let (_, settings) = ask(&app, "/app/settings", "", &origin).await;
    assert!(settings.contains("My AI connections") && settings.contains("Unavailable · Retry"));
    assert!(settings.contains("My recordings"));
    let (_, unavailable_panel) = ask(&app, PANEL, "", &origin).await;
    assert!(!unavailable_panel.contains("Connection and model"));
    options_down.store(false, Ordering::SeqCst);
    let stale_send = submit(&unavailable_panel, "agreement-v1-p2", "not+silently+switched", "send");
    assert_eq!(ask(&app, PANEL, &stale_send, &origin).await.0, 409);
    let (_, panel) = ask(&app, PANEL, "", &origin).await;
    assert!(panel.contains("Task and model") && panel.contains("Firm Shared") && !panel.contains("Use connection"));
    let switch = format!(
        "thread={}&request={}&revision={}&source=&question=&action=select_profile&profile_id={}",
        field(&panel, "thread"),
        field(&panel, "request"),
        field(&panel, "revision"),
        "1".repeat(32)
    );
    assert_eq!(ask(&app, PANEL, &switch, &origin).await.0, 400);
    let current = submit(&panel, "agreement-v1-p2", "first+question", "send");
    let (_, answered) = ask(&app, PANEL, &current, &origin).await;
    assert!(answered.contains("first question"));
    let count = turns.lock().unwrap().len();
    let change = |page: &str, index: usize| format!("{}&choice={index}", submit(page, "", "", "switch_task"));
    assert_eq!(ask(&app, PANEL, &change(&answered, 99), &origin).await.0, 403);
    let (_, writer) = ask(&app, PANEL, &change(&answered, 1), &origin).await;
    assert!(!writer.contains("first question"));
    assert_eq!(ask(&app, PANEL, &change(&answered, 1), &origin).await.0, 409);
    assert_eq!(turns.lock().unwrap().len(), count);
    let (_, written) = ask(&app, PANEL, &submit(&writer, "agreement-v1-p2", "second+question", "send"), &origin).await;
    assert_eq!(turns.lock().unwrap().last().unwrap()["pin"]["task"], "writer");
    let (_, returned) = ask(&app, PANEL, &change(&written, 0), &origin).await;
    assert!(returned.contains("first question") && !returned.contains("second question"));
    assert_eq!(ask(&app, PANEL, &change(&answered, 1), &origin).await.0, 409);
    assert_eq!(turns.lock().unwrap().len(), count + 1);
    assert_eq!(ask(&app, "/app/settings/ai", &format!("action=select_profile&profile_id={}", "1".repeat(32)), &origin).await.0, 303);
    let (_, panel) = ask(&app, PANEL, "", &origin).await;
    let send = submit(&panel, "agreement-v1-p2", "pinned+question", "send");
    assert_eq!(ask(&app, PANEL, &send, &origin).await.0, 200);
    assert_eq!(turns.lock().unwrap().last().unwrap()["profile_id"], "1".repeat(32));
    assert_eq!(ask(&app, "/app/assistant/panel/copies", "", &origin).await.0, 200);
    assert_eq!(calls.lock().unwrap().iter().rev().find(|v| v["action"]["kind"] == "browse").unwrap()["profile_id"], "1".repeat(32));
    assert!(profiles_page.contains("cell-actions") && profiles_page.contains("review_remove_profile"));
    let (status, review) = ask(&app, "/app/settings/ai", &format!("action=review_remove_profile&profile_id={}", "1".repeat(32)), &origin).await;
    assert_eq!(status, 200);
    assert!(review.contains("remove_profile") && review.contains("Cancel"));
    assert!(!calls.lock().unwrap().iter().any(|v| v["action"]["kind"] == "remove_profile"));
    assert_eq!(ask(&app, "/app/settings/ai", &format!("action=remove_profile&profile_id={}", "1".repeat(32)), &origin).await.0, 303);

    async fn request(app: &Router, method: &str, path: &str, cookie: &str, body: &str, origin: &str) -> (StatusCode, HeaderMap, String) {
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, HOST)
            .header(header::COOKIE, cookie)
            .header(header::ORIGIN, origin)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(body.to_owned()))
            .unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let headers = res.headers().clone();
        let body = String::from_utf8(to_bytes(res.into_body(), 131072).await.unwrap().to_vec()).unwrap();
        (status, headers, body)
    }
    let base_cookie = format!("__Host-auth-session={SESSION}");
    let (status, _, _) =
        request(&app, "GET", &format!("/app/settings/ai/openrouter/callback?state={state}&code=synthetic-code"), "", "", &origin).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a callback without an authenticated start is refused");
    let (status, headers, page) =
        request(&app, "POST", "/app/settings/ai", &base_cookie, "action=openrouter_start&model=vendor%2Fmodel-a", &origin).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("Continue to OpenRouter") && !page.contains(&state) && !page.contains("https://openrouter.ai"));
    let pending = headers[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap().to_owned();
    let cookie = format!("{base_cookie}; {pending}");
    let (status, headers, _) = request(&app, "GET", "/app/settings/ai/openrouter/go", &cookie, "", &origin).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert!(headers[header::LOCATION].to_str().unwrap().starts_with("https://openrouter.ai/auth?"));
    let (status, headers, body) =
        request(&app, "GET", &format!("/app/settings/ai/openrouter/callback?state={state}&code=synthetic-code"), "", "", &origin).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(headers[header::LOCATION], "/app/settings/ai/openrouter/finish");
    assert!(!body.contains("synthetic-code") && !body.contains(&state));
    assert_eq!(headers[header::REFERRER_POLICY], "no-referrer");
    let callback_cookie = headers[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap();
    let cross_cookie = format!("__Host-auth-session={}; {callback_cookie}", "b".repeat(64));
    assert_eq!(request(&app, "POST", "/app/settings/ai/openrouter/finish", &cross_cookie, "", &origin).await.0, StatusCode::FORBIDDEN);
    let proper_cookie = format!("{base_cookie}; {callback_cookie}");
    assert_eq!(
        request(&app, "POST", "/app/settings/ai/openrouter/finish", &proper_cookie, "", "https://wrong.invalid").await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(request(&app, "POST", "/app/settings/ai/openrouter/finish", &proper_cookie, "", &origin).await.0, StatusCode::SEE_OTHER);
    assert_eq!(request(&app, "POST", "/app/settings/ai/openrouter/finish", &proper_cookie, "", &origin).await.0, StatusCode::FORBIDDEN);
    assert_eq!(calls.lock().unwrap().iter().filter(|v| v["action"]["kind"] == "openrouter_commit").count(), 1);
    let (status, headers, _) =
        request(&app, "POST", "/app/settings/ai", &base_cookie, "action=openrouter_start&model=vendor%2Fmodel-b", &origin).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(headers[header::LOCATION], "/app/settings/ai");
    assert!(!headers.contains_key(header::SET_COOKIE));
    let (_, _, page) = request(&app, "GET", "/app/settings/ai", &base_cookie, "", &origin).await;
    assert!(page.contains("Change model") && page.contains("vendor/model-b"));
    assert!(!page.contains("Sign in with OpenRouter") && !page.contains(r#"<option value="vendor/model-b""#));
    // A package revoked during the provider exchange must prevent the commit.
    *actor.0.lock().unwrap() = "22222222222222222222222222222222".into();
    let (status, headers, _) =
        request(&app, "POST", "/app/settings/ai", &base_cookie, "action=openrouter_start&model=vendor%2Fmodel-a", &origin).await;
    assert_eq!(status, StatusCode::OK);
    let pending = headers[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap();
    let cookie = format!("{base_cookie}; {pending}");
    assert_eq!(request(&app, "GET", "/app/settings/ai/openrouter/go", &cookie, "", &origin).await.0, StatusCode::SEE_OTHER);
    let (status, headers, _) =
        request(&app, "GET", &format!("/app/settings/ai/openrouter/callback?state={state}&code=synthetic-code"), "", "", &origin).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    let pending = headers[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap();
    let cookie = format!("{base_cookie}; {pending}");
    assert_eq!(request(&app, "POST", "/app/settings/ai/openrouter/finish", &cookie, "", &origin).await.0, StatusCode::FORBIDDEN);
    assert_eq!(calls.lock().unwrap().iter().filter(|v| v["action"]["kind"] == "openrouter_commit").count(), 1);
    admission.0.store(false, Ordering::SeqCst);
    assert!(!ask(&app, "/app/settings", "", &origin).await.1.contains("AI connections"));
    assert_eq!(ask(&app, "/app/settings/ai", "", &origin).await.0, 403);
    server.abort();
}

/// Common setup for retry tests: listener, bearer, secret, app, origin and calls.
/// Each test builds its own backend route handler and spawns the server task.
struct RetryTestEnv {
    listener: tokio::net::TcpListener,
    bearer: String,
    _secret: tempfile::NamedTempFile,
    app: Router,
    origin: String,
    calls: Arc<Mutex<Vec<Value>>>,
}

async fn retry_test_env() -> RetryTestEnv {
    retry_test_env_with(|_| {}).await
}

async fn retry_test_env_with(change: impl FnOnce(&mut AppState)) -> RetryTestEnv {
    let calls = Arc::new(Mutex::new(Vec::<Value>::new()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let bearer = "d".repeat(64);
    let secret = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(secret.path(), &bearer).unwrap();
    // Ensure group/other have no permissions (credential() checks 0o077 mask).
    std::fs::set_permissions(secret.path(), std::fs::Permissions::from_mode(0o600)).unwrap();
    let config: AssistantPluginConfig =
        serde_json::from_value(json!({"origin": format!("http://{addr}"), "credential_file": secret.path(), "saved_copies": false})).unwrap();
    let gateway = AssistantGateway::configured(config).unwrap();
    let mut state = make_staff_state_with_plan(assistant::plan_stub_with_chat(true));
    state.bridge = Arc::new(Actor(Mutex::new(ADMIN_ID.into())));
    state.auth_installation_id = FIRM.into();
    state.plugins = Some(Arc::new(PluginState {
        catalogue: None,
        not_activated: Default::default(),
        exchange: Arc::new(plugins::Exchange),
        staff: Some(Arc::new(plugins::Exchange)),
        forward: Arc::new(Admission(AtomicBool::new(true), AtomicBool::new(true))),
    }));
    change(&mut state);
    let app = routes_with_assistant_gateway(state, false, Some(gateway));
    let origin = format!("https://{HOST}");
    RetryTestEnv { listener, bearer, _secret: secret, app, origin, calls }
}

#[tokio::test]
async fn retry_429_clears_pending_and_allows_next_question() {
    let first_call = Arc::new(AtomicBool::new(true));
    let RetryTestEnv { listener, bearer, app, origin, calls, _secret } = retry_test_env().await;
    let backend = Router::new().route("/healthz", get(|| async { StatusCode::NO_CONTENT })).route("/v1/turn", {
        let first_call = first_call.clone();
        let calls = calls.clone();
        let bearer = bearer.clone();
        post(move |headers: axum::http::HeaderMap, Json(turn): Json<Value>| {
            let is_first = first_call.swap(false, Ordering::SeqCst);
            let calls = calls.clone();
            let bearer = bearer.clone();
            async move {
                assert_eq!(headers[axum::http::header::AUTHORIZATION], format!("Bearer {bearer}"));
                assert_eq!(turn["firm"], FIRM);
                let revision = turn["revision"].as_u64().unwrap();
                if is_first {
                    calls.lock().unwrap().push(turn);
                    (StatusCode::TOO_MANY_REQUESTS, Json(json!({})))
                } else {
                    let reply = json!({"revision": revision + 1, "answer": "test answer", "status": "complete"});
                    calls.lock().unwrap().push(turn);
                    (StatusCode::OK, Json(reply))
                }
            }
        })
    });
    let server = tokio::spawn(async move { axum::serve(listener, backend).await.unwrap() });
    let (_, page) = ask(&app, PANEL, "", &origin).await;
    assert!(page.contains("question"));
    let request_before = field(&page, "request").to_owned();
    let send1 = submit(&page, "agreement-v1-p2", "What is the notice period?", "send");
    let (status, response) = ask(&app, PANEL, &send1, &origin).await;
    assert_eq!(status, 200, "{response}");
    assert!(response.contains("Your question was not sent to the AI provider"), "{response}");
    assert!(response.contains("What is the notice period?"), "{response}");
    // Request id must change after 429 (pending cleared, next_request used).
    let request_after = field(&response, "request").to_owned();
    assert_ne!(request_after, request_before, "request id must change after 429");
    assert_eq!(calls.lock().unwrap().len(), 1);
    let send2 = submit(&response, "agreement-v1-p2", "What about the rent?", "send");
    let (status, response2) = ask(&app, PANEL, &send2, &origin).await;
    assert_eq!(status, 200, "{response2}");
    assert!(response2.contains("test answer"), "{response2}");
    assert_eq!(calls.lock().unwrap().len(), 2);
    server.abort();
    let _ = _secret;
}

#[tokio::test]
async fn retry_503_keeps_pending_and_retry_succeeds() {
    let first_call = Arc::new(AtomicBool::new(true));
    let RetryTestEnv { listener, bearer, app, origin, calls, _secret } = retry_test_env().await;
    let backend = Router::new().route("/healthz", get(|| async { StatusCode::NO_CONTENT })).route("/v1/turn", {
        let first_call = first_call.clone();
        let calls = calls.clone();
        let bearer = bearer.clone();
        post(move |headers: axum::http::HeaderMap, Json(turn): Json<Value>| {
            let is_first = first_call.swap(false, Ordering::SeqCst);
            let calls = calls.clone();
            let bearer = bearer.clone();
            async move {
                assert_eq!(headers[axum::http::header::AUTHORIZATION], format!("Bearer {bearer}"));
                assert_eq!(turn["firm"], FIRM);
                let revision = turn["revision"].as_u64().unwrap();
                if is_first {
                    calls.lock().unwrap().push(turn);
                    (StatusCode::SERVICE_UNAVAILABLE, Json(json!({})))
                } else {
                    let reply = json!({"revision": revision + 1, "answer": "retry answer", "status": "complete"});
                    calls.lock().unwrap().push(turn);
                    (StatusCode::OK, Json(reply))
                }
            }
        })
    });
    let server = tokio::spawn(async move { axum::serve(listener, backend).await.unwrap() });
    let (_, page) = ask(&app, PANEL, "", &origin).await;
    let request_before = field(&page, "request").to_owned();
    let send1 = submit(&page, "agreement-v1-p2", "Same question?", "send");
    let (status, response) = ask(&app, PANEL, &send1, &origin).await;
    assert_eq!(status, 200, "{response}");
    assert!(response.contains("could not confirm"), "{response}");
    assert!(response.contains("Same question?"), "{response}");
    // Request id must stay the same after 503 (pending preserved, same request id).
    let request_after = field(&response, "request").to_owned();
    assert_eq!(request_after, request_before, "request id must stay the same after 503");
    assert_eq!(calls.lock().unwrap().len(), 1);
    let send2 = submit(&response, "agreement-v1-p2", "Same question?", "send");
    let (status, response2) = ask(&app, PANEL, &send2, &origin).await;
    assert_eq!(status, 200, "{response2}");
    assert!(response2.contains("retry answer"), "{response2}");
    {
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[1]["request"], calls[0]["request"], "503 retry must reuse the request id");
        assert_eq!(calls[1]["question"], "Same question?", "503 retry must reuse the question");
        assert_eq!(calls[1], calls[0]);
    }
    server.abort();
}

/// The first try has an unknown result. A refusal of the next one does not make the question unsent.
#[tokio::test]
async fn a_refused_retry_keeps_the_unknown_result_of_the_first_try() {
    let RetryTestEnv { listener, app, origin, calls, _secret, .. } = retry_test_env().await;
    let log = calls.clone();
    let backend = Router::new().route("/healthz", get(|| async { StatusCode::NO_CONTENT })).route(
        "/v1/turn",
        post(move |Json(turn): Json<Value>| {
            let mut calls = log.lock().unwrap();
            calls.push(turn);
            let status =
                [StatusCode::SERVICE_UNAVAILABLE, StatusCode::TOO_MANY_REQUESTS, StatusCode::FORBIDDEN, StatusCode::CONFLICT][calls.len() - 1];
            async move { (status, Json(json!({}))) }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, backend).await.unwrap() });
    let (_, mut page) = ask(&app, PANEL, "", &origin).await;
    for expected in ["could not confirm", "still cannot confirm", "still cannot confirm", "can no longer continue"] {
        let (status, next) = ask(&app, PANEL, &submit(&page, "agreement-v1-p2", "Sent before?", "send"), &origin).await;
        assert_eq!(status, 200, "{next}");
        assert!(next.contains(expected) && next.contains("Sent before?") && !next.contains("was not sent"), "{next}");
        page = next;
    }
    {
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 4);
        assert!(calls.iter().all(|call| call == &calls[0]), "{calls:?}");
    }
    // The new chat does not get the question, because it may have been sent.
    assert!(page.contains("does not go to the new chat"), "{page}");
    let (status, fresh) = ask(&app, PANEL, &submit(&page, "", "", "clear"), &origin).await;
    assert_eq!(status, 200, "{fresh}");
    assert!(fresh.contains(">Send<") && !fresh.contains("Sent before?"), "{fresh}");
    server.abort();
}

#[tokio::test]
async fn retry_403_clears_pending_and_shows_access_message() {
    let RetryTestEnv { listener, bearer, app, origin, calls, _secret } = retry_test_env().await;
    let backend = Router::new().route("/healthz", get(|| async { StatusCode::NO_CONTENT })).route("/v1/turn", {
        let calls = calls.clone();
        let bearer = bearer.clone();
        post(move |headers: axum::http::HeaderMap, Json(turn): Json<Value>| {
            let calls = calls.clone();
            let bearer = bearer.clone();
            async move {
                assert_eq!(headers[axum::http::header::AUTHORIZATION], format!("Bearer {bearer}"));
                calls.lock().unwrap().push(turn);
                (StatusCode::FORBIDDEN, Json(json!({})))
            }
        })
    });
    let server = tokio::spawn(async move { axum::serve(listener, backend).await.unwrap() });
    let (_, page) = ask(&app, PANEL, "", &origin).await;
    assert!(page.contains("question"));
    let request_before = field(&page, "request").to_owned();
    let send1 = submit(&page, "agreement-v1-p2", "Check access?", "send");
    let (status, response) = ask(&app, PANEL, &send1, &origin).await;
    assert_eq!(status, 200, "{response}");
    assert!(response.contains("Your question was not sent"), "{response}");
    assert!(response.contains("Check access?"), "{response}");
    // Request id must change after 403 (pending cleared, next_request used).
    let request_after = field(&response, "request").to_owned();
    assert_ne!(request_after, request_before, "request id must change after 403");
    assert_eq!(calls.lock().unwrap().len(), 1);
    server.abort();
    let _ = _secret;
}

#[tokio::test]
async fn retry_409_closes_the_chat_and_takes_the_question_to_a_new_one() {
    let RetryTestEnv { listener, bearer, app, origin, calls, _secret } = retry_test_env().await;
    let backend = Router::new().route("/healthz", get(|| async { StatusCode::NO_CONTENT })).route("/v1/turn", {
        let calls = calls.clone();
        let bearer = bearer.clone();
        post(move |headers: axum::http::HeaderMap, Json(turn): Json<Value>| {
            let calls = calls.clone();
            let bearer = bearer.clone();
            async move {
                assert_eq!(headers[axum::http::header::AUTHORIZATION], format!("Bearer {bearer}"));
                calls.lock().unwrap().push(turn);
                (StatusCode::CONFLICT, Json(json!({})))
            }
        })
    });
    let server = tokio::spawn(async move { axum::serve(listener, backend).await.unwrap() });
    let (_, page) = ask(&app, PANEL, "", &origin).await;
    assert!(page.contains("question"));
    let send1 = submit(&page, "agreement-v1-p2", "Continue?", "send");
    let (status, response) = ask(&app, PANEL, &send1, &origin).await;
    assert_eq!(status, 200, "{response}");
    assert!(response.contains("can no longer continue"), "{response}");
    assert!(response.contains("Start a new one"), "{response}");
    // The closed chat shows the question and has no Send, also after the person opens the panel again.
    for page in [response, ask(&app, PANEL, "", &origin).await.1] {
        assert!(page.contains("<blockquote>Continue?</blockquote>") && !page.contains(">Send<"), "{page}");
    }
    let (_, closed) = ask(&app, PANEL, "", &origin).await;
    let (status, again) = ask(&app, PANEL, &submit(&closed, "agreement-v1-p2", "Continue?", "send"), &origin).await;
    assert_eq!(status, 200, "{again}");
    assert!(again.contains("can no longer continue"), "{again}");
    assert_eq!(calls.lock().unwrap().len(), 1, "a closed chat sent a question");
    // The new chat has the question and the sample, and nothing is sent until the person sends it.
    let (status, fresh) = ask(&app, PANEL, &submit(&again, "", "", "clear"), &origin).await;
    assert_eq!(status, 200, "{fresh}");
    assert!(fresh.contains(">Continue?</textarea>") && fresh.contains(">Send<"), "{fresh}");
    assert!(fresh.contains(r#"<option value="agreement-v1-p2" selected>"#), "{fresh}");
    assert_ne!(field(&fresh, "thread"), field(&again, "thread"));
    assert_eq!(calls.lock().unwrap().len(), 1);
    server.abort();
}

/// The task of a closed chat can end. The question still goes to the next chat and the next task.
#[tokio::test]
async fn a_closed_chat_keeps_its_question_when_its_task_ends() {
    let RetryTestEnv { listener, app, origin, calls, _secret, .. } = retry_test_env().await;
    let ended = Arc::new(AtomicBool::new(false));
    let (turn_ended, log) = (ended.clone(), calls.clone());
    let backend = Router::new()
        .route("/healthz", get(|| async { StatusCode::NO_CONTENT }))
        .route(
            "/v1/personal-ai",
            post(move || {
                let (tasks, revision) = if ended.load(Ordering::SeqCst) { (vec!["writer"], "c") } else { (vec!["general", "writer"], "b") };
                let choice = |task| {
                    json!({"task": task, "model": "a".repeat(64), "label": "model-b", "provider": "Firm Shared",
                           "local": false, "default": true, "available": true})
                };
                let choices: Vec<Value> = tasks.into_iter().map(choice).collect();
                let tasks = json!({"revision": revision.repeat(64), "choices": choices});
                async move { Json(json!({"endpoints": [], "openrouter_models": [], "active": null, "profiles": [], "tasks": tasks})) }
            }),
        )
        .route(
            "/v1/turn",
            post(move |Json(turn): Json<Value>| {
                log.lock().unwrap().push(turn);
                turn_ended.store(true, Ordering::SeqCst);
                async { (StatusCode::CONFLICT, Json(json!({}))) }
            }),
        );
    let server = tokio::spawn(async move { axum::serve(listener, backend).await.unwrap() });
    let (_, page) = ask(&app, PANEL, "", &origin).await;
    assert!(page.contains("Task and model") && page.contains(">Send<"), "{page}");
    let (status, _) = ask(&app, PANEL, &submit(&page, "agreement-v1-p2", "Continue?", "send"), &origin).await;
    assert_eq!(status, 200);
    let (_, closed) = ask(&app, PANEL, "", &origin).await;
    assert!(closed.contains("<blockquote>Continue?</blockquote>") && closed.contains("Start new chat") && !closed.contains(">Send<"), "{closed}");
    let (status, fresh) = ask(&app, PANEL, &submit(&closed, "", "", "clear"), &origin).await;
    assert_eq!(status, 200, "{fresh}");
    assert!(!fresh.contains(">Send<"), "{fresh}");
    let (status, writer) = ask(&app, PANEL, &format!("{}&choice=0", submit(&fresh, "", "", "switch_task")), &origin).await;
    assert_eq!(status, 200, "{writer}");
    assert!(writer.contains(">Continue?</textarea>") && writer.contains(">Send<"), "{writer}");
    assert!(writer.contains(r#"<option value="agreement-v1-p2" selected>"#), "{writer}");
    assert_eq!(calls.lock().unwrap().len(), 1);
    server.abort();
}

/// The setting for saved fields is an environment variable of the process, so this test starts itself again with it.
#[tokio::test]
async fn a_closed_chat_shows_no_saved_field_after_access_ends() {
    if std::env::var("LINCHPIN_CHAT_DRAFT_CONTEXT").as_deref() != Ok("1") {
        let name = "assistant_plugin::a_closed_chat_shows_no_saved_field_after_access_ends";
        let run = Command::new(std::env::current_exe().unwrap()).args(["--exact", name]).env("LINCHPIN_CHAT_DRAFT_CONTEXT", "1").output().unwrap();
        let text = String::from_utf8_lossy(&run.stdout);
        assert!(run.status.success() && text.contains("1 passed"), "{text}");
        return;
    }
    let desk = draft::Desk::new(true);
    desk.set_chat_link(true);
    let RetryTestEnv { listener, app, origin, calls, _secret, .. } = retry_test_env_with(|state| {
        state.bridge = Arc::new(Actor(Mutex::new(plugins::ADA.into())));
        state.draft = Some(desk.draft.clone());
    })
    .await;
    let log = calls.clone();
    let backend = Router::new().route("/healthz", get(|| async { StatusCode::NO_CONTENT })).route(
        "/v1/turn",
        post(move |Json(turn): Json<Value>| {
            log.lock().unwrap().push(turn);
            async { (StatusCode::CONFLICT, Json(json!({}))) }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, backend).await.unwrap() });
    let attach = format!("document={}&revision=1&field=deponent_name", desk.chat_context_sample().await);
    let (status, panel) = ask(&app, "/app/assistant/panel/draft", &attach, &origin).await;
    assert_eq!(status, 200, "{panel}");
    let (status, closed) = ask(&app, PANEL, &submit(&panel, "saved-draft-field", "Notice", "send"), &origin).await;
    assert_eq!(status, 200, "{closed}");
    assert!(closed.contains("can no longer continue") && closed.contains("Synthetic Deponent"), "{closed}");
    desk.set_chat_link(false);
    let (status, refused) = ask(&app, PANEL, &submit(&closed, "saved-draft-field", "Notice", "send"), &origin).await;
    assert_eq!(status, 403, "{refused}");
    assert!(!refused.contains("Synthetic Deponent"), "{refused}");
    assert_eq!(calls.lock().unwrap().len(), 1);
    server.abort();
}

/// Uses the separately built private service and synthetic provider settings. No provider call is made.
#[tokio::test]
async fn personal_ai_real_service() {
    let Some(binary) = std::env::var_os("LINCHPIN_TEST_ASSISTANT_PERSONAL_EXECUTABLE") else { return };
    let dir = tempfile::tempdir().unwrap();
    let credential = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
    std::fs::write(credential.path(), "d".repeat(64)).unwrap();
    let key = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
    std::fs::write(key.path(), "k".repeat(32)).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    let settings = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
    let config = json!({"listen":addr,"firm":FIRM,"credential_file":credential.path(),"personal":{
        "directory":dir.path().join("personal"),"key_file":key.path(),"checkpoint":dir.path().join("checkpoint"),
        "endpoints":[{"id":"firm_a","name":"Firm Local","base_url":"https://synthetic.invalid/v1","models":["model-a"],"key_required":true}],
        "openrouter":{"callback_url":format!("https://{HOST}/app/settings/ai/openrouter/callback"),"models":["vendor/model-a"]}
    }});
    serde_json::to_writer(settings.as_file(), &config).unwrap();
    let child = Command::new(binary).arg(settings.path()).stdin(Stdio::null()).spawn().unwrap();
    let _process = ServiceProcess(child);
    let mut ready = false;
    for _ in 0..200 {
        if tokio::net::TcpStream::connect(addr).await.is_ok() {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(ready, "synthetic personal Assistant fixture did not start");
    let gateway_config: AssistantPluginConfig =
        serde_json::from_value(json!({"origin":format!("http://{addr}"),"credential_file":credential.path(),"saved_copies":false})).unwrap();
    let gateway = AssistantGateway::configured(gateway_config).unwrap();
    let mut state = make_staff_state_with_plan(assistant::plan_stub_with_chat(true));
    state.bridge = Arc::new(Actor(Mutex::new(ADMIN_ID.into())));
    state.auth_installation_id = FIRM.into();
    state.plugins = Some(Arc::new(PluginState {
        catalogue: None,
        not_activated: Default::default(),
        exchange: Arc::new(plugins::Exchange),
        staff: Some(Arc::new(plugins::Exchange)),
        forward: Arc::new(Admission(AtomicBool::new(true), AtomicBool::new(true))),
    }));
    let app = routes_with_assistant_gateway(state, false, Some(gateway));
    let origin = format!("https://{HOST}");
    let (_, page) = ask(&app, "/app/settings/ai", "", &origin).await;
    assert!(page.contains("Firm Local") && page.contains("OpenRouter") && !page.contains("synthetic.invalid"));
    assert_eq!(ask(&app, "/app/settings/ai", "action=connect_custom&endpoint_id=firm_a&model=model-a&key=synthetic-key", &origin).await.0, 303);
    let (_, page) = ask(&app, "/app/settings/ai", "", &origin).await;
    assert!(page.contains("Saved") && !page.contains("synthetic-key") && !page.contains("synthetic.invalid"));
    assert_eq!(ask(&app, "/app/settings/ai", "action=disconnect", &origin).await.0, 303);
    let (status, page) = ask(&app, "/app/settings/ai", "action=openrouter_start&model=vendor%2Fmodel-a", &origin).await;
    assert_eq!(status, 200);
    assert!(page.contains("Continue to OpenRouter") && !page.contains("https://openrouter.ai"));
}
