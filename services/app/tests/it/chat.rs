use super::*;
use axum::{Json, Router, body::to_bytes};
use linchpin_app::assistant::AssistantState;
use serde_json::Value;
use std::{sync::Mutex, time::Duration};
const HOME: &str = "/app/chat";
const PANEL: &str = "/app/chat/panel";
const SEND: &str = "/app/assistant/api/v1/chat";

async fn fixture(grant: bool, desk: &draft::Desk) -> (Router, Arc<Mutex<Vec<Value>>>) {
    fixture_with_plan(assistant::plan_stub_with_chat(grant), desk, None).await
}

async fn fixture_with_plan(
    plan: Arc<dyn PlanExchange>,
    desk: &draft::Desk,
    response_gate: Option<Arc<tokio::sync::Notify>>,
) -> (Router, Arc<Mutex<Vec<Value>>>) {
    fixture_with_state(make_staff_state_with_plan(plan), desk, response_gate).await
}

async fn fixture_with_state(
    mut state: AppState,
    desk: &draft::Desk,
    response_gate: Option<Arc<tokio::sync::Notify>>,
) -> (Router, Arc<Mutex<Vec<Value>>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    state.draft = Some(desk.draft.clone());
    state.assistant = AssistantState::loopback(&format!("http://{}", listener.local_addr().unwrap()), "sample");
    let calls = Arc::new(Mutex::new(vec![]));
    let log = calls.clone();
    let fake = Router::new().route(
        "/v1/chat/completions",
        axum::routing::post(move |Json(body): Json<Value>| {
            let response_gate = response_gate.clone();
            async move {
                let messages = body["messages"].as_array().unwrap();
                let payload: Value = serde_json::from_str(messages.last().unwrap()["content"].as_str().unwrap()).unwrap();
                let question = payload["question"].as_str().unwrap();
                log.lock().unwrap().push(body.clone());
                if let Some(gate) = response_gate {
                    gate.notified().await;
                }
                if question == "slow" {
                    tokio::time::sleep(Duration::from_millis(200)).await
                }
                let interrupted_tail = match question {
                    "unfinished-stream" => Some(""),
                    "malformed-stream" => Some("data: {not-json}\n\ndata: [DONE]\n\n"),
                    _ => None,
                };
                if let Some(tail) = interrupted_tail {
                    return (
                        [(header::CONTENT_TYPE, "text/event-stream")],
                        format!(
                            "data: {{\"choices\":[{{\"delta\":{{\"content\":\"partial-reply-marker [1]\"}},\"finish_reason\":null}}]}}\n\n{tail}"
                        ),
                    );
                }
                let answer = match question {
                    "invalid" => "SECRET [2]",
                    "/compare" => "30 days [1] versus 45 days [2]",
                    "/research" => "Receipt established delivery in the second decision [2].",
                    "/draft" => "Please confirm receipt of the revised schedule [1].",
                    "clause" | "Which clause says that?" => "Clause 12 requires written notice [1].",
                    "/chronology" => "12 March, year unknown [1].",
                    "/review" => "Check the inspection condition [1].",
                    "/summarize" => "Lease review and checklist, 24 minutes [1].",
                    "/redact" => "Review the expiry date before release [1].",
                    "/explain" if payload["evidence"].to_string().contains("CAD") => "The report lists CAD 500.00 outstanding [1].",
                    "/explain" => "The review period follows delivery of the report [1].",
                    _ => "30 days [1]",
                };
                let usage =
                    if question == "notice" { "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":91,\"completion_tokens\":4}}\n\n" } else { "" };
                (
                    [(header::CONTENT_TYPE, "text/event-stream")],
                    format!(
                        "data: {{\"choices\":[{{\"delta\":{{\"content\":\"{answer}\"}},\"finish_reason\":\"stop\"}}]}}\n\n{usage}data: [DONE]\n\n"
                    ),
                )
            }
        }),
    );
    tokio::spawn(async move { axum::serve(listener, fake).await.unwrap() });
    (linchpin_app::router::routes_with_chat_pilot(state, true), calls)
}

