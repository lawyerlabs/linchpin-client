use super::{AppState, NOSNIFF, Shell, exact_origin, gate, identity, navigation, page, product_grid, read_firm_name, session_tag};
use axum::{
    Router,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};

pub(super) fn routes(state: AppState) -> Router<AppState> {
    let api = crate::capture::api().route_layer(axum::middleware::from_fn_with_state(state, authorize));
    Router::new()
        .route("/app/capture", get(frame))
        .route("/app/capture/retention.js", get(retention_script))
        .route("/app/capture/recorder.js", get(recorder_script))
        .route("/app/capture/tool.js", get(tool_script))
        .nest("/app/capture/api", api)
}

async fn frame(State(s): State<AppState>, headers: HeaderMap) -> Response {
    let (token, _) = match gate(&s, &headers).await {
        Ok(identity) => identity,
        Err(r) => return *r,
    };
    let shell = Shell { firm: read_firm_name(&s).await };
    let main = if s.capture.is_some() {
        product_grid("Go to", "<h1>Capture</h1><p>Manage audio retention in the Capture tool.</p>", &shell.firm, Some(Tool::Workspace))
    } else {
        "<h1>Capture</h1><p>Capture is not available yet.</p>".into()
    };
    navigation(page(StatusCode::OK, "Capture", "capture", &shell, &main), &headers, &session_tag(&token))
}

pub(super) enum Tool {
    Shortcut,
    Workspace,
}

impl Tool {
    pub(super) fn render(self) -> (&'static str, &'static str, &'static str) {
        let action = "<button type=\"button\" data-panel-tab=\"tools-capture-tab\" hidden>Record a meeting</button>";
        match self {
            Self::Shortcut if cfg!(feature = "capture-webm-trial") => (
                action,
                concat!(
                    r#"<details data-product-tab data-panel-id="capture"><summary>Capture</summary>"#,
                    include_str!("../../assets/capture-tool.html"),
                    r#"<p><a href="/app/capture">Manage audio retention</a></p></details>"#
                ),
                "",
            ),
            Self::Shortcut => (
                action,
                "<details data-product-tab data-panel-id=\"capture\"><summary>Capture</summary>\
                 <p>Recording in the browser is not available yet.</p>\
                 <p><a href=\"/app/capture\">Manage audio retention</a></p></details>",
                "",
            ),
            Self::Workspace if cfg!(feature = "capture-webm-trial") => (
                action,
                concat!(
                    r#"<details open data-product-tab data-panel-id="capture"><summary>Capture</summary>"#,
                    include_str!("../../assets/capture-tool.html"),
                    include_str!("../../assets/capture-retention.html"),
                    "</details>"
                ),
                " data-panel-open",
            ),
            Self::Workspace => (
                action,
                concat!(
                    r#"<details open data-product-tab data-panel-id="capture"><summary>Capture</summary>"#,
                    include_str!("../../assets/capture-retention.html"),
                    "</details>"
                ),
                " data-panel-open",
            ),
        }
    }
}

async fn authorize(State(s): State<AppState>, mut request: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let Some(capture) = s.capture.clone() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let (_, user_id, _) = match identity(&s, request.headers()).await {
        Ok(identity) => identity,
        Err(r) => return *r,
    };
    if !matches!(*request.method(), axum::http::Method::GET | axum::http::Method::HEAD) && !exact_origin(request.headers(), &s.expected_hostname) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Ok(Ok(session)) = tokio::task::spawn_blocking(move || capture.session(&user_id)).await else {
        return (StatusCode::SERVICE_UNAVAILABLE, "Capture storage unavailable").into_response();
    };
    request.extensions_mut().insert(session);
    let mut response = next.run(request).await;
    response.headers_mut().insert(header::CACHE_CONTROL, axum::http::HeaderValue::from_static("no-store"));
    response
}

fn script(body: &'static str) -> Response {
    ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-cache"), (NOSNIFF, "nosniff")], body).into_response()
}

async fn retention_script() -> Response {
    script(include_str!("../../assets/capture-retention.js"))
}

async fn recorder_script() -> Response {
    script(include_str!("../../assets/capture-recorder.js"))
}

async fn tool_script() -> Response {
    script(include_str!("../../assets/capture-tool.js"))
}
