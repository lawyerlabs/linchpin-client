//! People pages: member list, record, role, state, devices, recovery, sign links, Draft access (#385, phase A).
//! No translation system; English only.

use super::confirm::{confirm_form, mint_confirm, spend_confirm};
use super::{AppState, Shell, admin_gate, html_escape, origin_ok, page};
use axum::{
    Form, Router,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use linchpin_auth_client::{
    Error as AuthError, Secret,
    members::{Member, MemberDevice, MemberLink, MemberPasskey},
};
use serde::Deserialize;
use std::sync::Arc;

use crate::people::{Members, ShareAdd, ShareDevice, ShareManagement, ShareManagementError, ShareSender};

/// 32 lowercase hex chars (Auth user/device id).
fn valid_id(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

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

/// Returns the `Members` client, or a 503 response when People is not configured.
fn members_or_503(s: &AppState, shell: &Shell) -> Result<Arc<dyn Members>, Box<Response>> {
    s.members.clone().ok_or_else(|| Box::new(unavailable_page(shell)))
}

async fn load_member(s: &AppState, shell: &Shell, token: &str, user_id: &str) -> Result<Member, Box<Response>> {
    let members = members_or_503(s, shell)?;
    let session = token.to_owned();
    let user_id = user_id.to_owned();
    match tokio::task::spawn_blocking(move || {
        members.list(&Secret::from_string(session)).map(|members| members.into_iter().find(|member| member.id == user_id))
    })
    .await
    {
        Ok(Ok(Some(member))) => Ok(member),
        Ok(Ok(None)) => Err(Box::new(missing_member(shell))),
        Ok(Err(error)) => Err(Box::new(members_error(error, shell))),
        Err(_) => Err(Box::new(members_error(AuthError::Unavailable, shell))),
    }
}

async fn find_device(members: Arc<dyn Members>, token: &str, user_id: &str, device_id: &str) -> Result<Option<MemberDevice>, AuthError> {
    let session = token.to_owned();
    let user_id = user_id.to_owned();
    let device_id = device_id.to_owned();
    tokio::task::spawn_blocking(move || {
        members.devices(&Secret::from_string(session), &user_id).map(|devices| devices.into_iter().find(|device| device.id == device_id))
    })
    .await
    .unwrap_or(Err(AuthError::Unavailable))
}

async fn find_passkey(members: Arc<dyn Members>, token: &str, user_id: &str, passkey_id: &str) -> Result<Option<MemberPasskey>, AuthError> {
    let session = token.to_owned();
    let user_id = user_id.to_owned();
    let passkey_id = passkey_id.to_owned();
    tokio::task::spawn_blocking(move || {
        members.passkeys(&Secret::from_string(session), &user_id).map(|passkeys| passkeys.into_iter().find(|passkey| passkey.id == passkey_id))
    })
    .await
    .unwrap_or(Err(AuthError::Unavailable))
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

async fn find_link(kind: LinkKind, members: Arc<dyn Members>, token: &str, owner_id: &str, caller_id: &str) -> Result<Option<MemberLink>, AuthError> {
    let session = token.to_owned();
    let owner_id = owner_id.to_owned();
    let caller_id = caller_id.to_owned();
    tokio::task::spawn_blocking(move || {
        kind.list(&*members, &Secret::from_string(session), &owner_id).map(|links| links.into_iter().find(|link| link.caller_id == caller_id))
    })
    .await
    .unwrap_or(Err(AuthError::Unavailable))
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
    tokio::task::spawn_blocking(move || {
        share.senders(Secret::from_string(session)).map(|senders| {
            senders
                .into_iter()
                .find(|sender| sender.auth_user_id.as_deref() == Some(&user_id) && sender_id.as_deref().is_none_or(|id| sender.sender_id == id))
        })
    })
    .await
    .unwrap_or(Err(ShareManagementError::Unavailable))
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
    tokio::task::spawn_blocking(move || {
        let sender = share
            .senders(Secret::from_string(session.clone()))?
            .into_iter()
            .find(|sender| sender.auth_user_id.as_deref() == Some(&user_id))
            .ok_or(ShareManagementError::NotFound)?;
        share.devices(Secret::from_string(session), &sender.sender_id).map(|devices| devices.into_iter().find(|device| device.device_id == device_id))
    })
    .await
    .unwrap_or(Err(ShareManagementError::Unavailable))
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
        &format!("<h1>People</h1><p role=\"alert\">{message}</p><p><a href=\"/app/admin/people\">Back to People</a></p>"),
    )
}

fn unavailable_page(shell: &Shell) -> Response {
    page(
        StatusCode::SERVICE_UNAVAILABLE,
        "People",
        "admin",
        shell,
        "<h1>People</h1><p role=\"status\">Member management is not available. Auth is not configured.</p>",
    )
}

// ── done message mapping ──────────────────────────────────────────────────────

fn done_message(key: &str) -> Option<&'static str> {
    match key {
        "role_saved" => Some("Role saved."),
        "member_added" => Some("Member added."),
        "state_saved" => Some("Member state updated."),
        "device_revoked" => Some("Device signed out."),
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
            "<h1>Cannot change last administrator</h1>\
             <p role=\"alert\">You cannot remove or disable the last active administrator. \
             Make another member an administrator first.</p>\
             <p><a href=\"/app/admin/people\">Back to People</a></p>",
        ),
        AuthError::NotFound => page(
            StatusCode::NOT_FOUND,
            "People",
            "admin",
            shell,
            "<h1>Not found</h1><p>That member or device does not exist.</p>\
             <p><a href=\"/app/admin/people\">Back to People</a></p>",
        ),
        AuthError::Conflict(r) => page(
            StatusCode::CONFLICT,
            "People",
            "admin",
            shell,
            &format!(
                "<h1>Conflict</h1><p role=\"alert\">{}</p>\
                      <p><a href=\"/app/admin/people\">Back to People</a></p>",
                conflict_message(r)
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
            "<h1>People</h1><p role=\"status\">Auth is not reachable. Try again later.</p>",
        ),
        _ => page(
            StatusCode::SERVICE_UNAVAILABLE,
            "People",
            "admin",
            shell,
            "<h1>People</h1><p role=\"status\">An unexpected error occurred. Try again later.</p>",
        ),
    }
}

// ── GET /app/admin/people ─────────────────────────────────────────────────────

#[derive(Deserialize)]
pub struct DoneQuery {
    done: Option<String>,
}

pub async fn list(State(s): State<AppState>, headers: HeaderMap, Query(q): Query<DoneQuery>) -> Response {
    let token = match admin_gate(&s, &headers).await {
        Ok((t, _)) => t,
        Err(r) => return *r,
    };
    let shell = admin_shell(&s).await;
    let m = match members_or_503(&s, &shell) {
        Ok(m) => m,
        Err(r) => return *r,
    };
    let policy_session = Secret::from_string(token.clone());
    let session = Secret::from_string(token);
    let policy_m = m.clone();
    let (members_res, policy_res) = tokio::join!(
        tokio::task::spawn_blocking(move || m.list(&session)),
        tokio::task::spawn_blocking(move || policy_m.strict_new_device(&policy_session)),
    );
    let members = match members_res {
        Ok(Ok(list)) => list,
        Ok(Err(e)) => return members_error(e, &shell),
        Err(_) => return members_error(AuthError::Unavailable, &shell),
    };
    let strict = match policy_res {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => return members_error(e, &shell),
        Err(_) => return members_error(AuthError::Unavailable, &shell),
    };
    let (policy_state, policy_action, policy_next) = if strict { ("On", "Turn off", "0") } else { ("Off", "Turn on", "1") };

    let status_msg = q.done.as_deref().and_then(done_message).map(|msg| format!("<p role=\"status\">{}</p>", html_escape(msg))).unwrap_or_default();

    let email_warning = super::sign_in_email_warning(&s).await;
    let nav = super::admin_nav("/app/admin/people");

    let mut rows = String::new();
    for m in &members {
        let name_e = html_escape(&m.display_name);
        let email_e = html_escape(&m.email);
        let role = if m.is_admin { "Administrator" } else { "Staff" };
        let state = if m.active { "Active" } else { "Disabled" };
        let id_e = html_escape(&m.id);
        rows.push_str(&format!(
            "<tr>\
             <td><a href=\"/app/admin/people/{id_e}\">{name_e}</a></td>\
             <td>{email_e}</td>\
             <td>{role}</td>\
             <td>{state}</td>\
             <td><a href=\"/app/admin/people/{id_e}\">Open {name_e}</a></td>\
             </tr>"
        ));
    }

    let body = format!(
        "<h1>People</h1>{nav}\
         {status_msg}{email_warning}\
         <section class=\"card\" aria-labelledby=\"h-members\">\
         <h2 id=\"h-members\">Members</h2>\
         <div class=\"table-scroll\" role=\"region\" aria-labelledby=\"h-members\" tabindex=\"0\"><table>\
         <thead><tr>\
         <th scope=\"col\">Name</th>\
         <th scope=\"col\">Email</th>\
         <th scope=\"col\">Role</th>\
         <th scope=\"col\">State</th>\
         <th scope=\"col\">Actions</th>\
         </tr></thead>\
         <tbody>{rows}</tbody>\
         </table></div>\
         </section>\
         <section class=\"card\" aria-labelledby=\"h-policy\">\
         <h2 id=\"h-policy\">New-device policy</h2>\
         <p>Strict new-device policy: <strong>{policy_state}</strong>.</p>\
         <p><a href=\"/app/admin/people/policy/confirm?enabled={policy_next}\">{policy_action} strict new-device policy</a></p>\
         </section>\
         <section class=\"card\" aria-labelledby=\"h-add\">\
         <h2 id=\"h-add\">Add member</h2>\
         <form method=\"post\" action=\"/app/admin/people/add\">\
         <p><label for=\"add-name\">Name</label><br>\
         <input id=\"add-name\" name=\"display_name\" type=\"text\" required maxlength=\"128\" autocomplete=\"off\"></p>\
         <p><label for=\"add-email\">Email</label><br>\
         <input id=\"add-email\" name=\"email\" type=\"email\" required maxlength=\"254\" autocomplete=\"off\"></p>\
         <fieldset><legend>Role</legend>\
         <p><label><input type=\"radio\" name=\"is_admin\" value=\"0\" checked> Staff</label></p>\
         <p><label><input type=\"radio\" name=\"is_admin\" value=\"1\"> Administrator</label></p>\
         </fieldset>\
         <p><button type=\"submit\">Add member</button></p>\
         </form>\
         </section>"
    );
    page(StatusCode::OK, "People", "admin", &shell, &body)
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
         <p><button type=\"submit\">{heading}</button> \
         <a href=\"/app/admin/people\">Cancel</a></p>\
         </form>"
    );
    let shell = admin_shell(&s).await;
    page(StatusCode::OK, "Confirm", "admin", &shell, &body)
}