async fn ask(app: &Router, path: &str, body: &str, status: u16) -> String {
    let req = Request::builder()
        .method(if body.is_empty() { "GET" } else { "POST" })
        .uri(path)
        .header(header::HOST, HOST)
        .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
        .header(header::ORIGIN, format!("https://{HOST}"))
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(body.to_owned()))
        .unwrap();
    let response = app.clone().oneshot(req).await.unwrap();
    assert_eq!(response.status().as_u16(), status, "{path}");
    String::from_utf8(to_bytes(response.into_body(), usize::MAX).await.unwrap().to_vec()).unwrap()
}
fn fields(page: &str, action: &str, question: &str) -> String {
    let value = |name: &str| page.split_once(&format!("name=\"{name}\" value=\"")).unwrap().1.split('"').next().unwrap();
    format!(
        "version=1&source=agreement-v1-p2&thread={}&revision={}&request={}&action={action}&question={question}",
        value("thread"),
        value("revision"),
        value("request")
    )
}
async fn wait(app: &Router, marker: &str) -> String {
    for _ in 0..100 {
        let page = ask(app, PANEL, "", 200).await;
        if page.contains(marker) {
            return page;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("missing {marker}")
}

#[tokio::test]
async fn ordinary_loopback_configuration_does_not_enable_the_pilot() {
    let mut state = make_staff_state_with_plan(assistant::plan_stub_with_chat(true));
    state.assistant = Some(AssistantState::loopback("http://127.0.0.1:1", "sample").unwrap());
    let app = routes(state);
    for path in [HOME, PANEL] {
        let page = ask(&app, path, "", 404).await;
        assert!(!page.contains("Open Assistant"));
    }
    ask(&app, SEND, "action=send", 405).await;
}

#[tokio::test]
async fn two_sends_across_views() {
    let desk = draft::Desk::new(true);
    let (app, calls) = fixture(true, &desk).await;
    let page = ask(&app, PANEL, "", 200).await;
    let shell = ask(&app, HOME, "", 200).await;
    assert!(shell.contains("tool-assistant") && shell.contains("src=\"/app/chat/panel\""));
    assert!(!shell.contains("name=\"question\""));
    assert!(!page.contains("127.0.0.1"));
    let send = fields(&page, "send", "notice");
    ask(&app, SEND, &format!("{send}&history=forged"), 422).await;
    ask(&app, SEND, &send.replace("v1-p2", "v2-p2"), 400).await;
    ask(&app, SEND, &send, 200).await;
    let panel = wait(&app, "Answer ready").await;
    ask(&app, SEND, &send, 200).await;
    ask(&app, SEND, &send.replace("notice", "changed"), 409).await;
    ask(&app, PANEL, &fields(&panel, "keep", "clause"), 200).await;
    assert!(ask(&app, PANEL, "", 200).await.contains(">clause</textarea>"));
    ask(&app, PANEL, &fields(&panel, "send", "clause"), 200).await;
    let done = wait(&app, "2 completed").await;
    assert!(done.contains("No provider token report") && !done.contains("91 input tokens"));
    ask(&app, PANEL, &fields(&panel, "reuse-1", ""), 409).await;
    ask(&app, PANEL, &fields(&done, "reuse-3", ""), 400).await;
    let preserved = ask(&app, PANEL, &fields(&done, "reuse-1", "unsent"), 200).await;
    assert!(preserved.contains(">unsent</textarea>"));
    let reused = ask(&app, PANEL, &fields(&done, "reuse-1", ""), 200).await;
    assert!(reused.contains(">notice</textarea>"));
    ask(&app, HOME, &fields(&panel, "review-1", ""), 409).await;
    ask(&app, HOME, &fields(&done, "review-3", ""), 400).await;
    ask(&app, HOME, &fields(&done, "review-1", "forged"), 400).await;
    let review = ask(&app, HOME, &fields(&done, "review-1", ""), 200).await;
    assert!(review.contains("30 days [1]") && review.contains("Synthetic evidence") && review.contains("readonly"));
    ask(&app, PANEL, &fields(&done, "reset", ""), 200).await;
    ask(&app, SEND, &send, 410).await;
    let log = calls.lock().unwrap();
    assert_eq!(log.len(), 2);
    let messages = log[1]["messages"].as_array().unwrap();
    assert_eq!(messages.iter().map(|v| v["role"].as_str().unwrap()).collect::<Vec<_>>(), ["system", "user", "assistant", "user"]);
    assert!(!messages[0]["content"].as_str().unwrap().contains("Clause 12"));
    let payload: Value = serde_json::from_str(messages[3]["content"].as_str().unwrap()).unwrap();
    assert_eq!(payload["question"], "clause");
    assert!(payload["evidence"][0]["text"].as_str().unwrap().contains("Clause 12"));
}

#[tokio::test]
async fn refusal_and_cancellation() {
    let desk = draft::Desk::new(true);
    let (app, calls) = fixture(false, &desk).await;
    ask(&app, PANEL, "", 403).await;
    assert!(calls.lock().unwrap().is_empty());
    let (app, calls) = fixture(true, &desk).await;
    let page = ask(&app, PANEL, "", 200).await;
    let pending = ask(&app, SEND, &fields(&page, "send", "slow"), 200).await;
    tokio::time::timeout(Duration::from_secs(2), async {
        while calls.lock().unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    ask(&app, SEND, &fields(&pending, "send", "another"), 409).await;
    ask(&app, PANEL, &fields(&pending, "stop", ""), 200).await;
    tokio::time::sleep(Duration::from_millis(250)).await;
    let stopped = wait(&app, "Stopped").await;
    assert!(stopped.contains(">slow</textarea>"));
    ask(&app, SEND, &fields(&stopped, "send", "invalid"), 200).await;
    let invalid = wait(&app, "citation was invalid").await;
    assert!(!invalid.contains("SECRET"));
    assert!(invalid.contains("0 completed"));
}

#[tokio::test]
async fn draft_editor() {
    let desk = draft::Desk::new(true);
    let (app, _) = fixture(true, &desk).await;
    let id = desk.sample().await;
    let page = ask(&app, "/app/draft/open", &format!("id={id}"), 200).await;
    assert!(page.contains("tool-assistant") && page.contains("draft-editor"));
    if let Ok(port) = std::env::var("CHAT_BROWSER_PORT") {
        let listener = tokio::net::TcpListener::bind(format!("127.0.0.1:{port}")).await.unwrap();
        println!("sample {id}");
        axum::serve(listener, app).await.unwrap();
    }
}

#[tokio::test]
async fn session_and_origin_are_required() {
    let desk = draft::Desk::new(true);
    let (app, calls) = fixture(true, &desk).await;
    let page = ask(&app, PANEL, "", 200).await;
    let body = fields(&page, "send", "private-marker");
    let other = "a".repeat(64);
    for (token, origin, expected) in [("", HOST, 401), (SESSION, "wrong.example", 403), (&other, HOST, 410)] {
        let req = Request::builder()
            .method("POST")
            .uri(SEND)
            .header(header::HOST, HOST)
            .header(header::COOKIE, format!("__Host-auth-session={token}"))
            .header(header::ORIGIN, format!("https://{origin}"))
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(body.clone()))
            .unwrap();
        let response = app.clone().oneshot(req).await.unwrap();
        assert_eq!(response.status().as_u16(), expected);
    }
    ask(&app, SEND, &body.replace("version=1", "version=2"), 400).await;
    assert!(calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn selecting_a_sample_replaces_scope_and_authorizes_only_the_visible_excerpts() {
    let desk = draft::Desk::new(true);
    let (app, calls) = fixture(true, &desk).await;
    let mut page = ask(&app, PANEL, "", 200).await;
    ask(&app, SEND, &fields(&page, "send", "/research"), 422).await;
    ask(&app, SEND, &fields(&page, "send", "/compare"), 422).await;
    ask(&app, SEND, &fields(&page, "send", "/unknown"), 400).await;
    ask(&app, SEND, &format!("{}&role=assistant", fields(&page, "send", "prior")), 422).await;
    let scopes = [
        ("versions-v1-v2-p2", "/compare", "45 days"),
        ("draft-v3-s1", "/explain", "inspection report"),
        ("capture-v2-s5", "/chronology", "12 March"),
        ("register-v4-m1", "/review", "Sample Orchard"),
        ("research-v1-s1", "/research", "acknowledged receipt"),
        ("time-v1-e4", "/summarize", "24 minutes"),
        ("finance-v1-r2", "/explain", "CAD 500.00"),
        ("share-v2-note", "/draft", "revised schedule"),
        ("sign-v1-p1", "/redact", "8 October"),
    ];
    let mut previous_sample = "agreement-v1-p2";
    for (i, (id, command, marker)) in scopes.into_iter().enumerate() {
        let select = fields(&page, "new", "").replace("agreement-v1-p2", id);
        let old = fields(&page, "send", "old");
        let old_source = fields(&page, "view-1", "").replace("agreement-v1-p2", previous_sample);
        page = ask(&app, PANEL, &select, 200).await;
        ask(&app, HOME, &old_source, 410).await;
        previous_sample = id;
        assert!(page.contains(marker));
        assert!(!page.contains("30 days [1]"));
        ask(&app, SEND, &old.replace("agreement-v1-p2", id), 410).await;
        let send = fields(&page, "send", command).replace("agreement-v1-p2", id);
        ask(&app, SEND, &send.replace(id, "unapproved"), 400).await;
        ask(&app, SEND, &send, 200).await;
        page = wait(&app, "Answer ready").await;
        let passage = if matches!(command, "/compare" | "/research") { "view-2" } else { "view-1" };
        let source = fields(&page, passage, "").replace("agreement-v1-p2", id);
        let preview = ask(&app, HOME, &source, 200).await;
        assert!(preview.contains(marker) && !preview.contains("name=\"question\""), "{id}");
        let denied = ask(&app, HOME, &source.replace(id, "unapproved"), 400).await;
        assert!(!denied.contains(marker), "{id}");
        ask(&app, HOME, &source.replace(passage, "view-3"), 400).await;
        if command == "/compare" {
            assert!(page.contains("#passage-2"));
            let table = page.split_once("Compare original wording").unwrap().1.split_once("</table>").unwrap().0;
            assert!(table.contains("30 days") && table.contains("45 days"));
        }
        if command == "/draft" {
            assert!(page.contains("Proposal for review"));
        }
        let log = calls.lock().unwrap();
        assert_eq!(log.len(), i + 1);
        let messages = log[i]["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 2);
        assert!(!messages[0]["content"].as_str().unwrap().contains(marker));
        let payload: Value = serde_json::from_str(messages[1]["content"].as_str().unwrap()).unwrap();
        assert!(payload["evidence"].to_string().contains(marker));
        assert_eq!(payload["question"], command);
    }
}

#[tokio::test]
async fn sessions_do_not_share_temporary_conversations() {
    let desk = draft::Desk::new(true);
    let (app, calls) = fixture(true, &desk).await;
    let page = ask(&app, PANEL, "", 200).await;
    let send = fields(&page, "send", "unique-marker");
    ask(&app, SEND, &send, 200).await;
    wait(&app, "Answer ready").await;
    for (token, origin, status) in [("b".repeat(64), format!("https://{HOST}"), 410), (SESSION.into(), "https://other.test".to_string(), 403)] {
        let request = Request::builder()
            .method("POST")
            .uri(SEND)
            .header(header::HOST, HOST)
            .header(header::COOKIE, format!("__Host-auth-session={token}"))
            .header(header::ORIGIN, origin)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(send.clone()))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status().as_u16(), status);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert!(!String::from_utf8_lossy(&body).contains("unique-marker"));
    }
    assert_eq!(calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn feedback_is_temporary_and_bound_to_the_last_answer() {
    let desk = draft::Desk::new(true);
    let (app, calls) = fixture(true, &desk).await;
    let page = ask(&app, PANEL, "", 200).await;
    ask(&app, SEND, &fields(&page, "useful", ""), 400).await;
    ask(&app, SEND, &fields(&page, "send", "notice"), 200).await;
    let answer = wait(&app, "Answer ready").await;
    let feedback = fields(&answer, "citation", "clause");
    let marked = ask(&app, PANEL, &feedback, 200).await;
    assert!(marked.contains("Last answer · Citation needs checking"));
    assert!(marked.contains(">clause</textarea>"));
    ask(&app, SEND, &fields(&marked, "send", "clause"), 200).await;
    let done = wait(&app, "2 completed").await;
    assert!(done.contains("No provider token report") && !done.contains("91 input tokens"));
    assert!(done.contains("Last answer · No feedback yet"));
    ask(&app, SEND, &feedback, 409).await;
    let log = calls.lock().unwrap();
    assert_eq!(log.len(), 2);
    assert!(!log[1].to_string().contains("Citation needs checking"));
}

#[tokio::test]
async fn sample_search_and_usage_do_not_resend() {
    let desk = draft::Desk::new(true);
    let (app, calls) = fixture(true, &desk).await;
    let page = ask(&app, PANEL, "", 200).await;
    let query = fields(&page, "find", "NOTICE");
    let result = ask(&app, PANEL, &query, 200).await;
    assert!(result.contains("Open match [1]") && result.contains("0 of 32 sends reserved"));
    ask(&app, SEND, &query.replace("agreement-v1-p2", "sign-v1-p1"), 400).await;
    ask(&app, SEND, &fields(&page, "find", &"a".repeat(129)), 400).await;
    assert!(calls.lock().unwrap().is_empty());
    let send = fields(&page, "send", "notice");
    ask(&app, SEND, &send, 200).await;
    wait(&app, "Answer ready").await;
    let replay = ask(&app, SEND, &send, 200).await;
    assert!(replay.contains("provider reported 91 input tokens and 4 output tokens"));
    assert_eq!(calls.lock().unwrap()[0]["stream_options"]["include_usage"], true);
    assert!(replay.contains("1 of 32 sends reserved") && replay.contains("11 answer bytes accepted") && replay.contains("Sample searches · 1"));
    assert_eq!(calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn private_copies_require_explicit_action_and_firm_expiry() {
    let desk = draft::Desk::new(true);
    let (app, calls) = fixture(true, &desk).await;
    let start = ask(&app, PANEL, "", 200).await;
    ask(&app, PANEL, &fields(&start, "send", "notice"), 200).await;
    let ready = wait(&app, "Answer ready").await;
    if std::env::var_os("LINCHPIN_CHAT_TEST_COPIES").is_none() {
        assert!(!ready.contains("Save private copy"));
        ask(&app, PANEL, &fields(&ready, "save", ""), 403).await;
        return;
    }
    let list = ask(&app, PANEL, &fields(&ready, "copies", ""), 200).await;
    assert!(list.contains("No private copies."));
    let saved = ask(&app, PANEL, &fields(&list, "save", "draft-only-marker-7"), 200).await;
    assert!(saved.contains("Private copy saved."));
    let cleared = ask(&app, PANEL, &fields(&saved, "reset", ""), 200).await;
    assert!(!cleared.contains("30 days [1]"));
    let view = ask(&app, PANEL, &fields(&cleared, "copies", ""), 200).await;
    assert!(view.contains("30 days [1]") && !view.contains("draft-only-marker-7"));
    let id = view.split_once("value=\"delete-").unwrap().1.split('"').next().unwrap();
    let fresh = ask(&app, PANEL, &fields(&view, &format!("resume-{id}"), ""), 200).await;
    assert!(fresh.contains("Read-only saved transcript") && fresh.contains("0 completed"));
    ask(&app, PANEL, &fields(&view, "send", "stale"), 410).await;
    let next = ask(&app, PANEL, "", 200).await;
    assert!(!next.contains("30 days [1]"));
    let deleted = ask(&app, PANEL, &fields(&next, &format!("delete-{id}"), ""), 200).await;
    assert!(ask(&app, PANEL, &fields(&deleted, "copies", ""), 200).await.contains("No private copies."));
    assert_eq!(calls.lock().unwrap().len(), 1);
}

mod access_tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::sync::Notify;

    struct RevocablePlan {
        granted: AtomicBool,
        revoked_read: Notify,
        with_chat: Arc<dyn PlanExchange>,
        without_chat: Arc<dyn PlanExchange>,
    }

    impl PlanExchange for RevocablePlan {
        fn read(&self, product: PlanProduct, session: Secret) -> Result<PlanSnapshot, PlanBridgeError> {
            if self.granted.load(Ordering::SeqCst) {
                self.with_chat.read(product, session)
            } else {
                self.revoked_read.notify_one();
                self.without_chat.read(product, session)
            }
        }

        fn activate(&self, product: PlanProduct, session: Secret, receipt: &str) -> Result<PlanSnapshot, PlanBridgeError> {
            self.without_chat.activate(product, session, receipt)
        }

        fn admit_activation(&self, product: PlanProduct, session: Secret) -> Result<(), PlanBridgeError> {
            self.without_chat.admit_activation(product, session)
        }
    }

    #[tokio::test]
    async fn revocation_during_generation_blocks_disclosure_and_replay() {
        let desk = draft::Desk::new(true);
        let plan = Arc::new(RevocablePlan {
            granted: AtomicBool::new(true),
            revoked_read: Notify::new(),
            with_chat: assistant::plan_stub_with_chat(true),
            without_chat: assistant::plan_stub_with_chat(false),
        });
        let reply = Arc::new(Notify::new());
        let (app, calls) = fixture_with_plan(plan.clone(), &desk, Some(reply.clone())).await;

        let page = ask(&app, PANEL, "", 200).await;
        let request = fields(&page, "send", "revoked-question-marker");
        ask(&app, PANEL, &request, 200).await;
        tokio::time::timeout(Duration::from_secs(5), async {
            while calls.lock().unwrap().is_empty() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("provider received the authorized question");

        plan.granted.store(false, Ordering::SeqCst);
        reply.notify_one();
        // No HTTP request intervenes, so a revoked read here must come from dispatch.
        tokio::time::timeout(Duration::from_secs(5), plan.revoked_read.notified()).await.expect("completion rechecked the Chat grant");

        let source = fields(&page, "view-1", "");
        let denied_source = ask(&app, HOME, &source, 403).await;
        assert!(!denied_source.contains("Clause 12") && !denied_source.contains("revoked-question-marker"));
        let denied_replay = ask(&app, PANEL, &request, 403).await;
        assert!(!denied_replay.contains("revoked-question-marker") && !denied_replay.contains("30 days [1]"));
        let denied = ask(&app, PANEL, "", 403).await;
        assert!(!denied.contains("revoked-question-marker") && !denied.contains("30 days [1]"));
        plan.granted.store(true, Ordering::SeqCst);

        let renewed = ask(&app, PANEL, "", 200).await;
        assert!(!renewed.contains("revoked-question-marker") && !renewed.contains("30 days [1]"));
        let replay = ask(&app, PANEL, &request, 410).await;
        assert!(!replay.contains("revoked-question-marker") && !replay.contains("30 days [1]"));
        let stale_source = ask(&app, HOME, &source, 410).await;
        assert!(!stale_source.contains("Clause 12"));
        assert_eq!(calls.lock().unwrap().len(), 1);
    }
}

#[tokio::test]
async fn opening_a_source_respects_scope_and_leaves_the_composer_alone() {
    let desk = draft::Desk::new(true);
    let (app, calls) = fixture(true, &desk).await;
    let panel = ask(&app, PANEL, "", 200).await;
    let view = fields(&panel, "view-1", "");
    ask(&app, PANEL, &fields(&panel, "keep", "unsent"), 200).await;
    let page = ask(&app, HOME, &view, 200).await;
    assert!(page.contains("<h1>Agreement v1 · Page 2</h1>") && page.contains("Clause 12"));
    assert!(!page.contains("unsent") && !page.contains("name=\"question\""));
    assert!(ask(&app, PANEL, "", 200).await.contains(">unsent</textarea>"));
    ask(&app, HOME, &view.replace("view-1", "view-2"), 400).await;
    ask(&app, HOME, &view.replace("agreement-v1-p2", "sign-v1-p1"), 400).await;
    ask(&app, PANEL, &fields(&panel, "reset", ""), 200).await;
    ask(&app, HOME, &view, 410).await;
    assert!(calls.lock().unwrap().is_empty());
}

#[derive(Default)]
struct StaffIdentity {
    second_actor: std::sync::atomic::AtomicBool,
    observe_exchange: std::sync::atomic::AtomicBool,
    observed_exchange: tokio::sync::Notify,
}

impl Exchange for StaffIdentity {
    fn exchange(&self, _: Secret) -> AuthResult<()> {
        Ok(())
    }

    fn exchange_identity(&self, _: Secret) -> AuthResult<(String, bool)> {
        use std::sync::atomic::Ordering;
        let id = if self.second_actor.load(Ordering::SeqCst) { "112233445566778899aabbccddeeff00" } else { ADMIN_ID };
        if self.observe_exchange.swap(false, Ordering::SeqCst) {
            self.observed_exchange.notify_one();
        }
        Ok((id.to_owned(), false))
    }
}

#[tokio::test]
async fn switching_actor_on_the_same_session_invalidates_old_thread_and_sources() {
    use std::sync::atomic::Ordering;
    let desk = draft::Desk::new(true);
    let identity = Arc::new(StaffIdentity::default());
    let mut state = make_staff_state_with_plan(assistant::plan_stub_with_chat(true));
    state.bridge = identity.clone();
    let (app, calls) = fixture_with_state(state, &desk, None).await;
    let panel = ask(&app, PANEL, "", 200).await;
    let send = fields(&panel, "send", "first-actor-private-question");
    ask(&app, PANEL, &send, 200).await;
    let done = wait(&app, "Answer ready").await;
    let current_source = fields(&done, "view-1", "");
    assert!(ask(&app, HOME, &current_source, 200).await.contains("Clause 12"));

    for override_field in ["destination", "model", "provider", "route"] {
        let replay = format!("{send}&{override_field}=unapproved");
        let denied = ask(&app, PANEL, &replay, 422).await;
        assert!(!denied.contains("first-actor-private-question") && !denied.contains("30 days [1]"));
    }
    let stale = ask(&app, HOME, &fields(&panel, "view-1", ""), 409).await;
    assert!(!stale.contains("Clause 12"));

    identity.second_actor.store(true, Ordering::SeqCst);
    let other_source = ask(&app, HOME, &current_source, 410).await;
    assert!(!other_source.contains("Clause 12"));
    identity.second_actor.store(false, Ordering::SeqCst);
    let prior_source = ask(&app, HOME, &current_source, 410).await;
    assert!(!prior_source.contains("Clause 12"));

    identity.second_actor.store(true, Ordering::SeqCst);
    let other = ask(&app, PANEL, "", 200).await;
    assert!(!other.contains("first-actor-private-question") && !other.contains("30 days [1]"));
    let replay = ask(&app, PANEL, &send, 410).await;
    assert!(!replay.contains("first-actor-private-question") && !replay.contains("30 days [1]"));
    let source = ask(&app, HOME, &current_source, 410).await;
    assert!(!source.contains("Clause 12"));

    identity.second_actor.store(false, Ordering::SeqCst);
    let revived = ask(&app, PANEL, "", 200).await;
    assert!(!revived.contains("first-actor-private-question") && !revived.contains("30 days [1]"));
    assert_eq!(calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_late_reply_for_a_replaced_actor_preserves_the_current_actors_composer() {
    use std::sync::atomic::Ordering;
    use tokio::sync::Notify;

    let desk = draft::Desk::new(true);
    let identity = Arc::new(StaffIdentity::default());
    let mut state = make_staff_state_with_plan(assistant::plan_stub_with_chat(true));
    state.bridge = identity.clone();
    let reply = Arc::new(Notify::new());
    let (app, calls) = fixture_with_state(state, &desk, Some(reply.clone())).await;

    let first = ask(&app, PANEL, "", 200).await;
    ask(&app, PANEL, &fields(&first, "send", "expired-actor-question-marker"), 200).await;
    tokio::time::timeout(Duration::from_secs(5), async {
        while calls.lock().unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("provider received the first actor's question");

    identity.second_actor.store(true, Ordering::SeqCst);
    let current = ask(&app, PANEL, "", 200).await;
    ask(&app, PANEL, &fields(&current, "keep", "current-actor-draft-marker"), 200).await;
    identity.observe_exchange.store(true, Ordering::SeqCst);
    reply.notify_one();
    // The worker performs its final identity exchange before discarding the late reply.
    tokio::time::timeout(Duration::from_secs(5), identity.observed_exchange.notified()).await.expect("worker observed the switched actor");
    let current_source = ask(&app, HOME, &fields(&current, "view-1", ""), 200).await;
    assert!(current_source.contains("Clause 12"));
    let retained = ask(&app, PANEL, "", 200).await;
    assert!(retained.contains("current-actor-draft-marker"));
    assert!(!retained.contains("expired-actor-question-marker") && !retained.contains("30 days [1]"));
    assert_eq!(calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn interrupted_streams_never_enter_a_follow_up() {
    let desk = draft::Desk::new(true);
    let (app, calls) = fixture(true, &desk).await;
    let mut page = ask(&app, PANEL, "", 200).await;

    for question in ["unfinished-stream", "malformed-stream"] {
        let request = fields(&page, "send", question);
        ask(&app, SEND, &request, 200).await;
        page = wait(&app, "The model could not complete the request.").await;
        assert!(page.contains("0 completed"));
        assert!(!page.contains("partial-reply-marker"));
        let replay = ask(&app, SEND, &request, 200).await;
        assert!(replay.contains("The model could not complete the request."));
        assert!(!replay.contains("partial-reply-marker"));
    }

    let follow_up = fields(&page, "send", "after-stream-failure");
    ask(&app, SEND, &follow_up, 200).await;
    let answer = wait(&app, "Answer ready").await;
    assert!(answer.contains("1 completed"));
    assert!(!answer.contains("partial-reply-marker"));

    let log = calls.lock().unwrap();
    assert_eq!(log.len(), 3);
    let messages = log[2]["messages"].as_array().unwrap();
    assert_eq!(messages.iter().map(|m| m["role"].as_str().unwrap()).collect::<Vec<_>>(), ["system", "user"]);
    let outbound = log[2].to_string();
    for marker in ["partial-reply-marker", "unfinished-stream", "malformed-stream"] {
        assert!(!outbound.contains(marker));
    }
}

#[tokio::test]
async fn concurrent_identical_sends_dispatch_once() {
    let desk = draft::Desk::new(true);
    let reply = Arc::new(tokio::sync::Notify::new());
    let (app, calls) = fixture_with_plan(assistant::plan_stub_with_chat(true), &desk, Some(reply.clone())).await;
    let page = ask(&app, PANEL, "", 200).await;
    let request = fields(&page, "send", "concurrent-request-marker");

    let (first, duplicate) = tokio::join!(ask(&app, SEND, &request, 200), ask(&app, PANEL, &request, 200));
    for response in [first, duplicate] {
        assert!(response.contains("1 of 32 sends reserved"));
        assert!(response.contains("0 completed"));
    }

    reply.notify_one();
    let done = wait(&app, "Answer ready").await;
    assert!(done.contains("1 completed"));
    let replay = ask(&app, SEND, &request, 200).await;
    assert!(replay.contains("1 completed"));
    assert!(replay.contains("1 of 32 sends reserved"));
    assert_eq!(calls.lock().unwrap().len(), 1);
}
