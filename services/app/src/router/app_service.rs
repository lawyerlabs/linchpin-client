//! Every address below the first page of a served app goes to the service of the app, which draws its own pages.

use super::{
    AppState, AuthError, Shell, admin_only, disconnected, exact_origin, host_ok, menu, misdirected, missing, page, session_cookie, session_tag,
    signed_out,
};
use crate::{
    app_service::{AppService, Ask, FINANCE, ServedApp, TIME},
    share::ForwardError,
};
use axum::{
    Router,
    body::{Bytes, to_bytes},
    extract::{Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode},
    response::{IntoResponse, Response},
    routing::any,
};
use linchpin_auth_client::Secret;
use std::{sync::Arc, time::Duration};

/// Every app with a service, and where its connection is.
pub(super) static SERVED: [(&ServedApp, fn(&AppState) -> &Option<Arc<AppService>>); 2] = [(&FINANCE, |s| &s.finance), (&TIME, |s| &s.time)];

pub fn routes() -> Router<AppState> {
    SERVED.iter().fold(Router::new(), |router, (app, service)| {
        let send = move |State(s): State<AppState>, request: Request| send(s, app, service, request);
        router.route(app.home, any(send)).route(&format!("{}/", app.home), any(send)).route(&format!("{}/{{*path}}", app.home), any(send))
    })
}

async fn delegate(service: &Arc<AppService>, session: String) -> Result<String, AuthError> {
    let exchange = service.exchange.clone();
    let done = tokio::task::spawn_blocking(move || exchange.delegate(Secret::from_string(session))).await;
    done.unwrap_or(Err(AuthError::Unavailable)).map(|(token, _)| token.expose().to_owned())
}

/// Sends the request on. The service checks the person, the access and the licence for each request.
async fn send(s: AppState, app: &'static ServedApp, service: &fn(&AppState) -> &Option<Arc<AppService>>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    if !host_ok(&parts.headers, &s.expected_hostname) {
        return misdirected();
    }
    let Some(session) = session_cookie(&parts.headers) else { return signed_out() };
    let Some(service) = service(&s).clone() else { return missing(&Shell::read(&s).await) };
    let change = match parts.method {
        Method::GET | Method::HEAD => false,
        Method::POST => true,
        _ => return StatusCode::METHOD_NOT_ALLOWED.into_response(),
    };
    if change && !exact_origin(&parts.headers, &s.expected_hostname) {
        return problem(&s, app, StatusCode::FORBIDDEN, "The request did not come from this site. Nothing was changed.").await;
    }
    let token = if !change && app.theme.contains(&parts.uri.path()) {
        None
    } else {
        match delegate(&service, session).await {
            Ok(token) => Some(token),
            Err(AuthError::Rejected | AuthError::Expired | AuthError::AccountDisabled | AuthError::DeviceRevoked) => return signed_out(),
            Err(AuthError::Denied) => return admin_only(),
            Err(_) => return disconnected(),
        }
    };
    // Read the body after the session check, so nobody else can send a large file.
    let body = if change {
        match to_bytes(body, app.max_request).await {
            Ok(body) => body,
            Err(_) => {
                return problem(&s, app, StatusCode::PAYLOAD_TOO_LARGE, "The file is too large, or it did not arrive. Nothing was changed.").await;
            }
        }
    } else {
        Bytes::new()
    };
    let address = parts.uri.path_and_query().map_or(app.home.to_owned(), ToString::to_string);
    let shell = if token.is_some() { rail(&s, app, &parts.headers).await } else { None };
    let ask = Ask { change, address, token, shell, headers: parts.headers, body };
    match tokio::task::spawn_blocking(move || service.ask(ask)).await.unwrap_or(Err(ForwardError::Unknown)) {
        Ok(answer) if answer.status == StatusCode::UNAUTHORIZED => signed_out(),
        Ok(answer) => (answer.status, answer.headers, answer.body).into_response(),
        Err(ForwardError::Unknown) if change => {
            let message = format!("Linchpin cannot confirm the result. Look at {} before you try again.", app.result);
            problem(&s, app, StatusCode::BAD_GATEWAY, &message).await
        }
        Err(ForwardError::TooLarge) => problem(&s, app, StatusCode::BAD_GATEWAY, "The answer is too large. Choose a shorter period.").await,
        Err(_) => {
            let message = format!("{} cannot answer now. Nothing was changed. Try again.", app.label);
            problem(&s, app, StatusCode::SERVICE_UNAVAILABLE, &message).await
        }
    }
}

/// The firm name and the apps of this person that not everybody has, for the rail of the page.
async fn rail(s: &AppState, app: &ServedApp, headers: &HeaderMap) -> Option<HeaderValue> {
    let shown = menu::Shown::read(s, headers, app.home).await;
    let shell = Shell::read(s).await;
    let mut line = url::form_urlencoded::Serializer::new(String::new());
    if let Some(text) = shell.firm.label() {
        line.append_pair("firm", text);
    }
    for (name, has) in [
        ("draft", shown.draft),
        ("finance", shown.finance || app.home == FINANCE.home),
        ("time", shown.time || app.home == TIME.home),
        ("convert", shell.convert),
        ("capture", shell.capture),
        ("plugins", shell.plugins),
    ] {
        if has {
            line.append_pair("app", name);
        }
    }
    HeaderValue::try_from(line.finish()).ok()
}

/// `message` is one of the fixed texts above.
async fn problem(s: &AppState, app: &ServedApp, status: StatusCode, message: &str) -> Response {
    let ServedApp { label, home, .. } = app;
    let main = format!("<h1>{label}</h1><p role=\"alert\">{message}</p><p><a href=\"{home}\">Open {label}</a></p>");
    page(status, label, home, &Shell::read(s).await, &main)
}

/// Whether the menu shows the app to this person.
pub(super) async fn shown_in_menu(service: &Option<Arc<AppService>>, headers: &HeaderMap) -> bool {
    /// A slow service must not hold the other pages.
    const WAIT: Duration = Duration::from_secs(2);
    let Some(service) = service.as_ref() else { return false };
    let Some(session) = session_cookie(headers) else { return false };
    let tag = session_tag(&session);
    if let Some(shown) = service.menu.get(&tag) {
        return shown;
    }
    let check = async {
        let token = Some(delegate(service, session).await.ok()?);
        let ask = Ask { change: false, address: service.app.home.to_owned(), token, shell: None, headers: HeaderMap::new(), body: Bytes::new() };
        let service = service.clone();
        let answer = tokio::task::spawn_blocking(move || service.ask(ask)).await.ok()?.ok()?;
        match answer.status {
            StatusCode::FORBIDDEN => Some(false),
            status if status.is_success() || status.is_redirection() => Some(true),
            _ => None,
        }
    };
    let shown = tokio::time::timeout(WAIT, check).await.unwrap_or(None);
    service.menu.set(&tag, shown);
    shown.unwrap_or(false)
}
