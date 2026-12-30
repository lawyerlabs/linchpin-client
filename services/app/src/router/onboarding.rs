//! Get started: each setup step opens in place, with the fields that it needs and its status.

use super::firm_details::{self, From};
use super::icons::{Icon, Tone, state_html};
use super::ui::Message;
use super::{
    AppState, MailStatus, Shell, admin_gate, mail_changed_message, mail_setting_html, navigation, page, people, read_firm_name, read_mail_status,
    session_tag, sign_in_email_warning,
};
use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::Response,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Done,
    NotSetUp,
    Attention,
    Configured,
    Unknown,
}

impl Status {
    fn html(self) -> String {
        match self {
            Self::Done => state_html("Done", Icon::Check, Tone::Good),
            Self::NotSetUp => state_html("Not set up", Icon::Clock, Tone::Plain),
            Self::Attention => state_html("Needs attention", Icon::Warn, Tone::Warn),
            Self::Configured => state_html("Configured", Icon::Info, Tone::Info),
            Self::Unknown => state_html("Unavailable", Icon::Warn, Tone::Warn),
        }
    }
    fn set(configured: bool) -> Self {
        if configured { Self::Done } else { Self::NotSetUp }
    }
}

struct Step {
    id: &'static str,
    title: &'static str,
    status: Status,
    body: String,
}

impl Step {
    fn html(&self, open: bool) -> String {
        let Self { id, title, status, body } = self;
        let open = if open { " open" } else { "" };
        format!(
            "<li><details class=\"setup-step\" id=\"step-{id}\"{open}><summary><span class=\"grow\">{title}</span>{}</summary>\
             <div class=\"setup-step-body\">{body}</div></details></li>",
            status.html()
        )
    }
}

impl Status {
    fn complete(self) -> bool {
        matches!(self, Self::Done | Self::Configured)
    }
}

struct Progress {
    firm: Status,
    email: Status,
    people: Status,
    sharing: Status,
}

impl Progress {
    fn steps(&self) -> [(&'static str, &'static str, Status); 4] {
        [
            ("/app/admin/firm", "Firm details", self.firm),
            ("/app/admin/email", "Email", self.email),
            ("/app/admin/people", "People", self.people),
            ("/app/admin/sharing", "Sharing", self.sharing),
        ]
    }

    fn done(&self) -> usize {
        self.steps().iter().filter(|(_, _, status)| status.complete()).count()
    }
}

async fn firm_status(s: &AppState) -> Status {
    let Some(store) = s.firm_settings.clone() else { return Status::NotSetUp };
    match tokio::task::spawn_blocking(move || store.read()).await {
        Ok(Ok(firm)) => match (firm.firm_name, firm.firm_address) {
            (Some(_), Some(_)) => Status::Done,
            (None, None) => Status::NotSetUp,
            _ => Status::Attention,
        },
        _ => Status::Unknown,
    }
}

fn email_status(mail_on: bool, mail: Option<&MailStatus>) -> Status {
    if !mail_on {
        return Status::NotSetUp;
    }
    match mail {
        None => Status::Unknown,
        Some(m) if !m.worker_running || m.last_failure_at > m.last_success_at => Status::Attention,
        Some(m) if m.last_success_at.is_none() => Status::Configured,
        Some(_) => Status::Done,
    }
}

async fn progress(s: &AppState, token: &str, mail: Option<&MailStatus>, members: Option<&[linchpin_auth_client::members::Member]>) -> Progress {
    let people = members.map_or(Status::Unknown, |list| Status::set(list.iter().filter(|m| m.active).count() > 1));
    let sharing = match members {
        _ if s.share_management.is_none() => Status::NotSetUp,
        Some(list) => people::has_sender(s, token, list).await.map_or(Status::Unknown, Status::set),
        None => Status::Unknown,
    };
    Progress { firm: firm_status(s).await, email: email_status(s.mail_on(), mail), people, sharing }
}

