use super::{AppState, NOSNIFF, Shell, exact_origin, gate, identity, navigation, page, read_firm_name, session_tag};
use axum::{
    Router,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};

pub(super) fn routes(state: AppState) -> Router<AppState> {
    let api = crate::capture::api().route_layer(axum::middleware::from_fn_with_state(state, authorize));
    Router::new().route("/app/capture", get(frame)).route("/app/capture/retention.js", get(retention_script)).nest("/app/capture/api", api)
}

async fn frame(State(s): State<AppState>, headers: HeaderMap) -> Response {
    let (token, _) = match gate(&s, &headers).await {
        Ok(identity) => identity,
        Err(r) => return *r,
    };
    let shell = Shell { firm: read_firm_name(&s).await };
    let main = if s.capture.is_some() {
        include_str!("../../assets/capture-retention.html")
    } else {
        "<h1>Capture</h1><p>Capture is not available yet.</p>"
    };
    navigation(page(StatusCode::OK, "Capture", "capture", &shell, main), &headers, &session_tag(&token))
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

async fn retention_script() -> Response {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-cache"), (NOSNIFF, "nosniff")],
        include_str!("../../assets/capture-retention.js"),
    )
        .into_response()
}
