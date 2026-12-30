//! People pages: member list, record, role, state, recovery, sign links, Draft access (#385, phase A).
//! No translation system; English only.

use super::confirm::{confirm_form, mint_confirm, spend_confirm};
use super::firm_details::From;
use super::icons::{Icon, Tone, icon, state_html};
use super::ui::{Button, Column, Message, empty, field, table};
use super::{AppState, Shell, admin_gate, exact_origin, html_escape, page};
use axum::{
    Form, Router,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use linchpin_auth_client::{
    Error as AuthError, Secret,
    members::{Member, MemberLink, MemberPasskey},
};
use serde::Deserialize;
use std::sync::Arc;

use crate::firm_settings::{FirmSettings, MemberInvite};
use crate::firm_sign::valid_hex32 as valid_id;
use crate::member_invite::MemberInvitation;
use crate::people::{Members, ShareAdd, ShareDevice, ShareManagement, ShareManagementError, ShareSender};

fn valid_share_id(s: &str, prefix: &str) -> bool {
    s.strip_prefix(prefix)
        .is_some_and(|rest| !rest.is_empty() && rest.len() <= 128 && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
}

fn confirm_refused(shell: &Shell) -> Response {
    page(
        StatusCode::FORBIDDEN,
        "Confirm",
        "admin",
        shell,
        "<h1>Confirmation expired</h1><p>This confirmation was already used or has expired. Start the action again.</p><p><a href=\"/app/admin/people\">Back to People</a></p>",
    )
}

fn member_identity(label: &str, member: &Member) -> String {
    format!("<p>{label}: <strong>{}</strong> ({})</p>", html_escape(&member.display_name), html_escape(&member.email))
}

/// Signed-in admin shell with the saved firm name. Read off the async thread by `read_firm_name`.
async fn admin_shell(s: &AppState) -> Shell {
    Shell::read(s).await
}

/// The checks every People POST starts with: a signed-in administrator, then a same-origin request. Returns the session token.
async fn admin_post(s: &AppState, headers: &HeaderMap) -> Result<String, Box<Response>> {
    admin_post_by(s, headers).await.map(|(token, _)| token)
}

/// As `admin_post`, also returning the ID of the administrator.
async fn admin_post_by(s: &AppState, headers: &HeaderMap) -> Result<(String, String), Box<Response>> {
    let admin = admin_gate(s, headers).await?;
    if !exact_origin(headers, &s.expected_hostname) {
        return Err(Box::new((StatusCode::FORBIDDEN, "cross-origin request refused").into_response()));
    }
    Ok(admin)
}

/// Runs one blocking Auth call. A call that panics counts as unavailable.
async fn auth_call<T: Send + 'static>(call: impl FnOnce() -> Result<T, AuthError> + Send + 'static) -> Result<T, AuthError> {
    tokio::task::spawn_blocking(call).await.unwrap_or(Err(AuthError::Unavailable))
}

/// Runs one blocking Share management call. A call that panics counts as unavailable.
async fn share_call<T: Send + 'static>(call: impl FnOnce() -> Result<T, ShareManagementError> + Send + 'static) -> Result<T, ShareManagementError> {
    tokio::task::spawn_blocking(call).await.unwrap_or(Err(ShareManagementError::Unavailable))
}

/// Reads something about one member from Auth.
async fn read_member<T: Send + 'static>(
    members: &Arc<dyn Members>,
    token: &str,
    user_id: &str,
    read: impl FnOnce(&dyn Members, &Secret, &str) -> Result<T, AuthError> + Send + 'static,
) -> Result<T, AuthError> {
    let members = members.clone();
    let session = Secret::from_string(token.to_owned());
    let user_id = user_id.to_owned();
    auth_call(move || read(&*members, &session, &user_id)).await
}

/// The answer to a member change: back to the member page with the `done` message, or the error page.
fn changed(result: Result<(), AuthError>, user_id: &str, done: &str, shell: &Shell) -> Response {
    match result {
        Ok(()) => redirect(&member_done(user_id, done)),
        Err(error) => members_error(error, shell),
    }
}

fn member_done(user_id: &str, done: &str) -> String {
    format!("/app/admin/people/{}?done={done}", html_escape(user_id))
}

/// A page that shows a one-time code. It is never a redirect, and never cached or logged.
fn one_time_code_page(title: &str, code: &str, back: &str) -> Response {
    let body = format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>{title} — Linchpin</title><link rel=\"stylesheet\" href=\"/app/shell.css\"></head>\
         <body><main>\
         <h1>{title}</h1>\
         {message}\
         <p><code>{}</code></p>\
         <p><a href=\"{back}\">Back to People</a></p>\
         </main></body></html>",
        html_escape(code),
        message = Message::info("Show this code to the member once. It cannot be retrieved later.")
    );
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
            (header::CONTENT_SECURITY_POLICY, super::CSP),
            (super::NOSNIFF, "nosniff"),
        ],
        body,
    )
        .into_response()
}

/// Returns the `Members` client, or a 503 response when People is not configured.
fn members_or_503(s: &AppState, shell: &Shell) -> Result<Arc<dyn Members>, Box<Response>> {
    s.members.clone().ok_or_else(|| Box::new(unavailable_page(shell)))
}

async fn load_member(s: &AppState, shell: &Shell, token: &str, user_id: &str) -> Result<Member, Box<Response>> {
    let members = members_or_503(s, shell)?;
    match read_member(&members, token, user_id, |m, session, id| m.list(session).map(|all| all.into_iter().find(|member| member.id == id))).await {
        Ok(Some(member)) => Ok(member),
        Ok(None) => Err(Box::new(missing_member(shell))),
        Err(error) => Err(Box::new(members_error(error, shell))),
    }
}

async fn find_passkey(members: &Arc<dyn Members>, token: &str, user_id: &str, passkey_id: &str) -> Result<Option<MemberPasskey>, AuthError> {
    let passkeys = read_member(members, token, user_id, |m, session, id| m.passkeys(session, id)).await?;
    Ok(passkeys.into_iter().find(|passkey| passkey.id == passkey_id))
}

/// The two kinds of member link. Each has its own store in Auth and its own confirm tokens.
#[derive(Clone, Copy)]
enum LinkKind {
    Sign,
    Draft,
}

impl LinkKind {
    fn list(self, members: &dyn Members, session: &Secret, owner_id: &str) -> Result<Vec<MemberLink>, AuthError> {
        match self {
            Self::Sign => members.links(session, owner_id),
            Self::Draft => members.draft_links(session, owner_id),
        }
    }

    fn revoke(self, members: &dyn Members, session: &Secret, caller_id: &str, owner_id: &str) -> Result<(), AuthError> {
        match self {
            Self::Sign => members.revoke_link(session, caller_id, owner_id),
            Self::Draft => members.revoke_draft_link(session, caller_id, owner_id),
        }
    }

    /// Confirm-token action for a revoke.
    fn revoke_action(self) -> &'static str {
        match self {
            Self::Sign => "link",
            Self::Draft => "draft_link_revoke",
        }
    }

    /// Path segment under `/app/admin/people/{user_id}/`.
    fn path(self) -> &'static str {
        match self {
            Self::Sign => "links",
            Self::Draft => "draft-links",
        }
    }
}

/// Confirm-token action for a Draft grant.
const DRAFT_GRANT: &str = "draft_link_grant";

async fn find_link(
    kind: LinkKind,
    members: &Arc<dyn Members>,
    token: &str,
    owner_id: &str,
    caller_id: &str,
) -> Result<Option<MemberLink>, AuthError> {
    let links = read_member(members, token, owner_id, move |m, session, id| kind.list(m, session, id)).await?;
    Ok(links.into_iter().find(|link| link.caller_id == caller_id))
}

/// An enabled sender must still belong to an active member of this firm.
pub(super) async fn has_sender(s: &AppState, token: &str, members: &[Member]) -> Option<bool> {
    let share = s.share_management.clone()?;
    let session = Secret::from_string(token.to_owned());
    let senders = share_call(move || share.senders(session)).await.ok()?;
    Some(senders.iter().any(|sender| {
        sender.linked
            && sender.disabled_at.is_none()
            && members.iter().any(|person| person.active && Some(person.id.as_str()) == sender.auth_user_id.as_deref())
    }))
}

async fn owned_sender(
    share: Arc<dyn ShareManagement>,
    token: &str,
    user_id: &str,
    sender_id: Option<&str>,
) -> Result<Option<ShareSender>, ShareManagementError> {
    let session = token.to_owned();
    let user_id = user_id.to_owned();
    let sender_id = sender_id.map(str::to_owned);
    share_call(move || {
        share.senders(Secret::from_string(session)).map(|senders| {
            senders
                .into_iter()
                .find(|sender| sender.auth_user_id.as_deref() == Some(&user_id) && sender_id.as_deref().is_none_or(|id| sender.sender_id == id))
        })
    })
    .await
}

async fn owned_share_device(
    share: Arc<dyn ShareManagement>,
    token: &str,
    user_id: &str,
    device_id: &str,
) -> Result<Option<ShareDevice>, ShareManagementError> {
    let session = token.to_owned();
    let user_id = user_id.to_owned();
    let device_id = device_id.to_owned();
    share_call(move || {
        let sender = share
            .senders(Secret::from_string(session.clone()))?
            .into_iter()
            .find(|sender| sender.auth_user_id.as_deref() == Some(&user_id))
            .ok_or(ShareManagementError::NotFound)?;
        share.devices(Secret::from_string(session), &sender.sender_id).map(|devices| devices.into_iter().find(|device| device.device_id == device_id))
    })
    .await
}

fn share_error(error: ShareManagementError, shell: &Shell) -> Response {
    let (status, message) = match error {
        ShareManagementError::Denied => (StatusCode::FORBIDDEN, "Share sender management refused this change."),
        ShareManagementError::NotFound => (StatusCode::NOT_FOUND, "That Share sender or device no longer exists."),
        ShareManagementError::Conflict => (StatusCode::CONFLICT, "That member is already an enabled Share sender."),
        ShareManagementError::Unavailable | ShareManagementError::Invalid => {
            (StatusCode::SERVICE_UNAVAILABLE, "Share sender management is unavailable. Try again later.")
        }
    };
    page(
        status,
        "People",
        "admin",
        shell,
        &format!("<h1>People</h1>{message_2}<p><a href=\"/app/admin/people\">Back to People</a></p>", message_2 = Message::warn(message)),
    )
}