pub(super) async fn next(s: &AppState, token: &str) -> String {
    let (mail, members) = tokio::join!(read_mail_status(s), people::members(s, token));
    let progress = progress(s, token, mail.as_ref(), members.as_deref()).await;
    let steps = progress.steps();
    let Some((href, label, _)) = steps.iter().find(|(_, _, status)| !status.complete()) else { return String::new() };
    format!(r#"<p class="setup-next">Setup: {} of {} done. Next: <a href="{href}">{label}</a></p>"#, progress.done(), steps.len())
}

/// The page with a different firm form, for a save that did not work.
pub(super) async fn with_firm_form(s: &AppState, token: &str, user: &str, status: StatusCode, form: String) -> Response {
    render(s, token, user, status, "", Some("firm"), Some(form)).await
}

async fn render(s: &AppState, token: &str, user: &str, status: StatusCode, note: &str, open: Option<&str>, firm_form: Option<String>) -> Response {
    let firm_form = match firm_form {
        Some(form) => form,
        None => firm_details::saved_form(s, From::Onboarding).await,
    };
    let (mail, members) = tokio::join!(read_mail_status(s), people::members(s, token));
    let progress = progress(s, token, mail.as_ref(), members.as_deref()).await;
    let mail_on = s.mail_on();
    let people_status = progress.people;
    let team = match &members {
        Some(members) => people::summary(s, members).await,
        None => Message::warn("Linchpin cannot read the list of people. Try again later.").to_string(),
    };
    let alone = if people_status == Status::Done { "" } else { "<p>If you work alone, skip this step.</p>" };
    let steps = [
        Step { id: "firm", title: "Firm details", status: progress.firm, body: firm_form },
        Step {
            id: "email",
            title: "Email",
            status: progress.email,
            body: sign_in_email_warning(mail.as_ref()) + &mail_setting_html(s, mail.as_ref()),
        },
        Step {
            id: "people",
            title: "People",
            status: people_status,
            body: format!("{alone}{team}{}<p><a href=\"/app/admin/people\">Manage people</a></p>", people::add_form(mail_on, From::Onboarding)),
        },
        Step {
            id: "sharing",
            title: "Sharing",
            status: progress.sharing,
            body: if s.share_management.is_some() {
                format!(
                    "<p>Each person who shares files must be a Share sender. Start with your own account.</p>\
                     <p><a href=\"/app/admin/people/{user}#h-share\">Open your Share access</a></p>"
                )
            } else {
                "<p>Share is not set up on this server. The server operator sets it up.</p>".to_owned()
            },
        },
    ];
    let link = |href: &str, label: &str, words: &str| format!("<p>{words}</p><p><a href=\"{href}\">{label}</a></p>");
    let optional = [
        Step {
            id: "signing",
            title: "Signing",
            status: Status::set(s.sign.is_some()),
            body: link("/app/admin/signing", "Open Signing", "Clients sign documents online. You can change the text of the invitation."),
        },
        Step {
            id: "plugins",
            title: "Plugins",
            status: if s.plugins.is_some() { Status::Unknown } else { Status::NotSetUp },
            body: link("/app/admin/plugins", "Manage plugins", "Plugins add tools from other services. Each plugin needs its own access."),
        },
        Step {
            id: "recording",
            title: "Recording",
            status: Status::set(s.capture.is_some()),
            body: link("/app/admin/recording", "Open Recording", "Staff record meetings, and this server makes the transcripts."),
        },
    ];
    let done = progress.done();
    // One step is open: the one that the person used, or the first one with work to do.
    let open = open.or_else(|| steps.iter().find(|step| !step.status.complete()).map(|step| step.id));
    let list = |steps: &[Step]| -> String { steps.iter().map(|step| step.html(open == Some(step.id))).collect() };
    let main = format!(
        "<h1>Get started with Linchpin</h1>{note}\
         <p role=\"status\">{done} of {} steps done</p>\
         <p class=\"muted\">Set up email before you add people, because each new person signs in with an emailed code. \
         Each status shows the settings on this server. It does not confirm that a service works.</p>\
         <ol class=\"setup-steps\" aria-label=\"Firm setup checklist\">{}</ol>\
         <h2 id=\"h-optional\">Optional</h2><ul class=\"setup-steps\" aria-labelledby=\"h-optional\">{}</ul>",
        steps.len(),
        list(&steps),
        list(&optional)
    );
    let shell = Shell::new(s, read_firm_name(s).await).signed_in(token);
    page(status, "Get started", "/app/admin/onboarding", &shell, &main)
}

#[derive(serde::Deserialize)]
pub(super) struct DoneQuery {
    pub(super) done: Option<String>,
}

/// Administrator-only destination after initial sign-in.
pub(super) async fn show(State(s): State<AppState>, headers: HeaderMap, Query(q): Query<DoneQuery>) -> Response {
    let (token, user) = match admin_gate(&s, &headers).await {
        Ok(admin) => admin,
        Err(response) => return *response,
    };
    let (note, open) = match q.done.as_deref() {
        Some("firm") => (Message::good("Firm details saved.").to_string(), None),
        Some(key) => match people::added_message(key) {
            Some(message) => (message.to_string(), Some("people")),
            None => (mail_changed_message(key).map(|message| message.to_string()).unwrap_or_default(), None),
        },
        None => (String::new(), None),
    };
    navigation(render(&s, &token, &user, StatusCode::OK, &note, open, None).await, &headers, &session_tag(&token))
}
