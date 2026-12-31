//! Administrator-only Sign registration forms.
use super::{
    AppState, Shell, admin_gate,
    confirm::{mint_confirm, spend_confirm},
    exact_origin, html_escape,
    icons::{Icon, Tone, state_html},
    page, registration_state, session_tag, signing_page, time_html,
    ui::{Button, Message, field},
};
use crate::sign_registration::{Allowance, CallError, Policies, SignState};
use axum::{
    Form,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Redirect, Response},
};
use serde::Deserialize;

pub(super) const SEAL_NOTICE: &str = "Linchpin seals each completed PDF so you can detect later changes. The seal uses Linchpin's own self-signed certificate. Do not use Sign for wills, powers of attorney or other documents that the law excludes. You decide whether an electronic signature suits each document.";

const PATH: &str = "/app/admin/signing";

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Register,
    Change,
    UpdateEmail,
    Resend,
    Code,
    Move,
    TurnOff,
}

impl Action {
    fn key(self) -> &'static str {
        match self {
            Self::Move => "move",
            Self::TurnOff => "turn_off",
            _ => "registration",
        }
    }

    fn permitted(self, state: &SignState) -> bool {
        match self {
            Self::Move => matches!(state, SignState::Recovery { can_move: true, .. }),
            Self::TurnOff => {
                matches!(state, SignState::Ready { email: Some(_), .. } | SignState::LimitReached { email: Some(_), .. })
            }
            Self::Change | Self::UpdateEmail => {
                pending_email(state).is_some()
                    || matches!(state, SignState::Ready { email: Some(_), .. } | SignState::LimitReached { email: Some(_), .. })
            }
            Self::Register => matches!(state, SignState::NotRegistered),
            Self::Resend => pending_email(state).is_some(),
            Self::Code => matches!(state, SignState::CheckEmail { .. } | SignState::ConfirmChange { expired: false, .. }),
        }
    }
}

fn pending_email(state: &SignState) -> Option<&str> {
    match state {
        SignState::CheckEmail { email } | SignState::CodeExpired { email } => Some(email),
        SignState::ConfirmChange { email, .. } => Some(email),
        _ => None,
    }
}

#[derive(Deserialize)]
pub(super) struct RegistrationForm {
    action: Action,
    email: Option<String>,
    terms: Option<String>,
    code: Option<String>,
    confirm: Option<String>,
}

pub(super) async fn submit(State(s): State<AppState>, headers: HeaderMap, Form(form): Form<RegistrationForm>) -> Response {
    let (token, user) = match admin_gate(&s, &headers).await {
        Ok(identity) => identity,
        Err(response) => return *response,
    };
    if !exact_origin(&headers, &s.expected_hostname) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(registrar) = s.sign.as_ref().and_then(|sign| sign.registration.clone()) else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let state = registration_state(&s, &user).await;
    let action = form.action;
    if !action.permitted(&state) {
        return signing_page(&s, &headers, &token, &user, Some("Signing status changed. Check the current status."), false).await;
    }
    if matches!(action, Action::Change) {
        return signing_page(&s, &headers, &token, &user, None, true).await;
    }
    if matches!(action, Action::Register) && (Policies::configured().is_none_or(|policy| form.terms.as_deref() != Some(policy.version.as_str()))) {
        return signing_page(&s, &headers, &token, &user, Some("Accept the terms and privacy statement to register."), false).await;
    }
    if matches!(action, Action::Move | Action::TurnOff)
        && !form.confirm.as_deref().is_some_and(|key| spend_confirm(key, action.key(), &user, PATH, &session_tag(&token)))
    {
        return signing_page(&s, &headers, &token, &user, Some("Open the confirmation again and try once more."), false).await;
    }
    let result = tokio::task::spawn_blocking(move || match action {
        Action::Register | Action::UpdateEmail => registrar.register(form.email.as_deref().ok_or(CallError::InvalidEmail)?),
        Action::Resend => registrar.register(pending_email(&state).ok_or(CallError::WrongState)?),
        Action::Code => {
            let code = zeroize::Zeroizing::new(form.code.unwrap_or_default());
            registrar.confirm(&code)
        }
        Action::Move => registrar.move_here(),
        Action::TurnOff => registrar.turn_off(),
        Action::Change => Err(CallError::WrongState),
    })
    .await
    .unwrap_or(Err(CallError::Unavailable));
    match result {
        Ok(()) => Redirect::to(PATH).into_response(),
        Err(error) => signing_page(&s, &headers, &token, &user, Some(&error_text(error)), matches!(action, Action::UpdateEmail)).await,
    }
}