fn unavailable_page(shell: &Shell) -> Response {
    page(
        StatusCode::SERVICE_UNAVAILABLE,
        "People",
        "admin",
        shell,
        &format!("<h1>People</h1>{message}", message = Message::info("Member management is not available. Auth is not configured.")),
    )
}

// ── done message mapping ──────────────────────────────────────────────────────

fn done_message(key: &str) -> Option<&'static str> {
    match key {
        "role_saved" => Some("Role saved."),
        "solo" => Some("Solo setup confirmed."),
        "team" => Some("Solo setup cleared. Add your team when ready."),
        "member_added" => Some("Member added."),
        "member_invited" => Some("Member added and invited."),
        "invite_sent" => Some("Invitation sent."),
        "state_saved" => Some("Member state updated."),
        "passkey_removed" => Some("Passkey removed."),
        "policy_saved" => Some("New-device policy saved."),
        "link_granted" => Some("Sign link granted."),
        "link_revoked" => Some("Sign link revoked."),
        "draft_link_granted" => Some("Draft access granted."),
        "draft_link_revoked" => Some("Draft access revoked."),
        "share_sender_saved" => Some("Share sender updated."),
        "share_device_revoked" => Some("Share device revoked."),
        _ => None,
    }
}

/// The result of an added member or an invitation. An invitation that failed is a warning.
pub(super) fn added_message(key: &str) -> Option<Message> {
    match key {
        "member_invite_failed" => {
            Some(Message::warn("Member added, but the invitation was not sent. Check email, then open the member and send it again."))
        }
        "invite_failed" => Some(Message::warn("The invitation was not sent. Check email, then send it again.")),
        "solo" | "team" | "member_added" | "member_invited" | "invite_sent" => done_message(key).map(Message::good),
        _ => None,
    }
}

fn done_html(key: Option<&str>) -> String {
    key.and_then(|key| added_message(key).or_else(|| done_message(key).map(Message::good))).map(|m| m.to_string()).unwrap_or_default()
}

fn conflict_message(reason: &str) -> &'static str {
    match reason {
        "email_in_use" => "That email address is already in use by another member.",
        "staff_limit_reached" => "The staff member limit has been reached. Contact support to increase it.",
        "draft_link_limit_reached" => "This member already has 32 live Draft links. Revoke an existing Draft link before granting another.",
        "recovery_not_ready" => {
            "This policy can lock out a sole administrator. First, another administrator must be signed in on their own account. Then try again."
        }
        _ => "The change conflicts with current state.",
    }
}

// ── auth-error → page ─────────────────────────────────────────────────────────

fn members_error(e: AuthError, shell: &Shell) -> Response {
    match e {
        AuthError::LastActiveAdmin => page(
            StatusCode::CONFLICT,
            "People",
            "admin",
            shell,
            &format!(
                "<h1>Cannot change last administrator</h1>\
             {message}\
             <p><a href=\"/app/admin/people\">Back to People</a></p>",
                message = Message::warn("You cannot remove or disable the last active administrator. Make another member an administrator first.")
            ),
        ),
        AuthError::NotFound => page(
            StatusCode::NOT_FOUND,
            "People",
            "admin",
            shell,
            "<h1>Not found</h1><p>That member or item does not exist.</p>\
             <p><a href=\"/app/admin/people\">Back to People</a></p>",
        ),
        AuthError::Conflict(r) => page(
            StatusCode::CONFLICT,
            "People",
            "admin",
            shell,
            &format!(
                "<h1>Conflict</h1>{}\
                      <p><a href=\"/app/admin/people\">Back to People</a></p>",
                Message::bad(conflict_message(r))
            ),
        ),
        AuthError::Denied => page(
            StatusCode::FORBIDDEN,
            "Administrators only",
            "admin",
            shell,
            "<h1>Administrators only</h1>\
             <p>This area requires a firm administrator account.</p>\
             <p><a href=\"/app/\">Back to home</a></p>",
        ),
        AuthError::Unavailable | AuthError::Unreachable => page(
            StatusCode::SERVICE_UNAVAILABLE,
            "People",
            "admin",
            shell,
            &format!("<h1>People</h1>{message}", message = Message::info("Auth is not reachable. Try again later.")),
        ),
        _ => page(
            StatusCode::SERVICE_UNAVAILABLE,
            "People",
            "admin",
            shell,
            &format!("<h1>People</h1>{message}", message = Message::info("An unexpected error occurred. Try again later.")),
        ),
    }
}

// ── GET /app/admin/people ─────────────────────────────────────────────────────

#[derive(Deserialize)]
pub struct DoneQuery {
    from: Option<String>,
    done: Option<String>,
}

fn sole_admin(members: &[Member]) -> Option<&str> {
    let mut active = members.iter().filter(|m| m.active);
    let first = active.next()?;
    (first.is_admin && active.next().is_none()).then_some(first.id.as_str())
}

pub(super) fn solo_confirmed(members: &[Member], settings: &FirmSettings) -> bool {
    settings.solo_setup.as_ref().is_some_and(|(id, size)| *size == members.len() && sole_admin(members) == Some(id.as_str()))
}

fn solo_form(confirmed: bool, from: From) -> String {
    let (action, description, label) = if confirmed {
        ("team", "You confirmed that you work alone.", "Set up a team")
    } else {
        ("solo", "Only you are active. Complete People without adding anyone.", "I work alone")
    };
    format!(
        r#"<form method="post" action="/app/admin/people/solo">{}<input type="hidden" name="choice" value="{action}"><p>{description} {}</p></form>"#,
        from.field(),
        Button::soft(label).submit()
    )
}

#[derive(Deserialize)]
struct SoloForm {
    choice: String,
    from: Option<String>,
}