#[derive(Deserialize)]
pub struct PolicyForm {
    enabled: String,
}

pub async fn set_policy(State(s): State<AppState>, headers: HeaderMap, Form(form): Form<PolicyForm>) -> Response {
    let token = match admin_gate(&s, &headers).await {
        Ok((t, _)) => t,
        Err(r) => return *r,
    };
    if !origin_ok(&headers, &s.expected_hostname) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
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
    match tokio::task::spawn_blocking(move || m.set_strict_new_device(&session, enabled)).await {
        Ok(Ok(())) => redirect("/app/admin/people?done=policy_saved"),
        Ok(Err(e)) => members_error(e, &shell),
        Err(_) => members_error(AuthError::Unavailable, &shell),
    }
}

// ── POST /app/admin/people/add ────────────────────────────────────────────────

#[derive(Deserialize)]
pub struct AddForm {
    email: String,
    display_name: String,
    is_admin: String, // "0" or "1" from radio
}

pub async fn add(State(s): State<AppState>, headers: HeaderMap, Form(form): Form<AddForm>) -> Response {
    let token = match admin_gate(&s, &headers).await {
        Ok((t, _)) => t,
        Err(r) => return *r,
    };
    if !origin_ok(&headers, &s.expected_hostname) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
    let shell = admin_shell(&s).await;
    let m = match members_or_503(&s, &shell) {
        Ok(m) => m,
        Err(r) => return *r,
    };
    let is_admin = form.is_admin == "1";
    let session = Secret::from_string(token);
    let email = form.email.clone();
    let name = form.display_name.clone();
    match tokio::task::spawn_blocking(move || m.add(&session, &email, &name, is_admin)).await {
        Ok(Ok(_)) => redirect("/app/admin/people?done=member_added"),
        Ok(Err(e)) => members_error(e, &shell),
        Err(_) => members_error(AuthError::Unavailable, &shell),
    }
}

