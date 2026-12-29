use super::*;
use axum::{Json, Router, body::to_bytes};
use linchpin_app::assistant::AssistantState;
use serde_json::Value;
use std::{sync::Mutex, time::Duration};
const HOME: &str = "/app/chat";
const PANEL: &str = "/app/chat/panel";
const SEND: &str = "/app/assistant/api/v1/chat";

async fn fixture(grant: bool, desk: &draft::Desk) -> (Router, Arc<Mutex<Vec<Value>>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut state = make_staff_state();
    state.draft = Some(desk.draft.clone());
    state.assistant = AssistantState::loopback(&format!("http://{}", listener.local_addr().unwrap()), "sample");
    state.plan = Some(assistant::plan_stub_with_chat(grant));
    let calls = Arc::new(Mutex::new(vec![]));
    let log = calls.clone();
    let fake = Router::new().route(
        "/v1/chat/completions",
        axum::routing::post(move |Json(body): Json<Value>| async move {
            let messages = body["messages"].as_array().unwrap();
            let question = messages.last().unwrap()["content"].as_str().unwrap();
            log.lock().unwrap().push(body.clone());
            if question == "slow" {
                tokio::time::sleep(Duration::from_millis(200)).await
            }
            let answer = if question == "invalid" { "SECRET [2]" } else { "30 days [1]" };
            (
                [(header::CONTENT_TYPE, "text/event-stream")],
                format!("data: {{\"choices\":[{{\"delta\":{{\"content\":\"{answer}\"}}}}]}}\n\ndata: [DONE]\n\n"),
            )
        }),
    );
    tokio::spawn(async move { axum::serve(listener, fake).await.unwrap() });
    (routes(state), calls)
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
async fn two_sends_across_views() {
    let desk = draft::Desk::new(true);
    let (app, calls) = fixture(true, &desk).await;
    let page = ask(&app, HOME, "", 200).await;
    assert!(!page.contains("127.0.0.1"));
    let send = fields(&page, "send", "notice");
    ask(&app, SEND, &format!("{send}&history=forged"), 422).await;
    ask(&app, SEND, &send.replace("v1-p2", "v2-p2"), 400).await;
    ask(&app, SEND, &send, 200).await;
    let panel = wait(&app, "Answer ready").await;
    ask(&app, SEND, &send, 200).await;
    ask(&app, SEND, &send.replace("notice", "changed"), 409).await;
    ask(&app, PANEL, &fields(&panel, "keep", "clause"), 200).await;
    assert!(ask(&app, HOME, "", 200).await.contains(">clause</textarea>"));
    ask(&app, PANEL, &fields(&panel, "send", "clause"), 200).await;
    let done = wait(&app, "2 completed").await;
    ask(&app, HOME, &fields(&done, "reset", ""), 200).await;
    ask(&app, SEND, &send, 410).await;
    let log = calls.lock().unwrap();
    assert_eq!(log.len(), 2);
    let messages = log[1]["messages"].as_array().unwrap();
    assert_eq!(messages.iter().map(|v| v["role"].as_str().unwrap()).collect::<Vec<_>>(), ["system", "user", "assistant", "user"]);
    assert!(messages[0]["content"].as_str().unwrap().contains("Agreement v1, page 2"));
    assert_eq!(messages[3]["content"], "clause");
}

#[tokio::test]
async fn refusal_and_cancellation() {
    let desk = draft::Desk::new(true);
    let (app, calls) = fixture(false, &desk).await;
    ask(&app, HOME, "", 403).await;
    assert!(calls.lock().unwrap().is_empty());
    let (app, calls) = fixture(true, &desk).await;
    let page = ask(&app, HOME, "", 200).await;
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
    let page = ask(&app, HOME, "", 200).await;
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
