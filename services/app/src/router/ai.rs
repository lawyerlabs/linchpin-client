use super::{AppState, HeaderMap, Response, Secret, Shell, State, StatusCode, admin_gate, html_escape, navigation, page, session_tag};
use crate::assistant::{AssistantMode, chat_grant};

pub(super) async fn settings(State(s): State<AppState>, headers: HeaderMap) -> Response {
    let (token, _) = match admin_gate(&s, &headers).await {
        Ok(identity) => identity,
        Err(response) => return *response,
    };
    let status = match s.assistant.as_ref().map(|a| &a.mode) {
        None | Some(AssistantMode::Disabled) => "<p>No AI model is configured on this server.</p>".to_owned(),
        Some(AssistantMode::Mock) => "<p>Test mode. Answers are samples. No model is used.</p>".to_owned(),
        Some(AssistantMode::Loopback { model, .. }) => match chat_grant(&s, Secret::from_string(token.clone())).await {
            None => "<p>Linchpin cannot check your plan now. Try again later.</p>".to_owned(),
            Some(false) => "<p>Your plan does not include the Assistant.</p>".to_owned(),
            Some(true) => {
                let name = html_escape(display_name(model));
                format!("<p>{name}</p><p>Address on this server</p><p>Not tested on this page</p>")
            }
        },
    };
    let main = format!(
        "<h1>AI</h1><h2>Local model</h2>{status}<p>Linchpin does not connect to cloud AI providers. It does not keep a record of AI activity.</p>"
    );
    let shell = Shell::read(&s).await.signed_in(&token);
    navigation(page(StatusCode::OK, "AI", "/app/admin/ai", &shell, &main), &headers, &session_tag(&token))
}

// The runtime also accepts paths and URLs. Only display short model identifiers.
fn display_name(model: &str) -> &str {
    let (name, tag) = model.split_once(':').unwrap_or((model, ""));
    if model.len() <= 96
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && !name.starts_with("sk-")
        && !model.contains("..")
        && name.bytes().chain(tag.bytes()).all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    {
        model
    } else {
        "Name hidden"
    }
}