fn redirect(location: &str) -> Response {
    (StatusCode::SEE_OTHER, [(header::LOCATION, location)]).into_response()
}

// ── GET /app/admin/people/{user_id} ──────────────────────────────────────────

pub async fn record(State(s): State<AppState>, Path(user_id): Path<String>, headers: HeaderMap, Query(q): Query<DoneQuery>) -> Response {
    if !valid_id(&user_id) {
        return missing_member(&Shell::guest());
    }
    let token = match admin_gate(&s, &headers).await {
        Ok((t, _)) => t,
        Err(r) => return *r,
    };
    let shell = admin_shell(&s).await;
    let m = match members_or_503(&s, &shell) {
        Ok(m) => m,
        Err(r) => return *r,
    };
    // Fetch list to find this member, devices and links in one blocking task.
    let uid = user_id.clone();
    let session = token.clone();
    let m2 = m.clone();
    let m3 = m.clone();
    let uid2 = uid.clone();
    let uid3 = uid.clone();
    let session2 = session.clone();
    let session3 = session.clone();
    let m4 = m.clone();
    let uid4 = uid.clone();
    let session4 = session.clone();
    let m5 = m.clone();
    let uid5 = uid.clone();
    let session5 = session.clone();

    let (member_res, devices_res, links_res, passkeys_res, draft_links_res, draft_enabled) = tokio::join!(
        tokio::task::spawn_blocking(move || {
            let s = Secret::from_string(session);
            m.list(&s).map(|v| v.into_iter().find(|x| x.id == uid))
        }),
        tokio::task::spawn_blocking(move || {
            let s = Secret::from_string(session2);
            m2.devices(&s, &uid2)
        }),
        tokio::task::spawn_blocking(move || {
            let s = Secret::from_string(session3);
            m3.links(&s, &uid3)
        }),
        tokio::task::spawn_blocking(move || {
            let s = Secret::from_string(session4);
            m4.passkeys(&s, &uid4)
        }),
        tokio::task::spawn_blocking(move || {
            let s = Secret::from_string(session5);
            m5.draft_links(&s, &uid5)
        }),
        super::plugins::draft_enabled(&s, &token),
    );

    let member: Member = match member_res {
        Ok(Ok(Some(m))) => m,
        Ok(Ok(None)) => {
            return page(
                StatusCode::NOT_FOUND,
                "People",
                "admin",
                &shell,
                "<h1>Not found</h1><p>That member does not exist.</p>\
             <p><a href=\"/app/admin/people\">Back to People</a></p>",
            );
        }
        Ok(Err(e)) => return members_error(e, &shell),
        Err(_) => return members_error(AuthError::Unavailable, &shell),
    };
    let devices = match devices_res {
        Ok(Ok(d)) => d,
        Ok(Err(e)) => return members_error(e, &shell),
        Err(_) => return members_error(AuthError::Unavailable, &shell),
    };
    let links = match links_res {
        Ok(Ok(l)) => l,
        Ok(Err(e)) => return members_error(e, &shell),
        Err(_) => return members_error(AuthError::Unavailable, &shell),
    };
    let passkeys = match passkeys_res {
        Ok(Ok(p)) => p,
        Ok(Err(e)) => return members_error(e, &shell),
        Err(_) => return members_error(AuthError::Unavailable, &shell),
    };

    let status_msg = q.done.as_deref().and_then(done_message).map(|msg| format!("<p role=\"status\">{}</p>", html_escape(msg))).unwrap_or_default();

    let id_e = html_escape(&user_id);
    let name_e = html_escape(&member.display_name);
    let email_e = html_escape(&member.email);

    let share_section = match s.share_management.clone() {
        None => "<section class=\"card\" aria-labelledby=\"h-share\"><h2 id=\"h-share\">Share</h2><p role=\"status\">Share sender management is not configured.</p></section>".to_owned(),
        Some(share) => {
            let uid = user_id.clone();
            let session = Secret::from_string(token.clone());
            match tokio::task::spawn_blocking(move || share.senders(session)).await {
                Ok(Ok(senders)) => match senders.into_iter().find(|sender| sender.auth_user_id.as_deref() == Some(&uid)) {
                    None => format!("<section class=\"card\" aria-labelledby=\"h-share\"><h2 id=\"h-share\">Share</h2><p>This member is not a Share sender.</p><p><a href=\"/app/admin/people/{id_e}/share/sender/confirm?action=add\">Add Share sender</a></p></section>"),
                    Some(sender) if sender.disabled_at.is_some() => format!("<section class=\"card\" aria-labelledby=\"h-share\"><h2 id=\"h-share\">Share</h2><p>Share sender is <strong>Disabled</strong>.</p><p><a href=\"/app/admin/people/{id_e}/share/sender/confirm?action=enable&amp;sender_id={}\">Enable Share sender</a></p></section>", html_escape(&sender.sender_id)),
                    Some(sender) => {
                        let sender_id = html_escape(&sender.sender_id);
                        let devices = match s.share_management.clone() {
                            Some(share) => {
                                let session = Secret::from_string(token.clone());
                                match tokio::task::spawn_blocking(move || share.devices(session, &sender.sender_id)).await {
                                Ok(Ok(devices)) => {
                                    let rows = devices.into_iter().map(|device| {
                                        let name = html_escape(&device.name);
                                        if device.revoked_at.is_some() {
                                            format!("<tr><td>{name}</td><td>Revoked</td><td></td></tr>")
                                        } else {
                                            format!("<tr><td>{name}</td><td>Active</td><td><a aria-label=\"Revoke active Share device {name}\" href=\"/app/admin/people/{id_e}/share/devices/{}/confirm\">Revoke</a></td></tr>", html_escape(&device.device_id))
                                        }
                                    }).collect::<String>();
                                    if rows.is_empty() { "<p>No Share devices.</p>".to_owned() } else { format!("<div class=\"table-scroll\" role=\"region\" aria-labelledby=\"h-share\" tabindex=\"0\"><table><thead><tr><th scope=\"col\">Device</th><th scope=\"col\">State</th><th scope=\"col\">Actions</th></tr></thead><tbody>{rows}</tbody></table></div>") }
                                }
                                _ => "<p role=\"status\">Share devices are unavailable.</p>".to_owned(),
                                }
                            }
                            None => String::new(),
                        };
                        format!("<section class=\"card\" aria-labelledby=\"h-share\"><h2 id=\"h-share\">Share</h2><p>Share sender is <strong>Enabled</strong>.</p><p><a href=\"/app/admin/people/{id_e}/share/sender/confirm?action=disable&amp;sender_id={sender_id}\">Disable Share sender</a></p><p><a href=\"/app/admin/people/{id_e}/share/code/confirm?sender_id={sender_id}\">Issue enrolment code</a></p><h3>Share devices</h3>{devices}</section>")
                    }
                },
                _ => "<section class=\"card\" aria-labelledby=\"h-share\"><h2 id=\"h-share\">Share</h2><p role=\"status\">Share sender management is unavailable. Auth member data remains available.</p></section>".to_owned(),
            }
        }
    };

    // Role section. Removing admin goes through a confirm page; promoting stays direct.
    let role_section = if member.is_admin {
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
             <p><button type=\"submit\">Make administrator</button></p>\
             </form>\
             </section>"
        )
    };

    // State section.
    let (state_label, state_action, state_confirm) =
        if member.active { ("Active", "disable", "action=disable") } else { ("Disabled", "re-enable", "action=enable") };
    let state_section = format!(
        "<section class=\"card\" aria-labelledby=\"h-state\">\
         <h2 id=\"h-state\">State</h2>\
         <p>Current state: <strong>{state_label}</strong></p>\
         <p><a href=\"/app/admin/people/{id_e}/state/confirm?{state_confirm}\">Change to {state_action}</a></p>\
         </section>"
    );

    // Devices section.
    let mut device_rows = String::new();
    for d in &devices {
        let did_e = html_escape(&d.id);
        let dname_e = html_escape(&d.name);
        device_rows.push_str(&format!(
            "<tr>\
             <td>{dname_e}</td>\
             <td><a href=\"/app/admin/people/{id_e}/devices/{did_e}/confirm?action=revoke\">Sign out</a></td>\
             </tr>"
        ));
    }
    let devices_section = format!(
        "<section class=\"card\" aria-labelledby=\"h-devices\">\
         <h2 id=\"h-devices\">Devices</h2>\
         {}\
         </section>",
        if devices.is_empty() {
            "<p>No devices.</p>".to_owned()
        } else {
            format!(
                "<div class=\"table-scroll\" role=\"region\" aria-labelledby=\"h-devices\" tabindex=\"0\"><table>\
                 <thead><tr><th scope=\"col\">Device</th><th scope=\"col\">Actions</th></tr></thead>\
                 <tbody>{device_rows}</tbody>\
                 </table></div>"
            )
        }
    );

    // Passkeys section. Removal goes through a confirm page, like device sign-out.
    let mut passkey_rows = String::new();
    for p in &passkeys {
        let pid_e = html_escape(&p.id);
        let rp_e = html_escape(&p.rp_id);
        passkey_rows.push_str(&format!(
            "<tr>\
             <td>{rp_e}</td>\
             <td><a href=\"/app/admin/people/{id_e}/passkeys/{pid_e}/confirm\">Remove</a></td>\
             </tr>"
        ));
    }
    let passkeys_section = format!(
        "<section class=\"card\" aria-labelledby=\"h-passkeys\">\
         <h2 id=\"h-passkeys\">Passkeys</h2>\
         {}\
         </section>",
        if passkeys.is_empty() {
            "<p>No passkeys.</p>".to_owned()
        } else {
            format!(
                "<div class=\"table-scroll\" role=\"region\" aria-labelledby=\"h-passkeys\" tabindex=\"0\"><table>\
                 <thead><tr><th scope=\"col\">Relying party</th><th scope=\"col\">Actions</th></tr></thead>\
                 <tbody>{passkey_rows}</tbody>\
                 </table></div>"
            )
        }
    );

    // Recovery section.
    let recovery_section = format!(
        "<section class=\"card\" aria-labelledby=\"h-recovery\">\
         <h2 id=\"h-recovery\">Recovery</h2>\
         <p>Issue a one-time recovery code for this member. Show the code to them once; it cannot be retrieved later.</p>\
         <form method=\"post\" action=\"/app/admin/people/{id_e}/recovery\">\
         <p><button type=\"submit\">Issue recovery code</button></p>\
         </form>\
         </section>"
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
         <p><label for=\"grant-caller\">Caller member ID (32 hex chars)</label><br>\
         <input id=\"grant-caller\" name=\"caller_id\" type=\"text\" required maxlength=\"32\" pattern=\"[0-9a-f]{{32}}\" autocomplete=\"off\"></p>\
         <p><button type=\"submit\">Grant sign link</button></p>\
         </form>\
         </section>",
        link_list = if links.is_empty() { "<p>No sign links.</p>".to_owned() } else { link_table(LinkKind::Sign, &id_e, &links) }
    );

    let draft_section = draft_section(draft_links_res.unwrap_or(Err(AuthError::Unavailable)), draft_enabled, &id_e, &name_e);

    let body = format!(
        "<h1>People: {name_e}</h1>\
         <p class=\"muted\">{email_e}</p>\
         {status_msg}\
         <p><a href=\"/app/admin/people\">Back to People</a></p>\
          {role_section}{state_section}{devices_section}{passkeys_section}{recovery_section}{links_section}{draft_section}{share_section}"
    );
    page(StatusCode::OK, &format!("People: {name_e}"), "admin", &shell, &body)
}

