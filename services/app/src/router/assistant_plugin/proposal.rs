//! A reviewed paragraph can be appended only to the authorized, exact Draft revision.
use super::{AssistantGateway, PANEL, Staff, Submission, Thread, confirm_access, context::DraftContext, frame, opaque_id};
use crate::router::{
    AppState, Button,
    draft::{self, Fail},
    html_escape, session_cookie,
};
use axum::{
    http::{HeaderMap, StatusCode as Code},
    response::Response,
};
use serde_json::{Value, json};
use std::sync::Arc;

const LIMIT: usize = 8192;

pub(super) struct Pending {
    token: String,
    thread: String,
    request: String,
    revision: u64,
    source: String,
    wording: String,
    context: Arc<DraftContext>,
}

fn valid(wording: &str) -> bool {
    !wording.trim().is_empty()
        && wording.len() <= LIMIT
        && !wording.chars().any(|character| character.is_control() && !matches!(character, '\n' | '\r' | '\t'))
}

fn latest(thread: &Thread) -> Option<(&str, &Arc<DraftContext>)> {
    let answer = &thread.turns.last()?.1;
    let context = thread.context.as_ref()?;
    (thread.pending.is_none() && thread.revision > 0 && thread.source.is_some()).then_some((answer.as_str(), context))
}