fn error_text(error: CallError) -> String {
    match error {
        CallError::InvalidEmail => "Enter a valid email address.",
        CallError::Conflict => "This installation cannot register. Contact Linchpin support.",
        CallError::RateLimited => "Too many requests. Wait and try again.",
        CallError::NotAvailable => "Free Sign registration is not available yet.",
        CallError::WrongState => "Check the information you entered and try again.",
        CallError::MoveLimit => "This account has reached its move limit. Contact Linchpin support.",
        CallError::Denied => "This installation cannot complete that action.",
        CallError::WrongCode { attempts_left } => return format!("That code is incorrect. Tries left: {attempts_left}."),
        CallError::CodeSpent => "Send a new code to continue.",
        CallError::EmailInUse => "That address already has a Sign account. Use a different address.",
        CallError::Unavailable => "Signing setup is unavailable. Try again later. Other tools still work.",
    }
    .to_owned()
}

#[derive(Deserialize)]
pub(super) struct ConfirmQuery {
    action: Action,
}

pub(super) async fn confirm_action(State(s): State<AppState>, headers: HeaderMap, Query(query): Query<ConfirmQuery>) -> Response {
    let (token, user) = match admin_gate(&s, &headers).await {
        Ok(identity) => identity,
        Err(response) => return *response,
    };
    let action = query.action;
    let (title, description, button) = match action {
        Action::Move => (
            "Move free Sign to this computer",
            "The previous installation will lose access to send new requests. Your monthly usage carries over.",
            Button::main("Move to this computer"),
        ),
        Action::TurnOff => (
            "Turn off free Sign",
            "New signature requests stop at once. Requests already sent can still be signed, and signed records stay on this server.",
            Button::danger("Turn off free Sign"),
        ),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    if !action.permitted(&registration_state(&s, &user).await) {
        return Redirect::to(PATH).into_response();
    }
    let Some(key) = mint_confirm(action.key(), &user, PATH, &session_tag(&token)) else { return StatusCode::SERVICE_UNAVAILABLE.into_response() };
    let key = html_escape(&key);
    let shell = Shell::read(&s).await.signed_in(&token);
    let actions = format!(
        "<input type=\"hidden\" name=\"confirm\" value=\"{key}\"><div class=\"product-actions\">{} {}</div>",
        submit_button(button, action.key()),
        quiet_link(PATH, "Cancel")
    );
    let body = format!("<h1>Signing</h1><section class=\"card\"><h2>{title}</h2><p>{description}</p>{}</section>", form(&actions));
    page(StatusCode::OK, "Signing", PATH, &shell, &body)
}

fn form(content: &str) -> String {
    format!("<form method=\"post\" action=\"{PATH}\" data-guard>{content}</form>")
}

fn quiet_link(target: &str, label: &str) -> String {
    format!("<a class=\"quiet-button link-button\" href=\"{target}\">{label}</a>")
}

fn submit_button(button: Button, action: &str) -> Button {
    button.sends("action", action)
}

fn email_field(label: &str) -> String {
    field(
        "sign-email",
        label,
        "<input id=\"sign-email\" name=\"email\" type=\"email\" autocomplete=\"email\" maxlength=\"254\" aria-describedby=\"sign-email-help\" required>",
        "<p id=\"sign-email-help\" class=\"muted\">We email a code to this address.</p>",
    )
}

fn code_form(email: &str, invalid: bool) -> String {
    let email = html_escape(email);
    let validation = if invalid {
        r#" aria-invalid="true" aria-describedby="sign-code-help sign-registration-error""#
    } else {
        r#" aria-describedby="sign-code-help""#
    };
    let code = field(
        "sign-code",
        "Code from the email",
        &format!(
            r#"<input id="sign-code" name="code" inputmode="numeric" autocomplete="one-time-code" minlength="6" maxlength="6"{validation} required>"#
        ),
        "",
    );
    format!(
        r#"<p id="sign-code-help">We emailed a six-digit code to {email}. It works once, for 15 minutes.</p>
        <form id="sign-confirm-code" method="post" action="{PATH}" data-guard><input type="hidden" name="action" value="code">{code}</form>
        <form id="sign-code-recovery" method="post" action="{PATH}"></form>
        <div class="product-actions">{}{}{}</div>"#,
        Button::main("Confirm").submit().attr("form", "sign-confirm-code"),
        Button::soft("Send a new code").sends("action", "resend").attr("form", "sign-code-recovery"),
        Button::quiet("Change email").sends("action", "change").attr("form", "sign-code-recovery"),
    )
}

fn facts(email: Option<&str>, allowance: Option<Allowance>) -> String {
    let email = html_escape(email.unwrap_or("Unavailable"));
    let usage = allowance.map_or_else(String::new, |allowance| {
        let used = allowance.limit.map_or_else(|| allowance.used.to_string(), |limit| format!("{} of {limit} used", allowance.used));
        let remaining = allowance.remaining.map_or_else(|| "Unlimited".to_owned(), |remaining| remaining.to_string());
        format!(
            "<dt>Signature requests this month</dt><dd>{used}</dd><dt>Remaining</dt><dd>{remaining}</dd><dt>Renews</dt><dd>{}</dd>",
            time_html(allowance.resets_at)
        )
    });
    format!("<dl><dt>Administrator email</dt><dd>{email}</dd>{usage}</dl>")
}

fn go(target: &str, button: Button) -> String {
    format!("<form method=\"get\" action=\"{target}\">{}</form>", button.submit())
}

fn account_actions() -> String {
    format!(
        "<form id=\"sign-change-email\" method=\"post\" action=\"{PATH}\"></form>\
         <form id=\"sign-turn-off\" method=\"get\" action=\"{PATH}/confirm\"></form>\
         <div class=\"product-actions\">{}{}</div>",
        submit_button(Button::soft("Change email"), "change").attr("form", "sign-change-email"),
        submit_button(Button::danger("Turn off free Sign"), "turn_off").attr("form", "sign-turn-off"),
    )
}

pub(super) fn section(state: &SignState, error: Option<&str>, change: bool) -> String {
    let (label, icon, tone, body) = match state {
        SignState::NotRegistered => {
            let registration = Policies::configured().map_or_else(
                || Message::info("Free Sign registration is not available yet.").to_string(),
                |policies| form(&format!(
                    "{}<p id=\"sign-policies\"><a href=\"{}\">Terms</a> and <a href=\"{}\">Privacy statement</a></p>\
                     <p><label><input name=\"terms\" type=\"checkbox\" value=\"{}\" aria-describedby=\"sign-policies\" required> I accept the terms and privacy statement</label></p>\
                     <div class=\"product-actions\">{}{}</div>",
                    email_field("Administrator email"), html_escape(&policies.terms), html_escape(&policies.privacy), html_escape(&policies.version),
                    submit_button(Button::main("Register for free Sign"), "register"), quiet_link("/app/admin/onboarding", "Skip for now")
                )),
            );
            (
                "Not set up",
                Icon::Clock,
                Tone::Plain,
                format!(
                    "<p>10 free signature requests a month. The allowance resets on the first of each month at midnight UTC. Documents that you send for signature go through a LawyerLabs service, so that people outside your firm can open them.</p>{registration}"
                ),
            )
        }
        SignState::CheckEmail { email } | SignState::ConfirmChange { email, expired: false } => {
            ("Check your email", Icon::Info, Tone::Info, code_form(email, error.is_some()))
        }
        SignState::CodeExpired { .. } | SignState::ConfirmChange { expired: true, .. } => (
            "Needs attention",
            Icon::Warn,
            Tone::Warn,
            format!(
                "{}{}",
                Message::warn("That code has expired. Send a new code to continue."),
                form(&format!(
                    "<div class=\"product-actions\">{}{}</div>",
                    submit_button(Button::main("Send a new code"), "resend"),
                    submit_button(Button::quiet("Change email"), "change")
                ))
            ),
        ),
        SignState::UnderReview { .. } => (
            "Under review",
            Icon::Info,
            Tone::Info,
            Message::info("Your registration is under review. Contact Linchpin support if you need help.").to_string(),
        ),
        SignState::EmailNeeded { email } => (
            "Needs attention",
            Icon::Warn,
            Tone::Warn,
            format!(
                "{}{}{}",
                Message::warn("Registered. Set up email to start sending."),
                facts(email.as_deref(), None),
                go("/app/admin/email", Button::main("Set up email"))
            ),
        ),
        SignState::Ready { email, allowance, .. } => (
            "Ready",
            Icon::Check,
            Tone::Good,
            format!("{}{}", facts(email.as_deref(), *allowance), if email.is_some() { account_actions() } else { String::new() }),
        ),
        SignState::LimitReached { email, allowance } => (
            "Needs attention",
            Icon::Warn,
            Tone::Warn,
            format!(
                "{}{}{}",
                Message::warn("Your firm used its 10 signature requests this month. Requests already sent still work."),
                facts(email.as_deref(), Some(*allowance)),
                if email.is_some() { account_actions() } else { String::new() }
            ),
        ),
        SignState::Recovery { email, can_move } => (
            "Needs attention",
            Icon::Warn,
            Tone::Warn,
            format!(
                "{}{}{}",
                Message::warn("Free Sign for this address is in use on another computer."),
                facts(Some(email), None),
                if *can_move {
                    go("/app/admin/signing/confirm", submit_button(Button::main("Move to this computer"), "move"))
                } else {
                    "<p>Contact Linchpin support to recover access.</p>".to_owned()
                }
            ),
        ),
        SignState::Suspended { .. } => {
            ("Suspended", Icon::Warn, Tone::Warn, Message::bad("New signature requests are paused. Contact Linchpin support for help.").to_string())
        }
        SignState::SigningNotReady { .. } | SignState::NotAvailableYet | SignState::Unavailable => (
            "Unavailable",
            Icon::Warn,
            Tone::Warn,
            format!(
                "{}{}",
                Message::bad("Signing setup is unavailable. Try again later. Other tools still work."),
                go(PATH, Button::soft("Try again"))
            ),
        ),
    };
    let status = state_html(label, icon, tone);
    let error = error.map_or_else(String::new, |error| Message::bad(&html_escape(error)).id("sign-registration-error").to_string());
    let body = if change {
        let description = if matches!(state, SignState::CheckEmail { .. } | SignState::CodeExpired { .. }) {
            ""
        } else {
            "<p>Your current address stays on the account until you confirm the new address.</p>"
        };
        form(&format!(
            "{description}{}<div class=\"product-actions\">{}{}</div>",
            email_field("New administrator email"),
            submit_button(Button::main("Send code"), "update_email"),
            quiet_link(PATH, "Cancel")
        ))
    } else {
        body
    };
    format!("<section class=\"card\"><h2>Free electronic signatures</h2><p>{status}</p>{error}{body}</section>")
}