async fn solo(State(s): State<AppState>, headers: HeaderMap, Form(form): Form<SoloForm>) -> Response {
    let (token, admin) = match admin_post_by(&s, &headers).await {
        Ok(admin) => admin,
        Err(response) => return *response,
    };
    let shell = admin_shell(&s).await.signed_in(&token);
    let error = |status, message| {
        page(
            status,
            "People",
            "/app/admin/people",
            &shell,
            &format!(r#"<h1>People</h1>{}<p><a href="/app/admin/people">Back to People</a></p>"#, Message::warn(message)),
        )
    };
    let enabled = match form.choice.as_str() {
        "solo" => true,
        "team" => false,
        _ => return error(StatusCode::BAD_REQUEST, "Choose a setup option."),
    };
    let Some(list) = members(&s, &token).await else {
        return error(StatusCode::SERVICE_UNAVAILABLE, "Cannot check active members. Try again later.");
    };
    if sole_admin(&list) != Some(admin.as_str()) {
        return error(StatusCode::CONFLICT, "The list of active members changed. Review People and try again.");
    }
    let failed = || error(StatusCode::SERVICE_UNAVAILABLE, "Cannot save the setup choice. Try again later.");
    let Some(store) = s.firm_settings.clone() else { return failed() };
    let choice = enabled.then_some((admin, list.len()));
    if !matches!(
        tokio::task::spawn_blocking(move || store.update(|mut settings| {
            settings.solo_setup = choice;
            settings
        }))
        .await,
        Ok(Ok(_))
    ) {
        return failed();
    }
    let owner = match From::read(form.from.as_deref()) {
        From::Page => "people",
        From::Onboarding => "onboarding",
    };
    redirect(&format!("/app/admin/{owner}?done={}", form.choice))
}

pub async fn list(State(s): State<AppState>, headers: HeaderMap, Query(q): Query<DoneQuery>) -> Response {
    let (token, admin) = match admin_gate(&s, &headers).await {
        Ok(pair) => pair,
        Err(r) => return *r,
    };
    let shell = admin_shell(&s).await.signed_in(&token);
    let m = match members_or_503(&s, &shell) {
        Ok(m) => m,
        Err(r) => return *r,
    };
    let policy_session = Secret::from_string(token.clone());
    let session = Secret::from_string(token);
    let policy_m = m.clone();
    let (members_res, policy_res) =
        tokio::join!(auth_call(move || m.list(&session)), auth_call(move || policy_m.strict_new_device(&policy_session)),);
    let members = match members_res {
        Ok(list) => list,
        Err(e) => return members_error(e, &shell),
    };
    let strict = match policy_res {
        Ok(v) => v,
        Err(e) => return members_error(e, &shell),
    };
    let (policy_state, policy_action, policy_next) = if strict { ("On", "Turn off", "0") } else { ("Off", "Turn on", "1") };

    let from = From::read(q.from.as_deref());
    let status_msg = done_html(q.done.as_deref()) + &from.back("people");

    let email_warning = super::sign_in_email_warning(super::read_mail_status(&s).await.as_ref());

    let settings = super::read_firm_settings(&s).await;
    let solo = if sole_admin(&members) == Some(&admin) {
        match &settings {
            Ok(settings) => solo_form(solo_confirmed(&members, settings), from),
            Err(_) => Message::warn("Solo setup is unavailable. Check the firm settings.").to_string(),
        }
    } else {
        String::new()
    };
    let members = member_table("h-people", &members, &settings.map(|s| s.member_invites).unwrap_or_default());

    let body = format!(
        "<h1 id=\"h-people\">People</h1>\
         {status_msg}{email_warning}\
         <section class=\"card\">\
         {members}{solo}\
         </section>\
         <div class=\"card\">{add}</div>\
         <section class=\"card\" aria-labelledby=\"h-policy\">\
         <h2 id=\"h-policy\">New-device policy</h2>\
         <p>Strict new-device policy: <strong>{policy_state}</strong>.</p>\
         <p><a href=\"/app/admin/people/policy/confirm?enabled={policy_next}\">{policy_action} strict new-device policy</a></p>\
         </section>",
        add = add_form(s.mail_on(), from)
    );
    page(StatusCode::OK, "People", "/app/admin/people", &shell, &body)
}

// ── Strict new-device policy: confirm page and POST ──────────────────────────

#[derive(Deserialize)]
pub struct PolicyQuery {
    enabled: Option<String>,
}

pub async fn policy_confirm(State(s): State<AppState>, headers: HeaderMap, Query(q): Query<PolicyQuery>) -> Response {
    let _ = match admin_gate(&s, &headers).await {
        Ok((t, _)) => t,
        Err(r) => return *r,
    };
    let enabled = match q.enabled.as_deref() {
        Some("1") => "1",
        Some("0") => "0",
        _ => return redirect("/app/admin/people"),
    };
    let (heading, effect) = if enabled == "1" {
        (
            "Turn on new-device policy",
            "Members must confirm each new device before it can sign in. Another administrator must be signed in on their own account.",
        )
    } else {
        ("Turn off new-device policy", "Members can sign in from a new device without the extra confirmation.")
    };
    let body = format!(
        "<h1>{heading}</h1>\
         <p>{effect}</p>\
         <form method=\"post\" action=\"/app/admin/people/policy\">\
         <input type=\"hidden\" name=\"enabled\" value=\"{enabled}\">\
         <p>{heading_2} \
         <a href=\"/app/admin/people\">Cancel</a></p>\
         </form>",
        heading_2 = Button::main(heading).submit()
    );
    let shell = admin_shell(&s).await;
    page(StatusCode::OK, "Confirm", "/app/admin/people", &shell, &body)
}

#[derive(Deserialize)]
pub struct PolicyForm {
    enabled: String,
}

pub async fn set_policy(State(s): State<AppState>, headers: HeaderMap, Form(form): Form<PolicyForm>) -> Response {
    let token = match admin_post(&s, &headers).await {
        Ok(token) => token,
        Err(response) => return *response,
    };
    let enabled = match form.enabled.as_str() {
        "1" => true,
        "0" => false,
        _ => return (StatusCode::BAD_REQUEST, "invalid policy").into_response(),
    };
    let shell = admin_shell(&s).await;
    let m = match members_or_503(&s, &shell) {
        Ok(m) => m,
        Err(r) => return *r,
    };
    let session = Secret::from_string(token);
    match auth_call(move || m.set_strict_new_device(&session, enabled)).await {
        Ok(()) => redirect("/app/admin/people?done=policy_saved"),
        Err(e) => members_error(e, &shell),
    }
}

// ── Add a member, and the invitation ─────────────────────────────────────────

/// The members, or `None` when Auth does not answer or is not configured.
pub(super) async fn members(s: &AppState, token: &str) -> Option<Vec<Member>> {
    let (m, session) = (s.members.clone()?, Secret::from_string(token.to_owned()));
    auth_call(move || m.list(&session)).await.ok()
}

fn member_state(member: &Member, invites: &[MemberInvite]) -> String {
    match invites.iter().find(|invite| invite.user_id == member.id) {
        _ if !member.active => state_html("Disabled", Icon::Cross, Tone::Plain),
        Some(invite) if invite.sent => state_html("Invited", Icon::Clock, Tone::Info),
        Some(_) => state_html("Invite failed", Icon::Warn, Tone::Warn),
        None => state_html("Active", Icon::Check, Tone::Good),
    }
}

fn member_table(label: &str, members: &[Member], invites: &[MemberInvite]) -> String {
    let rows = members.iter().map(|m| {
        vec![
            format!("<a href=\"/app/admin/people/{}\">{}</a>", html_escape(&m.id), html_escape(&m.display_name)),
            html_escape(&m.email),
            if m.is_admin { "Administrator" } else { "Staff" }.to_owned(),
            member_state(m, invites),
        ]
    });
    table(label, &[Column::Name("Name"), Column::Detail("Email"), Column::Fact("Role"), Column::State("State")], rows)
}

fn add_form(mail_on: bool, from: From) -> String {
    let invite = if mail_on {
        "<p><label><input type=\"checkbox\" name=\"invite\" value=\"1\" checked> Send an email invitation</label></p>\
         <p class=\"muted\">The person must already be on your Tailscale network. The email tells them how to sign in.</p>"
            .to_owned()
    } else {
        Message::info("Email is not set up. The person cannot sign in until it is, and Linchpin cannot send an invitation.").to_string()
    };
    format!(
        "<details class=\"reveal\"{open}><summary class=\"quiet-button\">{plus}Add member</summary>\
         <form method=\"post\" action=\"/app/admin/people/add\" data-guard>{from}<div class=\"field-row\">{name}{email}</div>\
         <fieldset><legend>Role</legend>\
         <p><label><input type=\"radio\" name=\"is_admin\" value=\"0\" checked> Staff</label></p>\
         <p><label><input type=\"radio\" name=\"is_admin\" value=\"1\"> Administrator</label></p>\
         </fieldset>{invite}<p>{add_member}</p></form></details>",
        open = if from == From::Onboarding { " open" } else { "" },
        plus = icon(Icon::Plus),
        from = from.field(),
        name = field(
            "add-name",
            "Name",
            "<input id=\"add-name\" name=\"display_name\" type=\"text\" required maxlength=\"128\" autocomplete=\"off\">",
            ""
        ),
        email =
            field("add-email", "Email", "<input id=\"add-email\" name=\"email\" type=\"email\" required maxlength=\"254\" autocomplete=\"off\">", ""),
        add_member = Button::soft("Add member").submit()
    )
}

#[derive(Deserialize)]
pub struct AddForm {
    email: String,
    display_name: String,
    is_admin: String, // "0" or "1" from radio
    invite: Option<String>,
    from: Option<String>,
}

pub async fn add(State(s): State<AppState>, headers: HeaderMap, Form(form): Form<AddForm>) -> Response {
    let (token, admin) = match admin_post_by(&s, &headers).await {
        Ok(admin) => admin,
        Err(response) => return *response,
    };
    let shell = admin_shell(&s).await;
    let m = match members_or_503(&s, &shell) {
        Ok(m) => m,
        Err(r) => return *r,
    };
    let is_admin = form.is_admin == "1";
    let session = Secret::from_string(token.clone());
    let (email, name) = (form.email, form.display_name);
    let user_id = match auth_call(move || m.add(&session, &email, &name, is_admin)).await {
        Ok(user_id) => user_id,
        Err(e) => return members_error(e, &shell),
    };
    let done = if form.invite.as_deref() != Some("1") {
        "member_added"
    } else if invite(&s, &token, &admin, &user_id).await {
        "member_invited"
    } else {
        "member_invite_failed"
    };
    redirect(&match From::read(form.from.as_deref()) {
        From::Page => format!("/app/admin/people?done={done}"),
        From::Onboarding => format!("/app/admin/onboarding?done={done}"),
    })
}

/// The invitation to `user_id` from the administrator `admin`. `None` when a name or address cannot be read.
async fn invitation(s: &AppState, token: &str, admin: &str, user_id: &str) -> Option<MemberInvitation> {
    let members = members(s, token).await?;
    let find = |id: &str| members.iter().find(|member| member.id == id && member.active);
    let (member, admin) = (find(user_id)?, find(admin)?);
    let firm_name = match super::read_firm_name(s).await {
        super::FirmName::Set(name) => Some(name),
        _ => None,
    };
    Some(MemberInvitation {
        firm_name,
        hostname: s.expected_hostname.to_string(),
        name: member.display_name.clone(),
        email: member.email.clone(),
        administrator: admin.display_name.clone(),
        administrator_email: admin.email.clone(),
    })
}

/// Sends one invitation and records the result. The log has neither the name nor the address.
async fn invite(s: &AppState, token: &str, admin: &str, user_id: &str) -> bool {
    let (invitation, mail, store) = (invitation(s, token, admin, user_id).await, s.mail.clone(), s.firm_settings.clone());
    let id = user_id.to_owned();
    tokio::task::spawn_blocking(move || {
        let sent = invitation.zip(mail).is_some_and(|(invitation, mail)| invitation.send(mail.as_ref()));
        if let Some(Err(error)) = store.map(|store| store.record_invite(&id, sent)) {
            log::warn!("the result of an invitation is not saved: {error}");
        }
        sent
    })
    .await
    .unwrap_or(false)
}

/// `POST /app/admin/people/{user_id}/invite`
pub async fn send_invite(State(s): State<AppState>, Path(user_id): Path<String>, headers: HeaderMap) -> Response {
    if !valid_id(&user_id) {
        return missing_member(&Shell::guest());
    }
    let (token, admin) = match admin_post_by(&s, &headers).await {
        Ok(admin) => admin,
        Err(response) => return *response,
    };
    let shell = admin_shell(&s).await;
    if let Err(response) = load_member(&s, &shell, &token, &user_id).await {
        return *response;
    }
    let done = if invite(&s, &token, &admin, &user_id).await { "invite_sent" } else { "invite_failed" };
    redirect(&format!("/app/admin/people/{user_id}?done={done}"))
}

/// The invitation of one member: its state, a button to send it, and the text for a person who sends it another way.
async fn invite_section(s: &AppState, token: &str, admin: &str, member: &Member, id_e: &str) -> String {
    if !member.active {
        return String::new();
    }
    let invites = super::read_firm_settings(s).await.map(|s| s.member_invites).unwrap_or_default();
    let waits = invites.iter().any(|invite| invite.user_id == member.id);
    let state = if waits { format!("<p>{}</p>", member_state(member, &invites)) } else { String::new() };
    let send = if s.mail_on() {
        let label = if waits { "Send again" } else { "Send invitation" };
        format!("<form method=\"post\" action=\"/app/admin/people/{id_e}/invite\"><p>{}</p></form>", Button::soft(label).submit())
    } else {
        "<p>Email is not set up, so Linchpin cannot send an invitation. <a href=\"/app/admin/email\">Open Email</a></p>".to_owned()
    };
    let copy = match invitation(s, token, admin, &member.id).await {
        Some(invitation) => format!(
            "<details class=\"reveal\"><summary>Show the text</summary>{}</details>",
            field(
                "invite-text",
                "Invitation",
                &format!("<textarea id=\"invite-text\" readonly rows=\"11\">\n{}</textarea>", html_escape(&invitation.text())),
                "<p class=\"muted\">Copy this text to send it yourself. It has no secret.</p>"
            )
        ),
        None => String::new(),
    };
    format!(
        "<section class=\"card\" aria-labelledby=\"h-invite\"><h2 id=\"h-invite\">Invitation</h2>{state}\
         <p>The email tells {} how to sign in.</p>{send}{copy}</section>",
        html_escape(&member.display_name)
    )
}

fn redirect(location: &str) -> Response {
    (StatusCode::SEE_OTHER, [(header::LOCATION, location)]).into_response()
}

// ── GET /app/admin/people/{user_id} ──────────────────────────────────────────

pub async fn record(State(s): State<AppState>, Path(user_id): Path<String>, headers: HeaderMap, Query(q): Query<DoneQuery>) -> Response {
    if !valid_id(&user_id) {
        return missing_member(&Shell::guest());
    }
    let (token, admin) = match admin_gate(&s, &headers).await {
        Ok(admin) => admin,
        Err(r) => return *r,
    };
    let shell = admin_shell(&s).await.signed_in(&token);
    let m = match members_or_503(&s, &shell) {
        Ok(m) => m,
        Err(r) => return *r,
    };
    let (member, links, passkeys, draft_links, draft_enabled) = tokio::join!(
        load_member(&s, &shell, &token, &user_id),
        read_member(&m, &token, &user_id, |m, session, id| m.links(session, id)),
        read_member(&m, &token, &user_id, |m, session, id| m.passkeys(session, id)),
        read_member(&m, &token, &user_id, |m, session, id| m.draft_links(session, id)),
        super::plugins::draft_enabled(&s, &token),
    );
    let member = match member {
        Ok(member) => member,
        Err(response) => return *response,
    };
    let links = match links {
        Ok(links) => links,
        Err(e) => return members_error(e, &shell),
    };
    let passkeys = match passkeys {
        Ok(passkeys) => passkeys,
        Err(e) => return members_error(e, &shell),
    };

    let status_msg = done_html(q.done.as_deref());

    let id_e = html_escape(&user_id);
    let name_e = html_escape(&member.display_name);
    let email_e = html_escape(&member.email);

    let share_section = share_section(s.share_management.clone(), &token, &user_id, &id_e, From::read(q.from.as_deref())).await;

    let role_section = role_section(member.is_admin, &id_e, &name_e);
    let invite_section = invite_section(&s, &token, &admin, &member, &id_e).await;

    // State section.
    let (state_label, state_action, state_confirm) =
        if member.active { ("Active", "Disable member", "action=disable") } else { ("Disabled", "Re-enable member", "action=enable") };
    let state_section = format!(
        "<section class=\"card\" aria-labelledby=\"h-state\">\
         <h2 id=\"h-state\">State</h2>\
         <p>Current state: <strong>{state_label}</strong></p>\
         <p><a href=\"/app/admin/people/{id_e}/state/confirm?{state_confirm}\">{state_action}</a></p>\
         </section>"
    );

    let passkeys_section = passkeys_section(&passkeys, &id_e);

    // Recovery section.
    let recovery_section = format!(
        "<section class=\"card\" aria-labelledby=\"h-recovery\">\
         <h2 id=\"h-recovery\">Recovery</h2>\
         <p>Issue a one-time recovery code for this member. Show the code to them once; it cannot be retrieved later.</p>\
         <form method=\"post\" action=\"/app/admin/people/{id_e}/recovery\">\
         <p>{issue_recovery_code}</p>\
         </form>\
         </section>",
        issue_recovery_code = Button::soft("Issue recovery code").submit()
    );

    // Sign links section. Build a list of all members for the grant form.
    // shortcut: we don't load the full member list here; grant uses a free-text ID field for now,
    //   when it is acceptable to add a member select once member list is available on this page.
    let links_section = format!(
        "<section class=\"card\" aria-labelledby=\"h-links\">\
         <h2 id=\"h-links\">Sign links</h2>\
         <p>Members who may act for {name_e}.</p>\
         {link_list}\
         <form method=\"post\" action=\"/app/admin/people/{id_e}/links/grant\">\
         {caller}\
         <p>{grant_sign_link}</p>\
         </form>\
         </section>",
        link_list = if links.is_empty() { empty("No sign links.") } else { link_table(LinkKind::Sign, &id_e, &links) },
        caller = caller_field("grant-caller"),
        grant_sign_link = Button::soft("Grant sign link").submit()
    );

    let draft_section = draft_section(draft_links, draft_enabled, &id_e, &name_e);

    let body = format!(
        "<h1>People: {name_e}</h1>\
         <p class=\"muted\">{email_e}</p>\
         {status_msg}\
         <p><a href=\"/app/admin/people\">Back to People</a></p>\
          {invite_section}{role_section}{state_section}{passkeys_section}{recovery_section}{links_section}{draft_section}{share_section}"
    );
    page(StatusCode::OK, &format!("People: {name_e}"), "/app/admin/people", &shell, &body)
}

/// Removing admin goes through a confirm page; promoting stays direct.
fn role_section(is_admin: bool, id_e: &str, name_e: &str) -> String {
    if is_admin {
        format!(
            "<section class=\"card\" aria-labelledby=\"h-role\">\
             <h2 id=\"h-role\">Role</h2>\
             <p>{name_e} is an <strong>Administrator</strong>.</p>\
             <p><a href=\"/app/admin/people/{id_e}/role/confirm?is_admin=0\">Change to Staff</a></p>\
             </section>"
        )
    } else {
        format!(
            "<section class=\"card\" aria-labelledby=\"h-role\">\
             <h2 id=\"h-role\">Role</h2>\
             <form method=\"post\" action=\"/app/admin/people/{id_e}/role\">\
             <p>{name_e} is <strong>Staff</strong>.</p>\
             <input type=\"hidden\" name=\"is_admin\" value=\"1\">\
             <p>{make_administrator}</p>\
             </form>\
             </section>",
            make_administrator = Button::soft("Make administrator").submit()
        )
    }
}

/// Removal goes through a confirm page.
fn passkeys_section(passkeys: &[MemberPasskey], id_e: &str) -> String {
    let list = if passkeys.is_empty() {
        empty("No passkeys.")
    } else {
        let rows = passkeys.iter().map(|p| {
            let rp_e = html_escape(&p.rp_id);
            let pid_e = html_escape(&p.id);
            let remove = format!(
                "<a href=\"/app/admin/people/{id_e}/passkeys/{pid_e}/confirm\" class=\"row-action\" aria-label=\"Remove the passkey for {rp_e}\">Remove</a>"
            );
            vec![rp_e, remove]
        });
        table("h-passkeys", &[Column::Name("Relying party"), Column::Actions("Actions")], rows)
    };
    format!("<section class=\"card\" aria-labelledby=\"h-passkeys\"><h2 id=\"h-passkeys\">Passkeys</h2>{list}</section>")
}

/// A failed Share read must not hide the rest of the member page.
async fn share_section(share: Option<Arc<dyn ShareManagement>>, token: &str, user_id: &str, id_e: &str, from: From) -> String {
    let back = from.back("sharing");
    let origin = if from == From::Onboarding { "&amp;from=onboarding" } else { "" };
    let content = match share {
        None => Message::info("Share sender management is not configured.").to_string(),
        Some(share) => match owned_sender(share.clone(), token, user_id, None).await {
            Err(_) => Message::info("Share sender management is unavailable. Auth member data remains available.").to_string(),
            Ok(None) => format!(
                "<p>This member is not a Share sender.</p><p><a href=\"/app/admin/people/{id_e}/share/sender/confirm?action=add{origin}\">Add Share sender</a></p>"
            ),
            Ok(Some(sender)) if sender.disabled_at.is_some() => format!(
                "<p>Share sender is <strong>Disabled</strong>.</p><p><a href=\"/app/admin/people/{id_e}/share/sender/confirm?action=enable{origin}&amp;sender_id={}\">Enable Share sender</a></p>",
                html_escape(&sender.sender_id)
            ),
            Ok(Some(sender)) => {
                let sender_id = html_escape(&sender.sender_id);
                let session = Secret::from_string(token.to_owned());
                let devices = match share_call(move || share.devices(session, &sender.sender_id)).await {
                    Ok(devices) => share_device_table(&devices, id_e),
                    Err(_) => Message::info("Share devices are unavailable.").to_string(),
                };
                format!(
                    "<p>Share sender is <strong>Enabled</strong>.</p>\
                     <p><a href=\"/app/admin/people/{id_e}/share/sender/confirm?action=disable&amp;sender_id={sender_id}\">Disable Share sender</a></p>\
                     <p><a href=\"/app/admin/people/{id_e}/share/code/confirm?sender_id={sender_id}\">Issue enrolment code</a></p>\
                     <h3>Share devices</h3>{devices}"
                )
            }
        },
    };
    format!("<section class=\"card\" aria-labelledby=\"h-share\"><h2 id=\"h-share\">Share</h2>{back}{content}</section>")
}

fn share_device_table(devices: &[ShareDevice], id_e: &str) -> String {
    if devices.is_empty() {
        return empty("No Share devices.");
    }
    let rows = devices.iter().map(|device| {
        let name = html_escape(&device.name);
        let (state, action) = if device.revoked_at.is_some() {
            (state_html("Revoked", Icon::Cross, Tone::Plain), String::new())
        } else {
            let revoke = format!(
                "<a aria-label=\"Revoke active Share device {name}\" class=\"row-action\" href=\"/app/admin/people/{id_e}/share/devices/{}/confirm\">Revoke</a>",
                html_escape(&device.device_id)
            );
            (state_html("Active", Icon::Check, Tone::Good), revoke)
        };
        vec![name, state, action]
    });
    table("h-share", &[Column::Name("Device"), Column::State("State"), Column::Actions("Actions")], rows)
}

/// Empty when Draft is not enabled and there is no link to revoke. A failed read must not hide the rest of the member page.
fn draft_section(links: Result<Vec<MemberLink>, AuthError>, draft_enabled: Option<bool>, id_e: &str, name_e: &str) -> String {
    let content = match links {
        Err(_) => Message::info("Draft access cannot be read. Try again later.").to_string(),
        Ok(links) if links.is_empty() && draft_enabled == Some(false) => return String::new(),
        Ok(links) => {
            let list = if links.is_empty() { empty("No Draft access.") } else { link_table(LinkKind::Draft, id_e, &links) };
            // The grant form opens the warning page; it changes nothing.
            let grant = if draft_enabled == Some(true) {
                format!(
                    "<p>They must also have access to the Draft plugin.</p>\
                     <form method=\"get\" action=\"/app/admin/people/{id_e}/draft-links/grant/confirm\">\
                     {caller}\
                     <p>{review_draft_access}</p>\
                     </form>",
                    caller = caller_field("draft-caller"),
                    review_draft_access = Button::soft("Review Draft access").submit()
                )
            } else {
                "<p>Draft is not enabled, or its status cannot be read. You can revoke access. You cannot grant new access here.</p>".to_owned()
            };
            format!("<p>Members who may open all of {name_e}’s client files in Draft.</p>{list}{grant}")
        }
    };
    format!("<section class=\"card\" aria-labelledby=\"h-draft-links\"><h2 id=\"h-draft-links\">Draft access</h2>{content}</section>")
}

/// The ID of the member who gets the access.
fn caller_field(id: &str) -> String {
    field(
        id,
        "Caller member ID (32 hex chars)",
        &format!("<input id=\"{id}\" name=\"caller_id\" type=\"text\" required maxlength=\"32\" pattern=\"[0-9a-f]{{32}}\" autocomplete=\"off\">"),
        "",
    )
}

fn link_table(kind: LinkKind, id_e: &str, links: &[MemberLink]) -> String {
    let path = kind.path();
    let rows = links.iter().map(|l| {
        let name = html_escape(&l.display_name);
        let revoke = format!(
            "<a href=\"/app/admin/people/{id_e}/{path}/confirm?caller_id={}\" class=\"row-action\" aria-label=\"Revoke the access of {name}\">Revoke</a>",
            html_escape(&l.caller_id)
        );
        vec![name, html_escape(&l.email), revoke]
    });
    table(&format!("h-{path}"), &[Column::Name("Member"), Column::Detail("Email"), Column::Actions("Actions")], rows)
}

// ── Confirm pages (destructive actions) ──────────────────────────────────────

#[derive(Deserialize)]
pub struct ConfirmQuery {
    action: Option<String>,
}

pub async fn state_confirm(State(s): State<AppState>, Path(user_id): Path<String>, headers: HeaderMap, Query(q): Query<ConfirmQuery>) -> Response {
    if !valid_id(&user_id) {
        return missing_member(&Shell::guest());
    }
    let token = match admin_gate(&s, &headers).await {
        Ok((token, _)) => token,
        Err(response) => return *response,
    };
    let (action, active, effect, label) = match q.action.as_deref() {
        Some("disable") => ("disable", false, "The member cannot sign in until re-enabled.", "Disable member"),
        Some("enable") => ("enable", true, "The member will be able to sign in again.", "Re-enable member"),
        _ => return (StatusCode::BAD_REQUEST, "invalid member state action").into_response(),
    };
    let shell = admin_shell(&s).await;
    let member = match load_member(&s, &shell, &token, &user_id).await {
        Ok(member) => member,
        Err(response) => return *response,
    };
    if member.active == active {
        return confirm_refused(&shell);
    }
    let Some(confirm) = mint_confirm("state", &user_id, action, &token) else {
        return members_error(AuthError::Unavailable, &shell);
    };
    let id_e = html_escape(&user_id);
    let (from, to) = if active { ("Disabled", "Active") } else { ("Active", "Disabled") };
    let fields = format!("<input type=\"hidden\" name=\"action\" value=\"{action}\">");
    let form = confirm_form(&format!("/app/admin/people/{id_e}/state"), &fields, &confirm, label, &format!("/app/admin/people/{id_e}"));
    let body = format!(
        "<h1>Confirm state change</h1>{}<p>State: <strong>{from} → {to}</strong></p><p>{effect}</p>{form}",
        member_identity("Member", &member)
    );
    page(StatusCode::OK, "Confirm", "/app/admin/people", &shell, &body)
}

pub async fn role_confirm(State(s): State<AppState>, Path(user_id): Path<String>, headers: HeaderMap) -> Response {
    if !valid_id(&user_id) {
        return missing_member(&Shell::guest());
    }
    let token = match admin_gate(&s, &headers).await {
        Ok((token, _)) => token,
        Err(response) => return *response,
    };
    let shell = admin_shell(&s).await;
    let member = match load_member(&s, &shell, &token, &user_id).await {
        Ok(member) => member,
        Err(response) => return *response,
    };
    if !member.is_admin || !member.active {
        return confirm_refused(&shell);
    }
    let Some(confirm) = mint_confirm("role", &user_id, "0", &token) else {
        return members_error(AuthError::Unavailable, &shell);
    };
    let id_e = html_escape(&user_id);
    let form = confirm_form(
        &format!("/app/admin/people/{id_e}/role"),
        "<input type=\"hidden\" name=\"is_admin\" value=\"0\">",
        &confirm,
        "Change to Staff",
        &format!("/app/admin/people/{id_e}"),
    );
    let body = format!(
        "<h1>Confirm role change</h1>{}<p>Role: <strong>Administrator → Staff</strong></p><p>This member loses access to administration.</p><p>You cannot remove or disable the last active administrator. Make another member an administrator first.</p>{form}",
        member_identity("Member", &member)
    );
    page(StatusCode::OK, "Confirm", "/app/admin/people", &shell, &body)
}

#[derive(Deserialize)]
pub struct LinkConfirmQuery {
    caller_id: String,
}

pub async fn link_confirm(
    State(s): State<AppState>,
    Path(owner_id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<LinkConfirmQuery>,
) -> Response {
    link_revoke_page(LinkKind::Sign, s, owner_id, headers, q).await
}

pub async fn draft_link_confirm(
    State(s): State<AppState>,
    Path(owner_id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<LinkConfirmQuery>,
) -> Response {
    link_revoke_page(LinkKind::Draft, s, owner_id, headers, q).await
}

async fn link_revoke_page(kind: LinkKind, s: AppState, owner_id: String, headers: HeaderMap, q: LinkConfirmQuery) -> Response {
    let noun = match kind {
        LinkKind::Sign => "sign link",
        LinkKind::Draft => "Draft access",
    };
    if !valid_id(&owner_id) || !valid_id(&q.caller_id) {
        return page(
            StatusCode::NOT_FOUND,
            "People",
            "admin",
            &Shell::guest(),
            &format!("<h1>Not found</h1><p>That {noun} does not exist.</p><p><a href=\"/app/admin/people\">Back to People</a></p>"),
        );
    }
    let token = match admin_gate(&s, &headers).await {
        Ok((token, _)) => token,
        Err(response) => return *response,
    };
    let shell = admin_shell(&s).await;
    let owner = match load_member(&s, &shell, &token, &owner_id).await {
        Ok(member) => member,
        Err(response) => return *response,
    };
    let members = match members_or_503(&s, &shell) {
        Ok(members) => members,
        Err(response) => return *response,
    };
    let caller = match find_link(kind, &members, &token, &owner_id, &q.caller_id).await {
        Ok(Some(link)) => link,
        Ok(None) => return members_error(AuthError::NotFound, &shell),
        Err(error) => return members_error(error, &shell),
    };
    let Some(confirm) = mint_confirm(kind.revoke_action(), &owner_id, &q.caller_id, &token) else {
        return members_error(AuthError::Unavailable, &shell);
    };
    let owner_e = html_escape(&owner.display_name);
    let id_e = html_escape(&owner_id);
    let caller_e = html_escape(&q.caller_id);
    let fields = format!("<input type=\"hidden\" name=\"caller_id\" value=\"{caller_e}\">");
    let form = confirm_form(
        &format!("/app/admin/people/{id_e}/{}/revoke", kind.path()),
        &fields,
        &confirm,
        &format!("Revoke {noun}"),
        &format!("/app/admin/people/{id_e}"),
    );
    let effect = match kind {
        LinkKind::Sign => format!("This member can no longer act for {owner_e}."),
        LinkKind::Draft => format!("This member can no longer open {owner_e}’s client files in Draft."),
    };
    let body = format!(
        "<h1>Confirm revoke {noun}</h1>{}<p>Caller: <strong>{}</strong> ({})</p><p>State: <strong>Active → Revoked</strong></p><p>{effect}</p>{form}",
        member_identity("Owner", &owner),
        html_escape(&caller.display_name),
        html_escape(&caller.email)
    );
    page(StatusCode::OK, "Confirm", "/app/admin/people", &shell, &body)
}

/// The all-client-files warning. It changes nothing; only its form can grant Draft access.
pub async fn draft_grant_confirm(
    State(s): State<AppState>,
    Path(owner_id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<LinkConfirmQuery>,
) -> Response {
    if !valid_id(&owner_id) || !valid_id(&q.caller_id) {
        return missing_member(&Shell::guest());
    }
    let token = match admin_gate(&s, &headers).await {
        Ok((token, _)) => token,
        Err(response) => return *response,
    };
    let shell = admin_shell(&s).await;
    let owner = match load_member(&s, &shell, &token, &owner_id).await {
        Ok(member) => member,
        Err(response) => return *response,
    };
    let caller = match load_member(&s, &shell, &token, &q.caller_id).await {
        Ok(member) => member,
        Err(response) => return *response,
    };
    let id_e = html_escape(&owner_id);
    let refusal = if owner_id == q.caller_id {
        Some("You cannot give members Draft access to themselves.")
    } else if !owner.active || !caller.active {
        Some("Both members must be active.")
    } else {
        None
    };
    if let Some(refusal) = refusal {
        let body = format!(
            "<h1>Cannot grant Draft access</h1>{message}<p><a href=\"/app/admin/people/{id_e}\">Back to {}</a></p>",
            html_escape(&owner.display_name),
            message = Message::warn(refusal)
        );
        return page(StatusCode::BAD_REQUEST, "People", "admin", &shell, &body);
    }
    let Some(confirm) = mint_confirm(DRAFT_GRANT, &owner_id, &q.caller_id, &token) else {
        return members_error(AuthError::Unavailable, &shell);
    };
    let owner_e = html_escape(&owner.display_name);
    let caller_e = html_escape(&caller.display_name);
    let fields = format!("<input type=\"hidden\" name=\"caller_id\" value=\"{}\">", html_escape(&q.caller_id));
    let form = confirm_form(
        &format!("/app/admin/people/{id_e}/draft-links/grant"),
        &fields,
        &confirm,
        "Grant Draft access",
        &format!("/app/admin/people/{id_e}"),
    );
    let body = format!(
        "<h1>Confirm Draft access</h1>{}{}\
         <p><strong>If you confirm, {caller_e} can open, change and delete all of {owner_e}’s client files in Draft, now and later.</strong></p>\
         <p>{caller_e} must also have access to the Draft plugin.</p>\
         <p>This includes files that {owner_e} adds in the future. You cannot limit this access to one client or one matter.</p>\
         <p>Access continues until you revoke it. It stops while either member is disabled, and returns when that member is enabled again.</p>{form}",
        member_identity("Owner", &owner),
        member_identity("Caller", &caller)
    );
    page(StatusCode::OK, "Confirm", "admin", &shell, &body)
}

// ── POST /app/admin/people/{id}/role ─────────────────────────────────────────

#[derive(Deserialize)]
pub struct RoleForm {
    is_admin: String,
    confirm: Option<String>,
}

pub async fn set_role(State(s): State<AppState>, Path(user_id): Path<String>, headers: HeaderMap, Form(form): Form<RoleForm>) -> Response {
    if !valid_id(&user_id) {
        return missing_member(&Shell::guest());
    }
    let token = match admin_post(&s, &headers).await {
        Ok(token) => token,
        Err(response) => return *response,
    };
    let shell = admin_shell(&s).await;
    let is_admin = match form.is_admin.as_str() {
        "1" => true,
        "0" => false,
        _ => return (StatusCode::BAD_REQUEST, "invalid member role").into_response(),
    };
    if !is_admin {
        if !form.confirm.as_deref().is_some_and(|confirm| spend_confirm(confirm, "role", &user_id, "0", &token)) {
            return confirm_refused(&shell);
        }
        match load_member(&s, &shell, &token, &user_id).await {
            Ok(member) if member.is_admin && member.active => {}
            Ok(_) => return confirm_refused(&shell),
            Err(response) => return *response,
        }
    }
    let members = match members_or_503(&s, &shell) {
        Ok(members) => members,
        Err(response) => return *response,
    };
    let session = Secret::from_string(token);
    let uid = user_id.clone();
    changed(auth_call(move || members.set_admin(&session, &uid, is_admin)).await, &user_id, "role_saved", &shell)
}

// ── POST /app/admin/people/{id}/state ────────────────────────────────────────

#[derive(Deserialize)]
pub struct StateForm {
    action: String,
    confirm: Option<String>,
}

pub async fn set_state(State(s): State<AppState>, Path(user_id): Path<String>, headers: HeaderMap, Form(form): Form<StateForm>) -> Response {
    if !valid_id(&user_id) {
        return missing_member(&Shell::guest());
    }
    let token = match admin_post(&s, &headers).await {
        Ok(token) => token,
        Err(response) => return *response,
    };
    let shell = admin_shell(&s).await;
    let active = match form.action.as_str() {
        "enable" => true,
        "disable" => false,
        _ => return (StatusCode::BAD_REQUEST, "invalid member state action").into_response(),
    };
    if !form.confirm.as_deref().is_some_and(|confirm| spend_confirm(confirm, "state", &user_id, &form.action, &token)) {
        return confirm_refused(&shell);
    }
    match load_member(&s, &shell, &token, &user_id).await {
        Ok(member) if member.active != active => {}
        Ok(_) => return confirm_refused(&shell),
        Err(response) => return *response,
    }
    let members = match members_or_503(&s, &shell) {
        Ok(members) => members,
        Err(response) => return *response,
    };
    let session = Secret::from_string(token);
    let uid = user_id.clone();
    changed(auth_call(move || members.set_active(&session, &uid, active)).await, &user_id, "state_saved", &shell)
}

#[derive(Deserialize)]
pub struct ConfirmForm {
    confirm: Option<String>,
}

// ── Passkey removal: confirm page and POST ───────────────────────────────────

pub async fn passkey_confirm(State(s): State<AppState>, Path((user_id, passkey_id)): Path<(String, String)>, headers: HeaderMap) -> Response {
    if !valid_id(&user_id) || !valid_id(&passkey_id) {
        return missing_member(&Shell::guest());
    }
    let token = match admin_gate(&s, &headers).await {
        Ok((token, _)) => token,
        Err(response) => return *response,
    };
    let shell = admin_shell(&s).await;
    let member = match load_member(&s, &shell, &token, &user_id).await {
        Ok(member) => member,
        Err(response) => return *response,
    };
    let members = match members_or_503(&s, &shell) {
        Ok(members) => members,
        Err(response) => return *response,
    };
    let passkey = match find_passkey(&members, &token, &user_id, &passkey_id).await {
        Ok(Some(passkey)) => passkey,
        Ok(None) => return members_error(AuthError::NotFound, &shell),
        Err(error) => return members_error(error, &shell),
    };
    let Some(confirm) = mint_confirm("passkey", &user_id, &passkey_id, &token) else {
        return members_error(AuthError::Unavailable, &shell);
    };
    let id_e = html_escape(&user_id);
    let pid_e = html_escape(&passkey_id);
    let form = confirm_form(
        &format!("/app/admin/people/{id_e}/passkeys/{pid_e}/remove"),
        "",
        &confirm,
        "Remove passkey",
        &format!("/app/admin/people/{id_e}"),
    );
    let body = format!(
        "<h1>Confirm passkey removal</h1>{}<p>Passkey: <strong>{}</strong></p><p><code>{pid_e}</code></p><p>State: <strong>Registered → Removed</strong></p><p>This is permanent: the member must register a new passkey to sign in with it.</p>{form}",
        member_identity("Member", &member),
        html_escape(&passkey.rp_id)
    );
    page(StatusCode::OK, "Confirm", "/app/admin/people", &shell, &body)
}

pub async fn remove_passkey(
    State(s): State<AppState>,
    Path((user_id, passkey_id)): Path<(String, String)>,
    headers: HeaderMap,
    Form(form): Form<ConfirmForm>,
) -> Response {
    if !valid_id(&user_id) || !valid_id(&passkey_id) {
        return missing_member(&Shell::guest());
    }
    let token = match admin_post(&s, &headers).await {
        Ok(token) => token,
        Err(response) => return *response,
    };
    let shell = admin_shell(&s).await;
    if !form.confirm.as_deref().is_some_and(|confirm| spend_confirm(confirm, "passkey", &user_id, &passkey_id, &token)) {
        return confirm_refused(&shell);
    }
    let members = match members_or_503(&s, &shell) {
        Ok(members) => members,
        Err(response) => return *response,
    };
    match find_passkey(&members, &token, &user_id, &passkey_id).await {
        Ok(Some(_)) => {}
        Ok(None) => return confirm_refused(&shell),
        Err(error) => return members_error(error, &shell),
    }
    let session = Secret::from_string(token);
    let uid = user_id.clone();
    changed(auth_call(move || members.remove_passkey(&session, &passkey_id)).await, &uid, "passkey_removed", &shell)
}

// ── POST /app/admin/people/{id}/recovery ────────────────────────────────────

pub async fn recovery(State(s): State<AppState>, Path(user_id): Path<String>, headers: HeaderMap) -> Response {
    if !valid_id(&user_id) {
        return missing_member(&Shell::guest());
    }
    let token = match admin_post(&s, &headers).await {
        Ok(token) => token,
        Err(response) => return *response,
    };
    let shell = admin_shell(&s).await;
    let m = match members_or_503(&s, &shell) {
        Ok(m) => m,
        Err(r) => return *r,
    };
    let session = Secret::from_string(token);
    match auth_call(move || m.recovery(&session, &user_id)).await {
        Ok(code) => one_time_code_page("Recovery code", code.expose(), "/app/admin/people"),
        Err(e) => members_error(e, &shell),
    }
}

#[derive(Deserialize)]
pub struct ShareSenderForm {
    from: Option<String>,
    action: String,
    sender_id: Option<String>,
    confirm: Option<String>,
}

pub async fn share_sender(State(s): State<AppState>, Path(user_id): Path<String>, headers: HeaderMap, Form(form): Form<ShareSenderForm>) -> Response {
    if !valid_id(&user_id) {
        return missing_member(&Shell::guest());
    }
    let token = match admin_post(&s, &headers).await {
        Ok(token) => token,
        Err(response) => return *response,
    };
    let shell = admin_shell(&s).await;
    let Some(share) = s.share_management.clone() else { return share_error(ShareManagementError::Unavailable, &shell) };
    let member = match load_member(&s, &shell, &token, &user_id).await {
        Ok(member) => member,
        Err(response) => return *response,
    };
    let action = form.action;
    if !matches!(action.as_str(), "add" | "enable" | "disable") {
        return share_error(ShareManagementError::Invalid, &shell);
    }
    let target = form.sender_id.unwrap_or_default();
    if action == "add" && !target.is_empty() {
        return (StatusCode::BAD_REQUEST, "invalid Share sender target").into_response();
    }
    if action != "add" && !valid_share_id(&target, "snd_") {
        return share_error(ShareManagementError::Invalid, &shell);
    }
    let sender = match owned_sender(share.clone(), &token, &user_id, (action != "add").then_some(target.as_str())).await {
        Ok(sender) => sender,
        Err(error) => return share_error(error, &shell),
    };
    let current = match (action.as_str(), sender.as_ref()) {
        ("add", None) => Some("add_absent"),
        ("add", Some(sender)) if sender.disabled_at.is_some() => Some("add_disabled"),
        ("enable", Some(sender)) if sender.disabled_at.is_some() => Some("enable"),
        ("disable", Some(sender)) if sender.disabled_at.is_none() => Some("disable"),
        _ => None,
    };
    let confirmed = form.confirm.as_deref().is_some_and(|confirm| spend_confirm(confirm, current.unwrap_or(&action), &user_id, &target, &token));
    if !confirmed {
        return confirm_refused(&shell);
    }
    let Some(current) = current else {
        if sender.is_none() && action != "add" {
            return share_error(ShareManagementError::NotFound, &shell);
        }
        return confirm_refused(&shell);
    };
    let share_user_id = user_id.clone();
    let name = member.display_name;
    let result = share_call(move || match current {
        "add_absent" | "add_disabled" => match share.add_sender(Secret::from_string(token.clone()), &share_user_id, &name) {
            Ok(ShareAdd::Created) => Ok(()),
            Ok(ShareAdd::Disabled(sender_id)) => share.enable_sender(Secret::from_string(token), &sender_id),
            Err(error) => Err(error),
        },
        "enable" => share.enable_sender(Secret::from_string(token), &target),
        _ => share.disable_sender(Secret::from_string(token), &target),
    })
    .await;
    match result {
        Ok(()) if From::read(form.from.as_deref()) == From::Onboarding => redirect("/app/admin/onboarding?done=share_sender_saved"),
        Ok(()) => redirect(&member_done(&user_id, "share_sender_saved")),
        Err(error) => share_error(error, &shell),
    }
}

#[derive(Deserialize)]
pub struct ShareSenderConfirmQuery {
    from: Option<String>,
    action: Option<String>,
    sender_id: Option<String>,
}

pub async fn share_sender_confirm(
    State(s): State<AppState>,
    Path(user_id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<ShareSenderConfirmQuery>,
) -> Response {
    if !valid_id(&user_id)
        || !matches!(query.action.as_deref(), Some("add" | "enable" | "disable"))
        || match query.action.as_deref() {
            // add targets the member's own sender; a supplied ID would be displayed and bound but never used.
            Some("add") => query.sender_id.as_deref().is_some_and(|id| !id.is_empty()),
            _ => !query.sender_id.as_deref().is_some_and(|id| valid_share_id(id, "snd_")),
        }
    {
        return missing_member(&Shell::guest());
    }
    let token = match admin_gate(&s, &headers).await {
        Ok((token, _)) => token,
        Err(response) => return *response,
    };
    let shell = admin_shell(&s).await;
    let member = match load_member(&s, &shell, &token, &user_id).await {
        Ok(member) => member,
        Err(response) => return *response,
    };
    let Some(share) = s.share_management.clone() else { return share_error(ShareManagementError::Unavailable, &shell) };
    let sender_id = query.sender_id.as_deref().unwrap_or("");
    let action = query.action.as_deref().unwrap_or_default();
    let sender = match owned_sender(share, &token, &user_id, (action != "add").then_some(sender_id)).await {
        Ok(sender) => sender,
        Err(error) => return share_error(error, &shell),
    };
    let (confirm_action, transition) = match (action, sender.as_ref()) {
        ("add", None) => ("add_absent", "Not a Share sender → Enabled"),
        ("add", Some(sender)) if sender.disabled_at.is_some() => ("add_disabled", "Disabled → Enabled"),
        ("enable", Some(sender)) if sender.disabled_at.is_some() => ("enable", "Disabled → Enabled"),
        ("disable", Some(sender)) if sender.disabled_at.is_none() => ("disable", "Enabled → Disabled"),
        ("enable" | "disable", None) => return share_error(ShareManagementError::NotFound, &shell),
        _ => return confirm_refused(&shell),
    };
    let Some(confirm) = mint_confirm(confirm_action, &user_id, sender_id, &token) else {
        return share_error(ShareManagementError::Unavailable, &shell);
    };
    let (heading, effect, button) = match action {
        "add" => (
            "Confirm Share sender add",
            "This member will be able to create Share links. If their sender was previously disabled, this re-enables it and retires all existing Share devices and pending enrolment codes. The member must enrol a device again.",
            "Add Share sender",
        ),
        "enable" => (
            "Confirm Share sender enable",
            "This retires all existing Share devices and pending enrolment codes. The member must enrol a device again.",
            "Enable Share sender",
        ),
        _ => (
            "Confirm Share sender disable",
            "This member can no longer create Share links. Existing Share devices remain enrolled until revoked.",
            "Disable Share sender",
        ),
    };
    let user_e = html_escape(&user_id);
    let sender_e = html_escape(sender_id);
    let fields = format!("<input type=\"hidden\" name=\"action\" value=\"{action}\"><input type=\"hidden\" name=\"sender_id\" value=\"{sender_e}\">");
    let from = From::read(query.from.as_deref());
    let cancel = match from {
        From::Page => format!("/app/admin/people/{user_e}"),
        From::Onboarding => "/app/admin/onboarding?step=sharing#step-sharing".to_owned(),
    };
    let form = confirm_form(&format!("/app/admin/people/{user_e}/share/sender"), &(fields + from.field()), &confirm, button, &cancel);
    let sender_detail = if sender_e.is_empty() { String::new() } else { format!("<p>Share sender: <strong>{sender_e}</strong></p>") };
    let body = format!(
        "<h1>{heading}</h1>{}{sender_detail}<p>State: <strong>{transition}</strong></p><p>{effect}</p>{form}",
        member_identity("Member", &member)
    );
    page(StatusCode::OK, "Confirm", "/app/admin/people", &shell, &body)
}

#[derive(Deserialize)]
pub struct ShareCodeForm {
    sender_id: String,
    confirm: Option<String>,
}

pub async fn share_code_confirm(
    State(s): State<AppState>,
    Path(user_id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<ShareSenderConfirmQuery>,
) -> Response {
    let Some(sender_id) = query.sender_id.as_deref().filter(|id| valid_share_id(id, "snd_")) else {
        return missing_member(&Shell::guest());
    };
    let session = match admin_gate(&s, &headers).await {
        Ok((token, _)) => token,
        Err(response) => return *response,
    };
    let shell = admin_shell(&s).await;
    let Some(confirm) = mint_confirm("code", &user_id, sender_id, &session) else { return share_error(ShareManagementError::Unavailable, &shell) };
    let user_e = html_escape(&user_id);
    let sender_e = html_escape(sender_id);
    page(
        StatusCode::OK,
        "Confirm",
        "admin",
        &shell,
        &format!(
            "<h1>Confirm Share enrolment code</h1><p>This issues a new code. Show it to the member once; it cannot be retrieved later.</p><form method=\"post\" action=\"/app/admin/people/{user_e}/share/code\"><input type=\"hidden\" name=\"sender_id\" value=\"{sender_e}\"><input type=\"hidden\" name=\"confirm\" value=\"{}\"><p>{issue_enrolment_code} <a href=\"/app/admin/people/{user_e}\">Cancel</a></p></form>",
            html_escape(&confirm),
            issue_enrolment_code = Button::main("Issue enrolment code").submit()
        ),
    )
}

pub async fn share_code(State(s): State<AppState>, Path(user_id): Path<String>, headers: HeaderMap, Form(form): Form<ShareCodeForm>) -> Response {
    if !valid_id(&user_id) || !valid_share_id(&form.sender_id, "snd_") {
        return missing_member(&Shell::guest());
    }
    let token = match admin_post(&s, &headers).await {
        Ok(token) => token,
        Err(response) => return *response,
    };
    let shell = admin_shell(&s).await;
    let Some(share) = s.share_management.clone() else { return share_error(ShareManagementError::Unavailable, &shell) };
    match owned_sender(share.clone(), &token, &user_id, Some(&form.sender_id)).await {
        Ok(Some(_)) => {}
        Ok(None) => return share_error(ShareManagementError::NotFound, &shell),
        Err(error) => return share_error(error, &shell),
    }
    if !form.confirm.as_deref().is_some_and(|c| spend_confirm(c, "code", &user_id, &form.sender_id, &token)) {
        return confirm_refused(&shell);
    }
    let sender = form.sender_id;
    match share_call(move || share.enrolment_code(Secret::from_string(token), &sender)).await {
        Ok(code) => one_time_code_page("Share enrolment code", &code.code, &format!("/app/admin/people/{}", html_escape(&user_id))),
        Err(error) => share_error(error, &shell),
    }
}

#[derive(Deserialize)]
pub struct ShareDeviceForm {
    confirm: Option<String>,
}

pub async fn share_device_confirm(State(s): State<AppState>, Path((user_id, device_id)): Path<(String, String)>, headers: HeaderMap) -> Response {
    if !valid_id(&user_id) || !valid_share_id(&device_id, "dev_") {
        return missing_member(&Shell::guest());
    }
    let token = match admin_gate(&s, &headers).await {
        Ok((token, _)) => token,
        Err(response) => return *response,
    };
    let shell = admin_shell(&s).await;
    let member = match load_member(&s, &shell, &token, &user_id).await {
        Ok(member) => member,
        Err(response) => return *response,
    };
    let Some(share) = s.share_management.clone() else { return share_error(ShareManagementError::Unavailable, &shell) };
    let device = match owned_share_device(share, &token, &user_id, &device_id).await {
        Ok(Some(device)) => device,
        Ok(None) => return share_error(ShareManagementError::NotFound, &shell),
        Err(error) => return share_error(error, &shell),
    };
    if device.revoked_at.is_some() {
        return confirm_refused(&shell);
    }
    let Some(confirm) = mint_confirm("revoke", &user_id, &device_id, &token) else { return share_error(ShareManagementError::Unavailable, &shell) };
    let user_e = html_escape(&user_id);
    let device_e = html_escape(&device_id);
    let form = confirm_form(
        &format!("/app/admin/people/{user_e}/share/devices/{device_e}/revoke"),
        "",
        &confirm,
        "Revoke Share device",
        &format!("/app/admin/people/{user_e}"),
    );
    let body = format!(
        "<h1>Confirm Share device revoke</h1>{}<p>Share device: <strong>{}</strong></p><p><code>{device_e}</code></p><p>State: <strong>Active → Revoked</strong></p><p>This device can no longer access Share until enrolled again.</p>{form}",
        member_identity("Member", &member),
        html_escape(&device.name)
    );
    page(StatusCode::OK, "Confirm", "/app/admin/people", &shell, &body)
}

pub async fn revoke_share_device(
    State(s): State<AppState>,
    Path((user_id, device_id)): Path<(String, String)>,
    headers: HeaderMap,
    Form(form): Form<ShareDeviceForm>,
) -> Response {
    if !valid_id(&user_id) || !valid_share_id(&device_id, "dev_") {
        return missing_member(&Shell::guest());
    }
    let token = match admin_post(&s, &headers).await {
        Ok(token) => token,
        Err(response) => return *response,
    };
    let shell = admin_shell(&s).await;
    let Some(share) = s.share_management.clone() else {
        return share_error(ShareManagementError::Unavailable, &shell);
    };
    let device = match owned_share_device(share.clone(), &token, &user_id, &device_id).await {
        Ok(Some(device)) => device,
        Ok(None) => return share_error(ShareManagementError::NotFound, &shell),
        Err(error) => return share_error(error, &shell),
    };
    if !form.confirm.as_deref().is_some_and(|confirm| spend_confirm(confirm, "revoke", &user_id, &device_id, &token)) {
        return confirm_refused(&shell);
    }
    if device.revoked_at.is_some() {
        return confirm_refused(&shell);
    }
    match share_call(move || share.revoke_device(Secret::from_string(token), &device_id)).await {
        Ok(()) => redirect(&member_done(&user_id, "share_device_revoked")),
        Err(error) => share_error(error, &shell),
    }
}

fn missing_member(shell: &Shell) -> Response {
    page(
        StatusCode::NOT_FOUND,
        "People",
        "admin",
        shell,
        "<h1>Not found</h1><p>That member does not exist.</p><p><a href=\"/app/admin/people\">Back to People</a></p>",
    )
}

// ── POST /app/admin/people/{id}/links/grant ───────────────────────────────────

#[derive(Deserialize)]
pub struct GrantForm {
    caller_id: String,
}

pub async fn grant_link(State(s): State<AppState>, Path(owner_id): Path<String>, headers: HeaderMap, Form(form): Form<GrantForm>) -> Response {
    if !valid_id(&owner_id) || !valid_id(&form.caller_id) {
        return missing_member(&Shell::guest());
    }
    let token = match admin_post(&s, &headers).await {
        Ok(token) => token,
        Err(response) => return *response,
    };
    let shell = admin_shell(&s).await;
    let m = match members_or_503(&s, &shell) {
        Ok(m) => m,
        Err(r) => return *r,
    };
    let session = Secret::from_string(token);
    let caller = form.caller_id.clone();
    let oid = owner_id.clone();
    changed(auth_call(move || m.grant_link(&session, &caller, &oid)).await, &owner_id, "link_granted", &shell)
}

// ── POST /app/admin/people/{id}/draft-links/grant ────────────────────────────

#[derive(Deserialize)]
pub struct DraftGrantForm {
    caller_id: String,
    confirm: Option<String>,
}

/// Grants only with the token of the warning page, because the Auth call sends the acknowledgement.
pub async fn grant_draft_link(
    State(s): State<AppState>,
    Path(owner_id): Path<String>,
    headers: HeaderMap,
    Form(form): Form<DraftGrantForm>,
) -> Response {
    if !valid_id(&owner_id) || !valid_id(&form.caller_id) {
        return missing_member(&Shell::guest());
    }
    let token = match admin_post(&s, &headers).await {
        Ok(token) => token,
        Err(response) => return *response,
    };
    let shell = admin_shell(&s).await;
    if !form.confirm.as_deref().is_some_and(|confirm| spend_confirm(confirm, DRAFT_GRANT, &owner_id, &form.caller_id, &token)) {
        return confirm_refused(&shell);
    }
    let members = match members_or_503(&s, &shell) {
        Ok(members) => members,
        Err(response) => return *response,
    };
    let session = Secret::from_string(token);
    let oid = owner_id.clone();
    changed(auth_call(move || members.grant_draft_link(&session, &form.caller_id, &oid)).await, &owner_id, "draft_link_granted", &shell)
}

// ── POST /app/admin/people/{id}/links/revoke and draft-links/revoke ──────────

#[derive(Deserialize)]
pub struct RevokeLinkForm {
    caller_id: String,
    confirm: Option<String>,
}

pub async fn revoke_link(State(s): State<AppState>, Path(owner_id): Path<String>, headers: HeaderMap, Form(form): Form<RevokeLinkForm>) -> Response {
    revoke_kind(LinkKind::Sign, s, owner_id, headers, form).await
}

pub async fn revoke_draft_link(
    State(s): State<AppState>,
    Path(owner_id): Path<String>,
    headers: HeaderMap,
    Form(form): Form<RevokeLinkForm>,
) -> Response {
    revoke_kind(LinkKind::Draft, s, owner_id, headers, form).await
}

async fn revoke_kind(kind: LinkKind, s: AppState, owner_id: String, headers: HeaderMap, form: RevokeLinkForm) -> Response {
    if !valid_id(&owner_id) || !valid_id(&form.caller_id) {
        return missing_member(&Shell::guest());
    }
    let token = match admin_post(&s, &headers).await {
        Ok(token) => token,
        Err(response) => return *response,
    };
    let shell = admin_shell(&s).await;
    if !form.confirm.as_deref().is_some_and(|confirm| spend_confirm(confirm, kind.revoke_action(), &owner_id, &form.caller_id, &token)) {
        return confirm_refused(&shell);
    }
    let members = match members_or_503(&s, &shell) {
        Ok(members) => members,
        Err(response) => return *response,
    };
    match find_link(kind, &members, &token, &owner_id, &form.caller_id).await {
        Ok(Some(_)) => {}
        Ok(None) => return confirm_refused(&shell),
        Err(error) => return members_error(error, &shell),
    }
    let session = Secret::from_string(token);
    let caller = form.caller_id.clone();
    let oid = owner_id.clone();
    let done = match kind {
        LinkKind::Sign => "link_revoked",
        LinkKind::Draft => "draft_link_revoked",
    };
    changed(auth_call(move || kind.revoke(&*members, &session, &caller, &oid)).await, &owner_id, done, &shell)
}

/// Attach all People routes. Called from `router::routes`.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/app/admin/people", get(list))
        .route("/app/admin/people/{user_id}/invite", post(send_invite).layer(DefaultBodyLimit::max(1024)))
        .route("/app/admin/people/solo", post(solo).layer(DefaultBodyLimit::max(4096)))
        .route("/app/admin/people/add", post(add).layer(DefaultBodyLimit::max(4096)))
        .route("/app/admin/people/policy/confirm", get(policy_confirm))
        .route("/app/admin/people/policy", post(set_policy).layer(DefaultBodyLimit::max(4096)))
        .route("/app/admin/people/{user_id}", get(record))
        .route("/app/admin/people/{user_id}/role", post(set_role).layer(DefaultBodyLimit::max(4096)))
        .route("/app/admin/people/{user_id}/state", post(set_state).layer(DefaultBodyLimit::max(4096)))
        .route("/app/admin/people/{user_id}/state/confirm", get(state_confirm))
        .route("/app/admin/people/{user_id}/role/confirm", get(role_confirm))
        .route("/app/admin/people/{user_id}/links/confirm", get(link_confirm))
        .route("/app/admin/people/{user_id}/passkeys/{passkey_id}/confirm", get(passkey_confirm))
        .route("/app/admin/people/{user_id}/passkeys/{passkey_id}/remove", post(remove_passkey).layer(DefaultBodyLimit::max(4096)))
        .route("/app/admin/people/{user_id}/recovery", post(recovery))
        .route("/app/admin/people/{user_id}/share/sender", post(share_sender).layer(DefaultBodyLimit::max(4096)))
        .route("/app/admin/people/{user_id}/share/sender/confirm", get(share_sender_confirm))
        .route("/app/admin/people/{user_id}/share/code/confirm", get(share_code_confirm))
        .route("/app/admin/people/{user_id}/share/code", post(share_code).layer(DefaultBodyLimit::max(4096)))
        .route("/app/admin/people/{user_id}/share/devices/{device_id}/confirm", get(share_device_confirm))
        .route("/app/admin/people/{user_id}/share/devices/{device_id}/revoke", post(revoke_share_device).layer(DefaultBodyLimit::max(4096)))
        .route("/app/admin/people/{user_id}/links/grant", post(grant_link).layer(DefaultBodyLimit::max(4096)))
        .route("/app/admin/people/{user_id}/links/revoke", post(revoke_link).layer(DefaultBodyLimit::max(4096)))
        .route("/app/admin/people/{user_id}/draft-links/confirm", get(draft_link_confirm))
        .route("/app/admin/people/{user_id}/draft-links/grant/confirm", get(draft_grant_confirm))
        .route("/app/admin/people/{user_id}/draft-links/grant", post(grant_draft_link).layer(DefaultBodyLimit::max(4096)))
        .route("/app/admin/people/{user_id}/draft-links/revoke", post(revoke_draft_link).layer(DefaultBodyLimit::max(4096)))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_refused_device_policy_says_what_to_do() {
        assert!(super::conflict_message("recovery_not_ready").contains("another administrator must be signed in"));
    }
}
