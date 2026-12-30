use super::{AppState, HeaderMap, Response, Secret, Shell, State, StatusCode, admin_gate, html_escape, navigation, page, session_tag};
use crate::assistant::{AssistantMode, chat_grant};

use super::{
    assistant_admin::{Action, Integration, change},
    exact_origin, single_header_is,
    ui::{Button, Message},
};
use crate::assistant::TestResult;
use axum::{
    Extension,
    body::Bytes,
    http::{Uri, header},
};

/// USD in billionths. Keep cents and any significant fractions of a cent.
pub(super) fn dollars(value: u64) -> String {
    let cents = value / 10_000_000;
    let fraction = format!("{:07}", value % 10_000_000);
    format!("{}.{:02}{}", cents / 100, cents % 100, fraction.trim_end_matches('0'))
}

fn unavailable() -> Response {
    super::bare(
        StatusCode::FORBIDDEN,
        "Firm AI",
        "<h1>Firm AI</h1><p>AI management is unavailable for this account. Check Assistant access and the firm plan.</p>",
    )
}

pub(super) async fn settings(State(s): State<AppState>, private: Option<Extension<Integration>>, headers: HeaderMap) -> Response {
    render(s, headers, private, Action::Summary { review_disconnect: false }).await
}

pub(super) async fn test(State(s): State<AppState>, private: Option<Extension<Integration>>, headers: HeaderMap, uri: Uri, body: Bytes) -> Response {
    if !exact_origin(&headers, &s.expected_hostname) {
        return super::admin_only();
    }
    if !single_header_is(&headers, header::CONTENT_TYPE, "application/x-www-form-urlencoded") || !body.is_empty() || uri.query().is_some() {
        return super::bare(StatusCode::BAD_REQUEST, "AI", "<h1>Invalid model test request</h1>");
    }
    render(s, headers, private, Action::LocalTest).await
}

pub(super) async fn configure(
    State(s): State<AppState>,
    private: Option<Extension<Integration>>,
    headers: HeaderMap,
    uri: Uri,
    body: Bytes,
) -> Response {
    if private.is_none() || !exact_origin(&headers, &s.expected_hostname) {
        return super::admin_only();
    }
    if single_header_is(&headers, header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        && uri.query().is_none()
        && let Some(action) = change(&body)
    {
        return render(s, headers, private, action).await;
    }
    super::bare(StatusCode::BAD_REQUEST, "AI", "<h1>Invalid AI settings</h1>")
}
async fn render(s: AppState, headers: HeaderMap, private: Option<Extension<Integration>>, action: Action) -> Response {
    let (token, user) = match admin_gate(&s, &headers).await {
        Ok(identity) => identity,
        Err(response) => return *response,
    };
    if let Some(Extension(integration)) = private {
        let (code, body) = integration.content(&s, &headers, &token, &user, action).await;
        if code == StatusCode::FORBIDDEN {
            return unavailable();
        }
        let shell = Shell::read(&s).await.signed_in(&token);
        let main = format!("<h1>Firm AI</h1>{body}");
        return navigation(page(code, "Firm AI", "/app/admin/ai", &shell, &main), &headers, &session_tag(&token));
    }
    let run = matches!(action, Action::LocalTest);
    let mut notice = String::new();
    let mut code = StatusCode::OK;
    let status = match s.assistant.as_ref().map(|a| &a.mode) {
        None | Some(AssistantMode::Disabled) => "<p>No AI model is configured on this server.</p>".to_owned(),
        Some(AssistantMode::Mock) => "<p>Test mode. Answers are samples. No model is used.</p>".to_owned(),
        Some(AssistantMode::Loopback { model, .. }) => match chat_grant(&s, Secret::from_string(token.clone())).await {
            None => "<p>Linchpin cannot check your plan now. Try again later.</p>".to_owned(),
            Some(false) => "<p>Your plan does not include the Assistant.</p>".to_owned(),
            Some(true) => {
                let name = html_escape(model);
                let mut details = format!("<p>{name}</p><p>Local model configured.</p>");
                if let Some(state) = s.assistant.clone().filter(|a| a.test.is_some()) {
                    if run {
                        let session = Secret::from_string(token.clone());
                        let outcome = state.test_model(session, user.clone()).await;
                        let (current, actor) = match admin_gate(&s, &headers).await {
                            Ok(identity) => identity,
                            Err(response) => return *response,
                        };
                        if actor != user || current != token {
                            return super::admin_only();
                        }
                        match chat_grant(&s, Secret::from_string(current)).await {
                            Some(true) => {}
                            Some(false) => return unavailable(),
                            None => {
                                return super::bare(
                                    StatusCode::SERVICE_UNAVAILABLE,
                                    "AI",
                                    "<h1>AI unavailable</h1><p>Cannot check your plan. Try again later.</p>",
                                );
                            }
                        }
                        let (result, message) = feedback(outcome);
                        code = result;
                        notice = message.focused().to_string();
                    } else {
                        details.push_str("<p>Not tested on this page</p>");
                    }
                    let button = Button::main(&format!("Test model {name}")).submit();
                    details.push_str(&format!(
                        r#"<form method="post" action="/app/admin/ai/test">{button}</form><p>The test checks permission and sends fixed text. It does not measure answer quality.</p>"#
                    ));
                } else {
                    details.push_str("<p>Not tested on this page</p><p>The AI management credential is not configured.</p>");
                }
                details
            }
        },
    };
    if run && notice.is_empty() {
        code = StatusCode::FORBIDDEN;
        notice = Message::bad("Test not allowed.").focused().to_string();
    }
    let main =
        format!("<h1>Firm AI</h1>{notice}<h2>Local model</h2>{status}<p>Cloud tests and usage records are unavailable for this configuration.</p>");
    let shell = Shell::read(&s).await.signed_in(&token);
    navigation(page(code, "Firm AI", "/app/admin/ai", &shell, &main), &headers, &session_tag(&token))
}

fn feedback(result: TestResult) -> (StatusCode, Message) {
    use TestResult::*;
    match result {
        Answered => (StatusCode::OK, Message::good("The model answered.")),
        Busy => (StatusCode::CONFLICT, Message::warn("A test is already running.")),
        Denied => (StatusCode::FORBIDDEN, Message::bad("Test not allowed.")),
        Retry => (StatusCode::SERVICE_UNAVAILABLE, Message::bad("Cannot authorize the test. Try again in 5 minutes.")),
        Unreachable => (StatusCode::BAD_GATEWAY, Message::bad("The model is not reachable.")),
        Timeout => (StatusCode::GATEWAY_TIMEOUT, Message::bad("The model did not answer in time.")),
        Invalid => (StatusCode::BAD_GATEWAY, Message::bad("The answer was not valid.")),
        TooLarge => (StatusCode::BAD_GATEWAY, Message::bad("The answer was too large.")),
    }
}