/// Empty when Draft is not enabled and there is no link to revoke. A failed read must not hide the rest of the member page.
fn draft_section(links: Result<Vec<MemberLink>, AuthError>, draft_enabled: Option<bool>, id_e: &str, name_e: &str) -> String {
    let content = match links {
        Err(_) => "<p role=\"status\">Draft access cannot be read. Try again later.</p>".to_owned(),
        Ok(links) if links.is_empty() && draft_enabled == Some(false) => return String::new(),
        Ok(links) => {
            let list = if links.is_empty() { "<p>No Draft access.</p>".to_owned() } else { link_table(LinkKind::Draft, id_e, &links) };
            // The grant form opens the warning page; it changes nothing.
            let grant = if draft_enabled == Some(true) {
                format!(
                    "<p>They must also have access to the Draft plugin.</p>\
                     <form method=\"get\" action=\"/app/admin/people/{id_e}/draft-links/grant/confirm\">\
                     <p><label for=\"draft-caller\">Caller member ID (32 hex chars)</label><br>\
                     <input id=\"draft-caller\" name=\"caller_id\" type=\"text\" required maxlength=\"32\" pattern=\"[0-9a-f]{{32}}\" autocomplete=\"off\"></p>\
                     <p><button type=\"submit\">Review Draft access</button></p>\
                     </form>"
                )
            } else {
                "<p>Draft is not enabled, or its status cannot be read. You can revoke access. You cannot grant new access here.</p>".to_owned()
            };
            format!("<p>Members who may open all of {name_e}’s client files in Draft.</p>{list}{grant}")
        }
    };
    format!("<section class=\"card\" aria-labelledby=\"h-draft-links\"><h2 id=\"h-draft-links\">Draft access</h2>{content}</section>")
}

