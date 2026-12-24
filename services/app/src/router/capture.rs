use super::{AppState, NOSNIFF, Shell, exact_origin, gate, identity, navigation, page, session_tag};
use axum::{
    Form, Router,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
    routing::get,
};

pub(super) fn routes(state: AppState) -> Router<AppState> {
    let api = crate::capture::api().route_layer(axum::middleware::from_fn_with_state(state, authorize));
    Router::new()
        .route("/app/capture", get(frame))
        .route("/app/settings/recordings", axum::routing::post(save_retention).layer(axum::extract::DefaultBodyLimit::max(1024)))
        .route("/app/capture/recorder.js", get(recorder_script))
        .route("/app/capture/tool.js", get(tool_script))
        .nest("/app/capture/api", api)
}

async fn frame(State(s): State<AppState>, headers: HeaderMap) -> Response {
    let (token, _) = match gate(&s, &headers).await {
        Ok(identity) => identity,
        Err(r) => return *r,
    };
    let shell = Shell::read(&s).await.signed_in(&token);
    let main = match &s.capture {
        None => "<h1>Capture</h1><p>Capture is not available yet.</p>",
        Some(_) if BROWSER_RECORDING => include_str!("../../assets/capture-workspace.html"),
        Some(_) => {
            "<h1>Capture</h1><p>Recording in the browser is not available yet.</p>\
             <p>Settings controls how long your audio is kept. <a href=\"/app/settings\">Open Settings</a></p>"
        }
    };
    navigation(page(StatusCode::OK, "Capture", "capture", &shell, main), &headers, &session_tag(&token))
}

pub(super) const BROWSER_RECORDING: bool = cfg!(feature = "capture-webm-trial");

const RETENTION: [(i64, &str); 4] = [(0, "Forever"), (30, "30 days"), (90, "90 days"), (365, "1 year")];

/// The person's own recording setting, for `/app/settings`. Empty when Capture is not set up.
pub(super) async fn settings_section(s: &AppState, user_id: String) -> String {
    let Some(capture) = s.capture.clone() else { return String::new() };
    let days = tokio::task::spawn_blocking(move || capture.session(&user_id)?.retention_days()).await;
    let Ok(Ok(days)) = days else {
        return "<h2>My recordings</h2><p role=\"alert\">Your recording setting is unavailable. Try again later.</p>".to_owned();
    };
    // A value set through the API may not be one of the choices; keep it visible.
    let other = if RETENTION.iter().any(|(choice, _)| *choice == days) {
        String::new()
    } else {
        format!("<option value=\"{days}\" selected>{days} days</option>")
    };
    let choices: String = RETENTION
        .iter()
        .map(|(choice, label)| format!("<option value=\"{choice}\"{}>{label}</option>", if *choice == days { " selected" } else { "" }))
        .collect();
    format!(
        "<h2 id=\"recordings\">My recordings</h2><form method=\"post\" action=\"/app/settings/recordings\" data-guard>\
         <p><label for=\"capture-retention\">Keep audio for</label><br><select id=\"capture-retention\" name=\"days\" aria-describedby=\"capture-retention-help\">{other}{choices}</select></p>\
         <p id=\"capture-retention-help\">This applies only to your recordings. A shorter time deletes older audio when you save. Transcripts stay.</p>\
         <p><button type=\"submit\">Save</button></p></form>"
    )
}

#[derive(serde::Deserialize)]
struct RetentionForm {
    days: i64,
}

async fn save_retention(State(s): State<AppState>, headers: HeaderMap, Form(form): Form<RetentionForm>) -> Response {
    let (_, user_id, _) = match identity(&s, &headers).await {
        Ok(identity) => identity,
        Err(r) => return *r,
    };
    if !exact_origin(&headers, &s.expected_hostname) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(capture) = s.capture.clone() else { return StatusCode::NOT_FOUND.into_response() };
    if form.days < 0 {
        return StatusCode::BAD_REQUEST.into_response();
    }
    match tokio::task::spawn_blocking(move || capture.session(&user_id)?.set_retention_days(form.days)).await {
        Ok(Ok(())) => Redirect::to("/app/settings#recordings").into_response(),
        _ => page(
            StatusCode::SERVICE_UNAVAILABLE,
            "Settings",
            "settings",
            &Shell::read(&s).await,
            "<h1>Settings</h1><p role=\"alert\">The change was not confirmed. <a href=\"/app/settings\">Check the setting</a> before you try again.</p>",
        ),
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

async fn recorder_script() -> Response {
    script(include_str!("../../assets/capture-recorder.js"))
}

async fn tool_script() -> Response {
    script(include_str!("../../assets/capture-tool.js"))
}
