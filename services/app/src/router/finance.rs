//! Finance: every address below `/app/finance` goes to the Finance service, which draws its own pages.

use super::{
    AppState, AuthError, Shell, admin_only, disconnected, exact_origin, host_ok, misdirected, missing, page, session_cookie, session_tag, signed_out,
};
use crate::{
    finance::{Ask, FinanceState, MAX_REQUEST},
    share::ForwardError,
};
use axum::{
    Router,
    body::{Bytes, to_bytes},
    extract::{Request, State},
    http::{HeaderMap, Method, StatusCode},
    response::{IntoResponse, Response},
    routing::any,
};
use linchpin_auth_client::Secret;
use std::{sync::Arc, time::Duration};

pub(super) const HOME: &str = "/app/finance";
/// The same for everybody, so they need no token.
const THEME: [&str; 2] = ["/app/finance/finance.css", "/app/finance/finance.js"];

pub fn routes() -> Router<AppState> {
    Router::new().route(HOME, any(send)).route("/app/finance/", any(send)).route("/app/finance/{*path}", any(send))
}

async fn delegate(finance: &Arc<FinanceState>, session: String) -> Result<String, AuthError> {
    let exchange = finance.exchange.clone();
    let done = tokio::task::spawn_blocking(move || exchange.delegate(Secret::from_string(session))).await;
    done.unwrap_or(Err(AuthError::Unavailable)).map(|(token, _)| token.expose().to_owned())
}

/// Sends the request on. Finance checks the person, the access and the licence for each request.
async fn send(State(s): State<AppState>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    if !host_ok(&parts.headers, &s.expected_hostname) {
        return misdirected();
    }
    let Some(session) = session_cookie(&parts.headers) else { return signed_out() };
    let Some(finance) = s.finance.clone() else { return missing(&Shell::read(&s).await) };
    let change = match parts.method {
        Method::GET | Method::HEAD => false,
        Method::POST => true,
        _ => return StatusCode::METHOD_NOT_ALLOWED.into_response(),
    };
    if change && !exact_origin(&parts.headers, &s.expected_hostname) {
        return problem(&s, StatusCode::FORBIDDEN, "The request did not come from this site. Nothing was changed.").await;
    }
    let token = if !change && THEME.contains(&parts.uri.path()) {
        None
    } else {
        match delegate(&finance, session).await {
            Ok(token) => Some(token),
            Err(AuthError::Rejected | AuthError::Expired | AuthError::AccountDisabled | AuthError::DeviceRevoked) => return signed_out(),
            Err(AuthError::Denied) => return admin_only(),
            Err(_) => return disconnected(),
        }
    };
    // Read the body after the session check, so nobody else can send a large file.
    let body = if change {
        match to_bytes(body, MAX_REQUEST).await {
            Ok(body) => body,
            Err(_) => return problem(&s, StatusCode::PAYLOAD_TOO_LARGE, "The file is too large, or it did not arrive. Nothing was changed.").await,
        }
    } else {
        Bytes::new()
    };
    let address = parts.uri.path_and_query().map_or(HOME.to_owned(), ToString::to_string);
    let ask = Ask { change, address, token, headers: parts.headers, body };
    match tokio::task::spawn_blocking(move || finance.ask(ask)).await.unwrap_or(Err(ForwardError::Unknown)) {
        Ok(answer) if answer.status == StatusCode::UNAUTHORIZED => signed_out(),
        Ok(answer) => (answer.status, answer.headers, answer.body).into_response(),
        Err(ForwardError::Unknown) if change => {
            problem(&s, StatusCode::BAD_GATEWAY, "Linchpin cannot confirm the result. Look at the books before you try again.").await
        }
        Err(ForwardError::TooLarge) => problem(&s, StatusCode::BAD_GATEWAY, "The answer is too large. Choose a shorter period.").await,
        Err(_) => problem(&s, StatusCode::SERVICE_UNAVAILABLE, "Finance cannot answer now. Nothing was changed. Try again.").await,
    }
}

/// `message` is one of the fixed texts above.
async fn problem(s: &AppState, status: StatusCode, message: &str) -> Response {
    let main = format!("<h1>Finance</h1><p role=\"alert\">{message}</p><p><a href=\"{HOME}\">Open Finance</a></p>");
    page(status, "Finance", "finance", &Shell::read(s).await, &main)
}

/// Whether the menu shows Finance to this person.
pub(super) async fn shown_in_menu(s: &AppState, headers: &HeaderMap) -> bool {
    /// A slow Finance service must not hold the other pages.
    const WAIT: Duration = Duration::from_secs(2);
    let Some(finance) = s.finance.as_ref() else { return false };
    let Some(session) = session_cookie(headers) else { return false };
    let tag = session_tag(&session);
    if let Some(shown) = finance.menu.get(&tag) {
        return shown;
    }
    let check = async {
        let token = Some(delegate(finance, session).await.ok()?);
        let ask = Ask { change: false, address: HOME.to_owned(), token, headers: HeaderMap::new(), body: Bytes::new() };
        let finance = finance.clone();
        let answer = tokio::task::spawn_blocking(move || finance.ask(ask)).await.ok()?.ok()?;
        match answer.status {
            StatusCode::FORBIDDEN => Some(false),
            status if status.is_success() || status.is_redirection() => Some(true),
            _ => None,
        }
    };
    let shown = tokio::time::timeout(WAIT, check).await.unwrap_or(None);
    finance.menu.set(&tag, shown);
    shown.unwrap_or(false)
}
