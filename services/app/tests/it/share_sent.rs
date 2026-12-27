//! The Sent page. All fixtures are synthetic.
use super::{HOST, ORIGIN, SESSION, SHARE_ID, send, share_state};
use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use linchpin_app::share::{ForwardError, Method, Reply};

const SENT: &str = "/app/share/sent";

fn listing() -> Result<Reply, ForwardError> {
    let body = format!(
        r#"{{"shares":[{{"share_id":"{SHARE_ID}","created_at":"2026-12-17T10:00:00Z","expires_at":"2026-12-24T10:00:00Z","read_once":true,"has_password":true,"total_size":2500000,"state":"claimed","opens":[{{"at":"2026-12-17T11:30:00Z","ip":"203.0.113.9","completed":true}}]}}],"omitted":2}}"#
    );
    Ok(Reply { status: 200, body: body.into_bytes() })
}

fn call(method: &str, path: &str, origin: Option<&str>) -> Request<Body> {
    let mut request =
        Request::builder().method(method).uri(path).header(header::HOST, HOST).header(header::COOKIE, format!("__Host-auth-session={SESSION}"));
    if let Some(origin) = origin {
        request = request.header(header::ORIGIN, origin);
    }
    request.body(Body::empty()).unwrap()
}

#[tokio::test]
async fn sent_shows_dates_size_state_and_opens_without_the_address() {
    let (state, up) = share_state(None, listing(), true);
    let (status, body) = send(state, call("GET", SENT, None)).await;
    assert_eq!(status, StatusCode::OK);
    for text in [
        "2026-12-17 10:00 UTC",
        "2.5 MB",
        "Opened by the recipient",
        "Expires <time datetime=\"2026-12-24T10:00:00Z\"",
        "Opened <time datetime=\"2026-12-17T11:30:00Z\" data-local>2026-12-17 11:30 UTC</time> · completed",
        "2 older shares not shown.",
    ] {
        assert!(body.contains(text), "missing {text}");
    }
    assert!(!body.contains("203.0.113.9") && !body.contains(&format!(">{SHARE_ID}<")));
    assert!(body.contains("<a href=\"/app/share/sent\" aria-current=\"page\">Sent</a>"));
    let calls = up.calls.lock().unwrap();
    assert!(calls.len() == 1 && matches!(calls[0].0, Method::Get) && calls[0].1 == "/staff/v1/shares");
}

#[tokio::test]
async fn sent_names_its_empty_and_failed_states() {
    let (state, _) = share_state(None, Ok(Reply { status: 200, body: br#"{"shares":[]}"#.to_vec() }), true);
    assert!(send(state, call("GET", SENT, None)).await.1.contains("No sent shares yet."));
    for answer in [Err(ForwardError::NotSent), Ok(Reply { status: 200, body: b"{\"private\":1}".to_vec() })] {
        let (state, _) = share_state(None, answer, true);
        let (status, body) = send(state, call("GET", SENT, None)).await;
        assert!(status.is_server_error() && body.contains("role=\"alert\"") && !body.contains("private") && !body.contains("No sent shares"));
    }
    // A person who has not published yet has no sender in Share.
    let (state, _) = share_state(None, Ok(Reply { status: 404, body: br#"{"error":"not_available"}"#.to_vec() }), true);
    let (status, body) = send(state, call("GET", SENT, None)).await;
    assert!(status == StatusCode::OK && body.contains("No sent shares yet.") && !body.contains("role=\"alert\""));
    let (state, _) = share_state(None, Ok(Reply { status: 404, body: vec![] }), true);
    let (status, body) = send(state, call("GET", SENT, None)).await;
    assert!(status == StatusCode::NOT_FOUND && !body.contains("No sent shares"));
    let (state, _) = share_state(None, listing(), false);
    assert_eq!(send(state, call("GET", SENT, None)).await.0, StatusCode::NOT_FOUND);
    let (state, _) = share_state(None, listing(), true);
    let signed_out = Request::builder().uri(SENT).header(header::HOST, HOST).body(Body::empty()).unwrap();
    assert_eq!(send(state, signed_out).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn delete_asks_first_and_then_needs_this_origin() {
    let path = format!("{SENT}/{SHARE_ID}/delete");
    let (state, up) = share_state(None, listing(), true);
    let (status, body) = send(state, call("GET", &path, None)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("The link will stop working.") && body.contains(&format!("action=\"{path}\"")));
    assert!(up.calls.lock().unwrap().iter().all(|call| matches!(call.0, Method::Get)), "the question must not delete");

    for origin in [None, Some("https://other.example")] {
        let (state, up) = share_state(None, Ok(Reply { status: 204, body: vec![] }), true);
        assert_eq!(send(state, call("POST", &path, origin)).await.0, StatusCode::FORBIDDEN);
        assert!(up.calls.lock().unwrap().is_empty());
    }

    let (state, up) = share_state(None, Ok(Reply { status: 204, body: vec![] }), true);
    assert_eq!(send(state, call("POST", &path, Some(ORIGIN))).await.0, StatusCode::SEE_OTHER);
    let calls = up.calls.lock().unwrap();
    assert!(matches!(calls[0].0, Method::Delete) && calls[0].1 == format!("/staff/v1/shares/{SHARE_ID}"));
}

#[tokio::test]
async fn an_unconfirmed_or_unknown_delete_says_so() {
    let path = format!("{SENT}/{SHARE_ID}/delete");
    let (state, _) = share_state(None, Err(ForwardError::Unknown), true);
    let (status, body) = send(state, call("POST", &path, Some(ORIGIN))).await;
    assert_eq!(status, StatusCode::GATEWAY_TIMEOUT);
    assert!(body.contains("The delete was not confirmed."));

    let (state, _) = share_state(None, Ok(Reply { status: 200, body: br#"{"shares":[]}"#.to_vec() }), true);
    assert_eq!(send(state, call("GET", &path, None)).await.0, StatusCode::NOT_FOUND);
}
