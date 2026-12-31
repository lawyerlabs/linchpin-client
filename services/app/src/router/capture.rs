use super::ui::{Button, Message, field};
use super::{AppState, NOSNIFF, Shell, admin_gate, exact_origin, html_escape, identity, navigation, page, session_tag};
use axum::{
    Form, Router,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};

pub(super) fn routes(state: AppState) -> Router<AppState> {
    let api = crate::capture::api().route_layer(axum::middleware::from_fn_with_state(state, authorize));
    Router::new()
        .route("/app/capture", get(frame))
        .route(RETENTION_PAGE, get(retention).post(save_retention).layer(axum::extract::DefaultBodyLimit::max(1024)))
        .route("/app/capture/recorder.js", get(recorder_script))
        .route("/app/capture/tool.js", get(tool_script))
        .route("/app/capture/notice", get(notice))
        .route("/app/admin/recording", get(admin_recording).post(save_notice).layer(axum::extract::DefaultBodyLimit::max(16 * 1024)))
        .route("/app/admin/recording/retry", post(retry_model))
        .nest("/app/capture/api", api)
}

async fn firm_notice(s: &AppState) -> Result<Option<String>, ()> {
    let Some(store) = s.firm_settings.clone() else { return Ok(None) };
    let settings = tokio::task::spawn_blocking(move || store.read()).await;
    settings.map_err(drop)?.map(|settings| settings.recording_notice).map_err(drop)
}

