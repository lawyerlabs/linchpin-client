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
    assert_eq!(ask(app, COPIES, &format!("command=rename&{original}&title=Stale"), origin).await.0, 409);
    let named_ref = format!("source=agreement-v1-p2&id={id}&revision={}", field(&named, "revision"));
    let (status, organized) = ask(app, COPIES, &format!("command=organize&{named_ref}&folder=Synthetic+folder"), origin).await;
    assert_eq!(status, 200);
    assert!(organized.contains("Synthetic folder"));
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
    assert!(confirmation.contains("Delete this private copy?"));
    let remove = format!("command=delete&{reference}&confirmation={}", field(&confirmation, "confirmation"));
    let (status, removed) = ask(app, COPIES, &remove, origin).await;
    assert_eq!(status, 200);
    assert!(removed.contains("Saved copy deleted.") && removed.contains("No saved conversations"));
    assert_eq!(ask(app, COPIES, &format!("command=resume&{reference}"), origin).await.0, 409);
}