fn link_table(kind: LinkKind, id_e: &str, links: &[MemberLink]) -> String {
    let path = kind.path();
    let mut rows = String::new();
    for l in links {
        let caller_e = html_escape(&l.caller_id);
        let lname_e = html_escape(&l.display_name);
        let lemail_e = html_escape(&l.email);
        rows.push_str(&format!(
            "<tr>\
             <td>{lname_e}</td>\
             <td>{lemail_e}</td>\
             <td>\
             <a href=\"/app/admin/people/{id_e}/{path}/confirm?caller_id={caller_e}\">Revoke</a>\
             </td>\
             </tr>"
        ));
    }
    format!(
        "<div class=\"table-scroll\" role=\"region\" aria-labelledby=\"h-{path}\" tabindex=\"0\"><table>\
         <thead><tr>\
         <th scope=\"col\">Member</th>\
         <th scope=\"col\">Email</th>\
         <th scope=\"col\">Actions</th>\
         </tr></thead>\
         <tbody>{rows}</tbody>\
         </table></div>"
    )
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
    page(StatusCode::OK, "Confirm", "admin", &shell, &body)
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
    page(StatusCode::OK, "Confirm", "admin", &shell, &body)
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
    let caller = match find_link(kind, members, &token, &owner_id, &q.caller_id).await {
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
    page(StatusCode::OK, "Confirm", "admin", &shell, &body)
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
            "<h1>Cannot grant Draft access</h1><p role=\"alert\">{refusal}</p><p><a href=\"/app/admin/people/{id_e}\">Back to {}</a></p>",
            html_escape(&owner.display_name)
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

pub async fn device_confirm(State(s): State<AppState>, Path((user_id, device_id)): Path<(String, String)>, headers: HeaderMap) -> Response {
    if !valid_id(&user_id) || !valid_id(&device_id) {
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
    let device = match find_device(members, &token, &user_id, &device_id).await {
        Ok(Some(device)) => device,
        Ok(None) => return members_error(AuthError::NotFound, &shell),
        Err(error) => return members_error(error, &shell),
    };
    let Some(confirm) = mint_confirm("device", &user_id, &device_id, &token) else {
        return members_error(AuthError::Unavailable, &shell);
    };
    let id_e = html_escape(&user_id);
    let did_e = html_escape(&device_id);
    let form = confirm_form(
        &format!("/app/admin/people/{id_e}/devices/{did_e}/revoke"),
        "",
        &confirm,
        "Sign out device",
        &format!("/app/admin/people/{id_e}"),
    );
    let body = format!(
        "<h1>Confirm sign out</h1>{}<p>Device: <strong>{}</strong></p><p><code>{did_e}</code></p><p>State: <strong>Signed in → Signed out</strong></p><p>This is permanent: the device must sign in again.</p>{form}",
        member_identity("Member", &member),
        html_escape(&device.name)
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
    let token = match admin_gate(&s, &headers).await {
        Ok((token, _)) => token,
        Err(response) => return *response,
    };
    if !origin_ok(&headers, &s.expected_hostname) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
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
    match tokio::task::spawn_blocking(move || members.set_admin(&session, &uid, is_admin)).await {
        Ok(Ok(())) => redirect(&format!("/app/admin/people/{}?done=role_saved", html_escape(&user_id))),
        Ok(Err(error)) => members_error(error, &shell),
        Err(_) => members_error(AuthError::Unavailable, &shell),
    }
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
    let token = match admin_gate(&s, &headers).await {
        Ok((token, _)) => token,
        Err(response) => return *response,
    };
    if !origin_ok(&headers, &s.expected_hostname) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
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
    match tokio::task::spawn_blocking(move || members.set_active(&session, &uid, active)).await {
        Ok(Ok(())) => redirect(&format!("/app/admin/people/{}?done=state_saved", html_escape(&user_id))),
        Ok(Err(error)) => members_error(error, &shell),
        Err(_) => members_error(AuthError::Unavailable, &shell),
    }
}

// ── POST /app/admin/people/{id}/devices/{did}/revoke ─────────────────────────

#[derive(Deserialize)]
pub struct ConfirmForm {
    confirm: Option<String>,
}

pub async fn revoke_device(
    State(s): State<AppState>,
    Path((user_id, device_id)): Path<(String, String)>,
    headers: HeaderMap,
    Form(form): Form<ConfirmForm>,
) -> Response {
    if !valid_id(&user_id) || !valid_id(&device_id) {
        return missing_member(&Shell::guest());
    }
    let token = match admin_gate(&s, &headers).await {
        Ok((token, _)) => token,
        Err(response) => return *response,
    };
    if !origin_ok(&headers, &s.expected_hostname) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
    let shell = admin_shell(&s).await;
    if !form.confirm.as_deref().is_some_and(|confirm| spend_confirm(confirm, "device", &user_id, &device_id, &token)) {
        return confirm_refused(&shell);
    }
    let members = match members_or_503(&s, &shell) {
        Ok(members) => members,
        Err(response) => return *response,
    };
    match find_device(members.clone(), &token, &user_id, &device_id).await {
        Ok(Some(_)) => {}
        Ok(None) => return confirm_refused(&shell),
        Err(error) => return members_error(error, &shell),
    }
    let session = Secret::from_string(token);
    let uid = user_id.clone();
    match tokio::task::spawn_blocking(move || members.revoke_device(&session, &device_id)).await {
        Ok(Ok(())) => redirect(&format!("/app/admin/people/{}?done=device_revoked", html_escape(&uid))),
        Ok(Err(error)) => members_error(error, &shell),
        Err(_) => members_error(AuthError::Unavailable, &shell),
    }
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
    let passkey = match find_passkey(members, &token, &user_id, &passkey_id).await {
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
    page(StatusCode::OK, "Confirm", "admin", &shell, &body)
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
    let token = match admin_gate(&s, &headers).await {
        Ok((token, _)) => token,
        Err(response) => return *response,
    };
    if !origin_ok(&headers, &s.expected_hostname) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
    let shell = admin_shell(&s).await;
    if !form.confirm.as_deref().is_some_and(|confirm| spend_confirm(confirm, "passkey", &user_id, &passkey_id, &token)) {
        return confirm_refused(&shell);
    }
    let members = match members_or_503(&s, &shell) {
        Ok(members) => members,
        Err(response) => return *response,
    };
    match find_passkey(members.clone(), &token, &user_id, &passkey_id).await {
        Ok(Some(_)) => {}
        Ok(None) => return confirm_refused(&shell),
        Err(error) => return members_error(error, &shell),
    }
    let session = Secret::from_string(token);
    let uid = user_id.clone();
    match tokio::task::spawn_blocking(move || members.remove_passkey(&session, &passkey_id)).await {
        Ok(Ok(())) => redirect(&format!("/app/admin/people/{}?done=passkey_removed", html_escape(&uid))),
        Ok(Err(error)) => members_error(error, &shell),
        Err(_) => members_error(AuthError::Unavailable, &shell),
    }
}

// ── POST /app/admin/people/{id}/recovery ────────────────────────────────────

pub async fn recovery(State(s): State<AppState>, Path(user_id): Path<String>, headers: HeaderMap) -> Response {
    if !valid_id(&user_id) {
        return page(
            StatusCode::NOT_FOUND,
            "People",
            "admin",
            &Shell::guest(),
            "<h1>Not found</h1><p>That member does not exist.</p>\
             <p><a href=\"/app/admin/people\">Back to People</a></p>",
        );
    }
    let token = match admin_gate(&s, &headers).await {
        Ok((t, _)) => t,
        Err(r) => return *r,
    };
    if !origin_ok(&headers, &s.expected_hostname) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
    let shell = admin_shell(&s).await;
    let m = match members_or_503(&s, &shell) {
        Ok(m) => m,
        Err(r) => return *r,
    };
    let session = Secret::from_string(token);
    let result = tokio::task::spawn_blocking(move || m.recovery(&session, &user_id)).await;
    let code = match result {
        Ok(Ok(c)) => c,
        Ok(Err(e)) => return members_error(e, &shell),
        Err(_) => return members_error(AuthError::Unavailable, &shell),
    };
    // 200, never redirect: code must be shown ONCE and never logged or cached.
    let code_e = html_escape(code.expose());
    let body = format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>Recovery code — Linchpin</title><link rel=\"stylesheet\" href=\"/app/shell.css\"></head>\
         <body><main>\
         <h1>Recovery code</h1>\
         <p role=\"status\">Show this code to the member once. It cannot be retrieved later.</p>\
         <p><code>{code_e}</code></p>\
         <p><a href=\"/app/admin/people\">Back to People</a></p>\
         </main></body></html>"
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

#[derive(Deserialize)]
pub struct ShareSenderForm {
    action: String,
    sender_id: Option<String>,
    confirm: Option<String>,
}

pub async fn share_sender(State(s): State<AppState>, Path(user_id): Path<String>, headers: HeaderMap, Form(form): Form<ShareSenderForm>) -> Response {
    if !valid_id(&user_id) {
        return missing_member(&Shell::guest());
    }
    let token = match admin_gate(&s, &headers).await {
        Ok((token, _)) => token,
        Err(response) => return *response,
    };
    if !origin_ok(&headers, &s.expected_hostname) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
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
    let result = tokio::task::spawn_blocking(move || match current {
        "add_absent" | "add_disabled" => match share.add_sender(Secret::from_string(token.clone()), &share_user_id, &name) {
            Ok(ShareAdd::Created) => Ok(()),
            Ok(ShareAdd::Disabled(sender_id)) => share.enable_sender(Secret::from_string(token), &sender_id),
            Err(error) => Err(error),
        },
        "enable" => share.enable_sender(Secret::from_string(token), &target),
        _ => share.disable_sender(Secret::from_string(token), &target),
    })
    .await
    .unwrap_or(Err(ShareManagementError::Unavailable));
    match result {
        Ok(()) => redirect(&format!("/app/admin/people/{}?done=share_sender_saved", html_escape(&user_id))),
        Err(error) => share_error(error, &shell),
    }
}

#[derive(Deserialize)]
pub struct ShareSenderConfirmQuery {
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
    let form = confirm_form(&format!("/app/admin/people/{user_e}/share/sender"), &fields, &confirm, button, &format!("/app/admin/people/{user_e}"));
    let sender_detail = if sender_e.is_empty() { String::new() } else { format!("<p>Share sender: <strong>{sender_e}</strong></p>") };
    let body = format!(
        "<h1>{heading}</h1>{}{sender_detail}<p>State: <strong>{transition}</strong></p><p>{effect}</p>{form}",
        member_identity("Member", &member)
    );
    page(StatusCode::OK, "Confirm", "admin", &shell, &body)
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
            "<h1>Confirm Share enrolment code</h1><p>This issues a new code. Show it to the member once; it cannot be retrieved later.</p><form method=\"post\" action=\"/app/admin/people/{user_e}/share/code\"><input type=\"hidden\" name=\"sender_id\" value=\"{sender_e}\"><input type=\"hidden\" name=\"confirm\" value=\"{}\"><p><button type=\"submit\">Issue enrolment code</button> <a href=\"/app/admin/people/{user_e}\">Cancel</a></p></form>",
            html_escape(&confirm)
        ),
    )
}

pub async fn share_code(State(s): State<AppState>, Path(user_id): Path<String>, headers: HeaderMap, Form(form): Form<ShareCodeForm>) -> Response {
    if !valid_id(&user_id) || !valid_share_id(&form.sender_id, "snd_") {
        return missing_member(&Shell::guest());
    }
    let token = match admin_gate(&s, &headers).await {
        Ok((token, _)) => token,
        Err(response) => return *response,
    };
    if !origin_ok(&headers, &s.expected_hostname) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
    let shell = admin_shell(&s).await;
    let Some(share) = s.share_management.clone() else { return share_error(ShareManagementError::Unavailable, &shell) };
    let sender_id = form.sender_id.clone();
    let check_user = user_id.clone();
    let check_share = share.clone();
    let check_token = token.clone();
    match tokio::task::spawn_blocking(move || {
        check_share
            .senders(Secret::from_string(check_token))
            .map(|senders| senders.into_iter().any(|sender| sender.sender_id == sender_id && sender.auth_user_id.as_deref() == Some(&check_user)))
    })
    .await
    {
        Ok(Ok(true)) => {}
        Ok(Ok(false)) => return share_error(ShareManagementError::NotFound, &shell),
        Ok(Err(error)) => return share_error(error, &shell),
        Err(_) => return share_error(ShareManagementError::Unavailable, &shell),
    }
    if !form.confirm.as_deref().is_some_and(|c| spend_confirm(c, "code", &user_id, &form.sender_id, &token)) {
        return confirm_refused(&shell);
    }
    let sender = form.sender_id;
    let result = tokio::task::spawn_blocking(move || share.enrolment_code(Secret::from_string(token), &sender)).await;
    let code = match result {
        Ok(Ok(code)) => code,
        Ok(Err(error)) => return share_error(error, &shell),
        Err(_) => return share_error(ShareManagementError::Unavailable, &shell),
    };
    let body = format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>Share enrolment code — Linchpin</title><link rel=\"stylesheet\" href=\"/app/shell.css\"></head><body><main><h1>Share enrolment code</h1><p role=\"status\">Show this code to the member once. It cannot be retrieved later.</p><p><code>{}</code></p><p><a href=\"/app/admin/people/{}\">Back to People</a></p></main></body></html>",
        html_escape(&code.code),
        html_escape(&user_id)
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
    page(StatusCode::OK, "Confirm", "admin", &shell, &body)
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
    let token = match admin_gate(&s, &headers).await {
        Ok((token, _)) => token,
        Err(response) => return *response,
    };
    if !origin_ok(&headers, &s.expected_hostname) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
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
    match tokio::task::spawn_blocking(move || share.revoke_device(Secret::from_string(token), &device_id)).await {
        Ok(Ok(())) => redirect(&format!("/app/admin/people/{}?done=share_device_revoked", html_escape(&user_id))),
        Ok(Err(error)) => share_error(error, &shell),
        Err(_) => share_error(ShareManagementError::Unavailable, &shell),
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
        return page(
            StatusCode::NOT_FOUND,
            "People",
            "admin",
            &Shell::guest(),
            "<h1>Not found</h1><p>That member does not exist.</p>\
             <p><a href=\"/app/admin/people\">Back to People</a></p>",
        );
    }
    let token = match admin_gate(&s, &headers).await {
        Ok((t, _)) => t,
        Err(r) => return *r,
    };
    if !origin_ok(&headers, &s.expected_hostname) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
    let shell = admin_shell(&s).await;
    let m = match members_or_503(&s, &shell) {
        Ok(m) => m,
        Err(r) => return *r,
    };
    let session = Secret::from_string(token);
    let caller = form.caller_id.clone();
    let oid = owner_id.clone();
    match tokio::task::spawn_blocking(move || m.grant_link(&session, &caller, &oid)).await {
        Ok(Ok(())) => redirect(&format!("/app/admin/people/{}?done=link_granted", html_escape(&owner_id))),
        Ok(Err(e)) => members_error(e, &shell),
        Err(_) => members_error(AuthError::Unavailable, &shell),
    }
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
    let token = match admin_gate(&s, &headers).await {
        Ok((token, _)) => token,
        Err(response) => return *response,
    };
    if !origin_ok(&headers, &s.expected_hostname) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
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
    match tokio::task::spawn_blocking(move || members.grant_draft_link(&session, &form.caller_id, &oid)).await {
        Ok(Ok(())) => redirect(&format!("/app/admin/people/{}?done=draft_link_granted", html_escape(&owner_id))),
        Ok(Err(error)) => members_error(error, &shell),
        Err(_) => members_error(AuthError::Unavailable, &shell),
    }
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
    let token = match admin_gate(&s, &headers).await {
        Ok((token, _)) => token,
        Err(response) => return *response,
    };
    if !origin_ok(&headers, &s.expected_hostname) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
    let shell = admin_shell(&s).await;
    if !form.confirm.as_deref().is_some_and(|confirm| spend_confirm(confirm, kind.revoke_action(), &owner_id, &form.caller_id, &token)) {
        return confirm_refused(&shell);
    }
    let members = match members_or_503(&s, &shell) {
        Ok(members) => members,
        Err(response) => return *response,
    };
    match find_link(kind, members.clone(), &token, &owner_id, &form.caller_id).await {
        Ok(Some(_)) => {}
        Ok(None) => return confirm_refused(&shell),
        Err(error) => return members_error(error, &shell),
    }
    let session = Secret::from_string(token);
    let caller = form.caller_id.clone();
    let oid = owner_id.clone();
    match tokio::task::spawn_blocking(move || kind.revoke(&*members, &session, &caller, &oid)).await {
        Ok(Ok(())) => {
            let done = match kind {
                LinkKind::Sign => "link_revoked",
                LinkKind::Draft => "draft_link_revoked",
            };
            redirect(&format!("/app/admin/people/{}?done={done}", html_escape(&owner_id)))
        }
        Ok(Err(error)) => members_error(error, &shell),
        Err(_) => members_error(AuthError::Unavailable, &shell),
    }
}

/// Attach all People routes. Called from `router::routes`.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/app/admin/people", get(list))
        .route("/app/admin/people/add", post(add).layer(DefaultBodyLimit::max(4096)))
        .route("/app/admin/people/policy/confirm", get(policy_confirm))
        .route("/app/admin/people/policy", post(set_policy).layer(DefaultBodyLimit::max(4096)))
        .route("/app/admin/people/{user_id}", get(record))
        .route("/app/admin/people/{user_id}/role", post(set_role).layer(DefaultBodyLimit::max(4096)))
        .route("/app/admin/people/{user_id}/state", post(set_state).layer(DefaultBodyLimit::max(4096)))
        .route("/app/admin/people/{user_id}/state/confirm", get(state_confirm))
        .route("/app/admin/people/{user_id}/role/confirm", get(role_confirm))
        .route("/app/admin/people/{user_id}/links/confirm", get(link_confirm))
        .route("/app/admin/people/{user_id}/devices/{device_id}/confirm", get(device_confirm))
        .route("/app/admin/people/{user_id}/devices/{device_id}/revoke", post(revoke_device))
        .route("/app/admin/people/{user_id}/passkeys/{passkey_id}/confirm", get(passkey_confirm))
        .route("/app/admin/people/{user_id}/passkeys/{passkey_id}/remove", post(remove_passkey))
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