/// The firm's own text for the Record tool. The tool asks each time it opens, because the
/// page around it can stay open for days.
async fn notice(State(s): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(r) = identity(&s, &headers).await {
        return *r;
    }
    match firm_notice(&s).await {
        Ok(notice) => ([(header::CACHE_CONTROL, "no-store")], axum::Json(serde_json::json!({"notice": notice}))).into_response(),
        Err(()) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

/// What the administrator sees for each problem: what is wrong, and what to do.
fn advice(problem: crate::capture::Problem) -> (&'static str, &'static str) {
    use crate::capture::Problem;
    match problem {
        Problem::Model => (
            "Linchpin cannot use the speech model.",
            "On the server, open the Linchpin folder and run <code>docker compose run --rm init</code>. When setup ends, select Try again.",
        ),
        Problem::ModelStops => (
            "Linchpin stopped each time it checked the speech model.",
            "The server may not have enough memory. Add memory or replace the model. Then delete the file <code>model-check</code> in the recording folder, and select Try again.",
        ),
        Problem::Folder => (
            "Linchpin cannot use the recording folder.",
            "Check that the drive is connected, has free space and lets Linchpin write to it. Check that no other copy of Linchpin uses the folder. Then select Try again.",
        ),
        Problem::Key => (
            "Linchpin cannot use the recording key.",
            "Saved recordings cannot be opened without it. Ask the person who installed Linchpin to restore <code>capture.key</code> from a backup. Then select Try again.",
        ),
        Problem::TrialRecordings => (
            "The recording folder holds trial recordings that are not encrypted.",
            "Move them out of the recording folder. The server log shows where they are. Then select Try again.",
        ),
        Problem::Service => (
            "Linchpin could not start the recording service.",
            "Restart Linchpin. If this message stays, ask the person who installed Linchpin to read the server log.",
        ),
    }
}

fn admin_recording_body(s: &AppState, notice: &str, message: &str) -> String {
    use crate::capture::Health;
    let state = match s.capture.as_ref().map(crate::capture::Capture::health) {
        None => "Record is not set up on this server.",
        Some(Health::Ready) => "Record is set up on this server.",
        Some(Health::Loading) => "Record is set up on this server. Linchpin is checking the speech model.",
        Some(Health::Unavailable(_)) => "Record is not available. Linchpin checks again each minute.",
    };
    let problem = s.capture.as_ref().and_then(crate::capture::Capture::problem).map_or_else(String::new, |problem| {
        let (wrong, steps) = advice(problem);
        let button = Button::soft("Try again").submit();
        Message::warn(&format!("<p>{wrong}</p><p>{steps}</p><form method=\"post\" action=\"/app/admin/recording/retry\">{button}</form>")).to_string()
    });
    let form = if s.firm_settings.is_some() {
        format!(
            "<form method=\"post\" action=\"/app/admin/recording\" data-guard>\
             {}\
             <p>{save}</p></form>",
            field(
                "recording-notice",
                "Recording notice",
                &format!(
                    "<textarea id=\"recording-notice\" name=\"notice\" rows=\"6\" maxlength=\"{}\" aria-describedby=\"recording-notice-help\">{}</textarea>",
                    crate::firm_settings::RECORDING_NOTICE_MAX_CHARS,
                    html_escape(notice)
                ),
                "<p id=\"recording-notice-help\" class=\"muted\">Staff see this text in Record, before they confirm that they have permission. The law on consent differs by place, so write what your firm requires. Leave it empty to show no firm text.</p>"
            ),
            save = Button::main("Save").submit()
        )
    } else {
        "<p>Firm settings are not configured, so the firm cannot add its own text.</p>".to_owned()
    };
    format!("<h1>Recording</h1><p>{state}</p>{problem}{message}{form}")
}

async fn admin_recording(State(s): State<AppState>, headers: HeaderMap) -> Response {
    let (token, _) = match admin_gate(&s, &headers).await {
        Ok(t) => t,
        Err(r) => return *r,
    };
    let body = match firm_notice(&s).await {
        Ok(notice) => admin_recording_body(&s, &notice.unwrap_or_default(), ""),
        Err(()) => format!("<h1>Recording</h1>{message}", message = Message::warn("Firm settings are unavailable. Try again later.")),
    };
    navigation(
        page(StatusCode::OK, "Recording", "/app/admin/recording", &Shell::read(&s).await.signed_in(&token), &body),
        &headers,
        &session_tag(&token),
    )
}

async fn retry_model(State(s): State<AppState>, headers: HeaderMap) -> Response {
    let (token, _) = match admin_gate(&s, &headers).await {
        Ok(t) => t,
        Err(r) => return *r,
    };
    if !exact_origin(&headers, &s.expected_hostname) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(capture) = &s.capture else { return StatusCode::NOT_FOUND.into_response() };
    let message = if capture.retry_model() {
        Message::info("Linchpin will check again now. Reload this page in a moment to see the result.")
    } else if capture.problem().is_none() {
        Message::good("Record is ready.")
    } else {
        Message::bad("Linchpin could not start the check. Restart Linchpin and try again.")
    }
    .focused()
    .to_string();
    let notice = firm_notice(&s).await.ok().flatten().unwrap_or_default();
    let main = admin_recording_body(&s, &notice, &message);
    let response = page(StatusCode::OK, "Recording", "/app/admin/recording", &Shell::read(&s).await.signed_in(&token), &main);
    navigation(response, &headers, &session_tag(&token))
}

#[derive(serde::Deserialize)]
struct NoticeForm {
    notice: String,
}

async fn save_notice(State(s): State<AppState>, headers: HeaderMap, Form(form): Form<NoticeForm>) -> Response {
    let (token, user_id) = match admin_gate(&s, &headers).await {
        Ok(t) => t,
        Err(r) => return *r,
    };
    if !exact_origin(&headers, &s.expected_hostname) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(store) = s.firm_settings.clone() else { return StatusCode::NOT_FOUND.into_response() };
    let typed = form.notice.clone();
    let saved = tokio::task::spawn_blocking(move || store.set_recording_notice(&form.notice, &user_id)).await;
    let (status, notice, message) = match saved {
        Ok(Ok(settings)) => (StatusCode::OK, settings.recording_notice.unwrap_or_default(), Message::good("Recording notice saved.").to_string()),
        Ok(Err(crate::firm_settings::SettingsError::Invalid(why))) => {
            (StatusCode::UNPROCESSABLE_ENTITY, typed, Message::bad(&html_escape(why)).to_string())
        }
        _ => (StatusCode::SERVICE_UNAVAILABLE, typed, Message::bad("The notice was not saved. Try again.").to_string()),
    };
    page(status, "Recording", "/app/admin/recording", &Shell::read(&s).await.signed_in(&token), &admin_recording_body(&s, &notice, &message))
}

async fn frame(State(s): State<AppState>, headers: HeaderMap) -> Response {
    let (token, user_id, _) = match identity(&s, &headers).await {
        Ok(identity) => identity,
        Err(r) => return *r,
    };
    let shell = Shell::read(&s).await.signed_in(&token);
    let main = workspace(s.capture.clone(), user_id).await;
    navigation(page(StatusCode::OK, "Recordings", "capture", &shell, &main), &headers, &session_tag(&token))
}

/// The list of recordings. While Record does not work, a person who has recordings can still
/// reach and delete them, without the button that starts a new one.
async fn workspace(capture: Option<crate::capture::Capture>, user_id: String) -> String {
    const NONE: &str = "<h1>Recordings</h1><p>Recordings are not available yet.</p>";
    const WORKSPACE: &str = include_str!("../../assets/capture-workspace.html");
    let Some(capture) = capture else { return NONE.to_owned() };
    match capture.health() {
        crate::capture::Health::Unavailable(_) => {}
        _ => return WORKSPACE.to_owned(),
    }
    if !matches!(tokio::task::spawn_blocking(move || capture.has_recordings(&user_id)).await, Ok(Ok(true))) {
        return NONE.to_owned();
    }
    let parts = WORKSPACE.split_once("<!-- new-recording -->").and_then(|(before, rest)| {
        let (_, after) = rest.split_once("<!-- /new-recording -->")?;
        Some((before, after))
    });
    match parts {
        Some((before, after)) => format!("{before}{after}"),
        None => WORKSPACE.to_owned(),
    }
}

const RETENTION: [(i64, &str); 4] = [(0, "Forever"), (30, "30 days"), (90, "90 days"), (365, "1 year")];

pub(super) const RETENTION_PAGE: &str = "/app/settings/recordings";

async fn retention(State(s): State<AppState>, headers: HeaderMap) -> Response {
    let (token, user_id, _) = match identity(&s, &headers).await {
        Ok(identity) => identity,
        Err(r) => return *r,
    };
    let Some(capture) = s.capture.clone() else { return StatusCode::NOT_FOUND.into_response() };
    let days = tokio::task::spawn_blocking(move || capture.session(&user_id)?.retention_days()).await;
    let (status, content) = match days {
        Ok(Ok(days)) => (StatusCode::OK, retention_form(days)),
        _ => (StatusCode::SERVICE_UNAVAILABLE, Message::warn("Your recording setting is unavailable. Try again later.").focused().to_string()),
    };
    let shell = Shell::read(&s).await.signed_in(&token);
    let main = format!(r#"<h1>My recordings</h1>{content}<p><a href="/app/settings#recordings">Back to Settings</a></p>"#);
    navigation(page(status, "My recordings", "settings", &shell, &main), &headers, &session_tag(&token))
}

fn retention_form(days: i64) -> String {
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
        r#"<form method="post" action="{RETENTION_PAGE}" data-guard>
        <div class="product-actions"><label for="capture-retention">Keep audio for</label>
        <select id="capture-retention" name="days" aria-describedby="capture-retention-help">{other}{choices}</select>
        {save}</div>
        <p id="capture-retention-help" class="muted">This applies only to your recordings. A shorter time deletes older audio when you save. Transcripts stay.</p>
        </form>"#,
        save = Button::main("Save").submit()
    )
}

#[derive(serde::Deserialize)]
struct RetentionForm {
    days: i64,
}

async fn save_retention(State(s): State<AppState>, headers: HeaderMap, Form(form): Form<RetentionForm>) -> Response {
    let (token, user_id, _) = match identity(&s, &headers).await {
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
        Ok(Ok(())) => Redirect::to(RETENTION_PAGE).into_response(),
        _ => {
            let message =
                Message::warn(r#"The change was not confirmed. <a href="/app/settings/recordings">Check the setting</a> before you try again."#)
                    .focused();
            page(
                StatusCode::SERVICE_UNAVAILABLE,
                "My recordings",
                "settings",
                &Shell::read(&s).await.signed_in(&token),
                &format!("<h1>My recordings</h1>{message}"),
            )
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

async fn recorder_script() -> Response {
    script(include_str!("../../assets/capture-recorder.js"))
}

async fn tool_script() -> Response {
    script(include_str!("../../assets/capture-tool.js"))
}