fn fields(thread: &Thread) -> String {
    fn hidden(name: &str, value: &str) -> String {
        format!(r#"<input type="hidden" name="{name}" value="{}">"#, html_escape(value))
    }
    [
        hidden("thread", &thread.id),
        hidden("request", &thread.request),
        hidden("revision", &thread.revision.to_string()),
        hidden("source", thread.source.as_deref().unwrap_or("")),
    ]
    .concat()
}

fn edit(fields: &str, wording: &str) -> String {
    let review = Button::main("Review proposal").sends("action", "preview");
    format!(
        r#"<form method="post" action="{PANEL}">{fields}
        <label>Proposed wording<textarea name="question" rows="6" maxlength="{LIMIT}" required>{}</textarea></label>
        {review}</form>"#,
        html_escape(wording)
    )
}

pub(super) fn controls(thread: &Thread) -> String {
    let Some((answer, _)) = latest(thread) else { return String::new() };
    format!(
        "<details><summary>Use the latest answer in Draft</summary><p>Check the evidence and edit the wording before appending it.</p>{}</details>",
        edit(&fields(thread), answer)
    )
}

pub(super) async fn handle(
    state: &AppState,
    headers: &HeaderMap,
    gateway: &AssistantGateway,
    staff: &Staff,
    thread: &mut Thread,
    form: Submission,
) -> Result<Response, Code> {
    let (answer, context) = latest(thread).ok_or(Code::CONFLICT)?;
    if thread.source.as_deref() != Some(form.source.as_str()) {
        return Err(Code::CONFLICT);
    }
    let context = Arc::clone(context);
    match form.action.as_deref() {
        Some("preview") => {
            if !valid(&form.question) {
                return Err(Code::UNPROCESSABLE_ENTITY);
            }
            let original = answer.to_owned();
            context.checked_target(state, headers, &staff.actor).await?;
            confirm_access(state, headers, gateway, staff).await?;
            thread.check_matter(gateway, headers, staff).await?;
            let pending = Pending {
                token: opaque_id()?,
                thread: thread.id.clone(),
                request: thread.request.clone(),
                revision: thread.revision,
                source: form.source,
                wording: form.question,
                context,
            };
            let page = preview(&fields(thread), &original, &pending);
            thread.proposal = Some(pending);
            Ok(page)
        }
        Some("append") => {
            if !thread.proposal.as_ref().is_some_and(|pending| {
                pending.token == form.question
                    && pending.thread == thread.id
                    && pending.request == thread.request
                    && pending.revision == thread.revision
                    && pending.source == form.source
                    && Arc::ptr_eq(&pending.context, &context)
            }) {
                return Err(Code::CONFLICT);
            }
            // Consume even if the write outcome is unknown. A fresh review is required.
            let pending = thread.proposal.take().ok_or(Code::CONFLICT)?;
            let (status, message) = append(state, headers, gateway, staff, thread, &pending).await;
            confirm_access(state, headers, gateway, staff).await?;
            thread.check_matter(gateway, headers, staff).await?;
            if matches!(status, Code::FORBIDDEN | Code::UNAUTHORIZED) {
                return Err(status);
            }
            Ok(result(status, message, &pending.wording))
        }
        _ => Err(Code::BAD_REQUEST),
    }
}

fn preview(fields: &str, original: &str, pending: &Pending) -> Response {
    let apply = Button::main("Append to saved Draft").sends("action", "append");
    frame(
        Code::OK,
        &format!(
            r#"<h1>Review Draft proposal</h1>
            <label>Original answer<textarea rows="5" readonly>{}</textarea></label>
            <label>Wording to append<textarea rows="6" readonly>{}</textarea></label>
            <p>Appending adds a paragraph to the selected saved revision. Keep any open editor to preserve its unsaved changes. Its next save will report a revision conflict.</p>
            <form method="post" action="{PANEL}">{fields}
            <input type="hidden" name="question" value="{}">{apply}</form>
            <details><summary>Revise the wording</summary>{}</details>
            <p><a href="{PANEL}">Back to Assistant chat</a></p>"#,
            html_escape(original),
            html_escape(&pending.wording),
            html_escape(&pending.token),
            edit(fields, &pending.wording)
        ),
    )
}

async fn append(state: &AppState, headers: &HeaderMap, gateway: &AssistantGateway, staff: &Staff, pending: &Pending) -> (Code, &'static str) {
    let changed = (Code::CONFLICT, "The saved Draft changed. Review the current revision before appending this wording.");
    let denied = (Code::FORBIDDEN, "Draft or Assistant access changed.");
    let unknown = (Code::SERVICE_UNAVAILABLE, "The append outcome is unknown. Open the saved Draft and check it before trying again.");
    let unavailable = (Code::SERVICE_UNAVAILABLE, "Draft could not be reached. Reopen the review when Draft is available.");
    let (id, revision) = match pending.context.checked_target(state, headers, &staff.actor).await {
        Ok(target) => target,
        Err(Code::CONFLICT) => return changed,
        Err(Code::FORBIDDEN | Code::UNAUTHORIZED | Code::NOT_FOUND) => return denied,
        Err(_) => return unavailable,
    };
    if thread.check_matter(gateway, headers, staff).await.is_err() || confirm_access(state, headers, gateway, staff).await.is_err() {
        return denied;
    }
    let Some(draft) = &state.draft else { return unavailable };
    let Some(session) = session_cookie(headers) else { return denied };
    let Ok((token, actor)) = draft::delegate(draft, session).await else { return unavailable };
    if actor != staff.actor {
        return denied;
    }
    let response: Result<Value, Fail> =
        draft::call(draft, &token, "documents/append-proposal", &json!({"id": id, "revision": revision, "text": pending.wording})).await;
    match response {
        Ok(reply) if reply["id"] == id && reply["revision"].as_u64() == revision.checked_add(1) => (
            Code::OK,
            "The proposal was appended to the saved Draft. An open editor keeps its unsaved text and will report a conflict on its next save.",
        ),
        Err(Fail::Refused { status: 409, .. }) => changed,
        Err(Fail::Refused { status: 401 | 403 | 404, .. }) => denied,
        Err(Fail::Refused { status: 400 | 413 | 422, .. }) => {
            (Code::UNPROCESSABLE_ENTITY, "Draft refused the proposed wording. Review it and load the saved revision again.")
        }
        Err(Fail::NotSent) => unavailable,
        _ => unknown,
    }
}

fn result(status: Code, message: &str, wording: &str) -> Response {
    frame(
        status,
        &format!(
            r#"<h1>Draft proposal</h1><p role="status">{}</p>
            <label>Reviewed wording<textarea rows="6" readonly>{}</textarea></label>
            <p><a href="{PANEL}">Back to Assistant chat</a></p>"#,
            html_escape(message),
            html_escape(wording)
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draft_wording_accepts_plain_paragraphs_and_rejects_hidden_controls_or_overflow() {
        assert!(valid("Reviewed wording.\nSecond line.\tWith spacing."));
        assert!(valid(&"é".repeat(LIMIT / 2)));
        assert!(!valid("\n \t"));
        assert!(!valid("Hidden\u{001b}control"));
        assert!(!valid(&"é".repeat(LIMIT / 2 + 1)));
    }
}
