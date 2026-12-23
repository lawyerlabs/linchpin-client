use super::*;
use axum::{Router, body::to_bytes, http::Method};
use linchpin_app::{capture::Capture, config::CaptureConfig};

struct StaffIdentities;

impl Exchange for StaffIdentities {
    fn exchange(&self, _token: Secret) -> AuthResult<()> {
        Ok(())
    }

    fn exchange_identity(&self, token: Secret) -> AuthResult<(String, bool)> {
        Ok((if token.expose() == SESSION { "first" } else { "second" }.into(), false))
    }
}

async fn request(app: &Router, method: Method, path: &str, token: Option<&str>, origin: Option<&str>) -> axum::response::Response {
    let mut request = Request::builder().method(method).uri(path).header(header::HOST, HOST);
    if let Some(token) = token {
        request = request.header(header::COOKIE, format!("__Host-auth-session={token}"));
    }
    if let Some(origin) = origin {
        request = request.header(header::ORIGIN, origin);
    }
    app.clone().oneshot(request.body(Body::empty()).unwrap()).await.unwrap()
}

const SESSIONS: &str = "/app/capture/api/sessions";

#[tokio::test]
async fn configured_capture_shares_the_tools_panel_without_replacing_home() {
    let mut state = make_staff_state();
    let disabled = app_page(&routes(state.clone()), "/app/").await;
    assert!(!disabled.contains("Record a meeting"));

    let dir = tempfile::tempdir().unwrap();
    for file in ["config.json", "tokenizer.json", "model.safetensors"] {
        std::fs::File::create(dir.path().join(file)).unwrap();
    }
    state.capture = Some(Capture::open(CaptureConfig { data_dir: dir.path().join("data"), model_dir: dir.path().into() }).unwrap());
    let app = routes(state);
    let home = app_page(&app, "/app/").await;
    let (workspace, tools) = home.split_once("aria-label=\"Tools\"").unwrap();
    assert!(workspace.contains("What do you want to do?"));
    assert!(tools.contains("Ask Assistant") && tools.contains("Record a meeting") && tools.contains("<summary>Capture</summary>"));
    assert!(tools.contains("Recording in the browser is not available yet."));
    assert!(tools.contains("data-panel-id=\"capture\"") && tools.contains("data-panel-tab=\"tools-capture-tab\""));
    assert!(!home.contains("tools-view-1-tab"));
    assert!(!home.contains("capture-retention.js"));

    let capture = app_page(&app, "/app/capture").await;
    let (workspace, tools) = capture.split_once("aria-label=\"Tools\"").unwrap();
    assert!(workspace.contains("<h1>Capture</h1>") && !workspace.contains("id=\"capture-retention\""));
    assert!(tools.contains("id=\"capture-retention\""));
    assert!(tools.contains("data-panel-id=\"capture\"") && tools.contains("data-panel-tab=\"tools-capture-tab\""));
    assert!(!capture.contains("tools-view-1-tab"));
}

async fn app_page(app: &Router, path: &str) -> String {
    let response = request(app, Method::GET, path, Some(SESSION), None).await;
    assert_eq!(response.status(), StatusCode::OK);
    String::from_utf8(to_bytes(response.into_body(), 128 * 1024).await.unwrap().to_vec()).unwrap()
}

#[tokio::test]
async fn capture_mount_enforces_session_origin_and_staff_ownership() {
    let mut state = make_staff_state();
    let disabled = routes(state.clone());
    assert_eq!(request(&disabled, Method::GET, SESSIONS, Some(SESSION), None).await.status(), StatusCode::NOT_FOUND);
    let page = request(&disabled, Method::GET, "/app/capture", Some(SESSION), None).await;
    let page = to_bytes(page.into_body(), 128 * 1024).await.unwrap();
    assert!(std::str::from_utf8(&page).unwrap().contains("Capture is not available yet."));

    let dir = tempfile::tempdir().unwrap();
    for file in ["config.json", "tokenizer.json", "model.safetensors"] {
        std::fs::File::create(dir.path().join(file)).unwrap();
    }
    // Model loading happens on transcription. These requests exercise the actual app wiring.
    state.capture = Some(Capture::open(CaptureConfig { data_dir: dir.path().join("data"), model_dir: dir.path().into() }).unwrap());
    state.bridge = Arc::new(StaffIdentities);
    let app = routes(state);
    assert_eq!(request(&app, Method::GET, SESSIONS, None, None).await.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(request(&app, Method::POST, SESSIONS, Some(SESSION), None).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(request(&app, Method::POST, SESSIONS, Some(SESSION), Some("https://other.example")).await.status(), StatusCode::FORBIDDEN);

    let origin = format!("https://{HOST}");
    let created = request(&app, Method::POST, SESSIONS, Some(SESSION), Some(&origin)).await;
    assert_eq!(created.status(), StatusCode::CREATED);
    assert_eq!(created.headers()[header::CACHE_CONTROL], "no-store");
    let body: serde_json::Value = serde_json::from_slice(&to_bytes(created.into_body(), 4096).await.unwrap()).unwrap();
    let consent = format!("{SESSIONS}/{}/consent", body["id"].as_str().unwrap());
    let other = "a".repeat(64);
    assert_eq!(request(&app, Method::POST, &consent, Some(&other), Some(&origin)).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(request(&app, Method::POST, &consent, Some(SESSION), Some(&origin)).await.status(), StatusCode::OK);
    let list = request(&app, Method::GET, SESSIONS, Some(&other), None).await;
    assert_eq!(list.status(), StatusCode::OK);
    assert_eq!(to_bytes(list.into_body(), 4096).await.unwrap(), "[]");
    let retention = "/app/capture/api/settings/retention";
    let update = Request::builder()
        .method(Method::PUT)
        .uri(retention)
        .header(header::HOST, HOST)
        .header(header::ORIGIN, &origin)
        .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"retention_days":30}"#))
        .unwrap();
    assert_eq!(app.clone().oneshot(update).await.unwrap().status(), StatusCode::OK);
    for (token, expected) in [(SESSION, 30), (other.as_str(), 90)] {
        let response = request(&app, Method::GET, retention, Some(token), None).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body: serde_json::Value = serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["retention_days"], expected);
    }
}
