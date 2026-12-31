//! Get started links to the settings that own each step.

use super::icons::{Icon, Tone, state_html};
use super::ui::Message;
use super::{AppState, MailStatus, Shell, admin_gate, mail_changed_message, navigation, page, people, read_firm_name, read_mail_status, session_tag};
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
    Review,
}

impl Status {
    fn html(self) -> String {
        match self {
            Self::Done => state_html("Done", Icon::Check, Tone::Good),
            Self::NotSetUp => state_html("Not set up", Icon::Clock, Tone::Plain),
            Self::Attention => state_html("Needs attention", Icon::Warn, Tone::Warn),
            Self::Configured => state_html("Configured", Icon::Info, Tone::Info),
            Self::Review => state_html("Check status", Icon::Info, Tone::Info),
            Self::Unknown => state_html("Unavailable", Icon::Warn, Tone::Warn),
        }
    }
    fn complete(self) -> bool {
        matches!(self, Self::Done | Self::Configured)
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

async fn progress(s: &AppState, token: &str) -> Progress {
    let (mail, roster, settings) = tokio::join!(read_mail_status(s), people::members(s, token), super::read_firm_settings(s));
    let firm = match &settings {
        Ok(firm) => match (firm.firm_name.is_some(), firm.firm_address.is_some()) {
            (true, true) => Status::Done,
            (false, false) => Status::NotSetUp,
            _ => Status::Attention,
        },
        Err(super::FirmReadError::NotConfigured) => Status::NotSetUp,
        Err(super::FirmReadError::Unavailable) => Status::Unknown,
    };
    let members = roster.as_deref();
    let people = members.map_or(Status::Unknown, |list| {
        if list.iter().filter(|m| m.active).count() > 1 {
            Status::Done
        } else {
            match &settings {
                Ok(settings) => Status::set(people::solo_confirmed(list, settings)),
                Err(super::FirmReadError::Unavailable) => Status::Unknown,
                Err(_) => Status::NotSetUp,
            }
        }
    });
    let sharing = match members {
        _ if s.share_management.is_none() => Status::NotSetUp,
        Some(list) => people::has_sender(s, token, list).await.map_or(Status::Unknown, Status::set),
        None => Status::Unknown,
    };
    Progress { firm, email: email_status(s.mail_on(), mail.as_ref()), people, sharing }
}

pub(super) async fn next(s: &AppState, token: &str) -> String {
    let progress = progress(s, token).await;
    let steps = progress.steps();
    let Some((href, label, _)) = steps.iter().find(|(_, _, status)| !status.complete()) else { return String::new() };
    format!(r#"<p class="setup-next">Setup: {} of {} done. Next: <a href="{href}">{label}</a></p>"#, progress.done(), steps.len())
}

async fn render(s: &AppState, token: &str, user: &str, note: &str, open: Option<&str>) -> Response {
    use crate::sign_registration::StepStatus;
    let (progress, signing) = tokio::join!(progress(s, token), super::registration_state(s, user));
    let signing = Step {
        id: "signing",
        title: "Signing",
        status: match signing.step() {
            StepStatus::NotSetUp => Status::NotSetUp,
            StepStatus::CheckStatus => Status::Review,
            StepStatus::NeedsAttention => Status::Attention,
            StepStatus::Done => Status::Done,
            StepStatus::Unavailable => Status::Unknown,
        },
        body: link("/app/admin/signing", "Open Signing", "Clients sign documents online. You can change the text of the invitation."),
    };
    let main = checklist(progress, user, (s.share_management.is_some(), s.plugins.is_some(), s.capture.is_some()), signing, note, open);
    let shell = Shell::new(s, read_firm_name(s).await).signed_in(token);
    page(StatusCode::OK, "Get started", "/app/admin/onboarding", &shell, &main)
}

fn link(href: &str, label: &str, words: &str) -> String {
    format!("<p>{words}</p><p><a href=\"{href}\">{label}</a></p>")
}

fn checklist(
    progress: Progress,
    user: &str,
    (sharing, plugins, recording): (bool, bool, bool),
    signing: Step,
    note: &str,
    open: Option<&str>,
) -> String {
    let steps = [
        Step {
            id: "firm",
            title: "Firm details",
            status: progress.firm,
            body: link(
                "/app/admin/firm?from=onboarding",
                "Open Firm details",
                if progress.firm == Status::Unknown {
                    "Linchpin cannot read the firm details. Try again later."
                } else {
                    "Enter the firm name and postal address."
                },
            ),
        },
        Step {
            id: "email",
            title: "Email",
            status: progress.email,
            body: link(
                "/app/admin/email?from=onboarding",
                "Open Email",
                match progress.email {
                    Status::Configured => "Email is configured. No successful send has been recorded.",
                    Status::Done => "A successful send was recorded. This does not confirm inbox delivery.",
                    Status::Attention => "Check the mail worker and the last send attempt.",
                    Status::Unknown => "Linchpin cannot read the email status. Try again later.",
                    _ => "Set up email for sign-in codes and invitations.",
                },
            ),
        },
        Step {
            id: "people",
            title: "People",
            status: progress.people,
            body: link(
                "/app/admin/people?from=onboarding",
                "Manage people",
                if progress.people == Status::Unknown {
                    "Linchpin cannot check your team setup. Try again later."
                } else {
                    "Add your team or confirm that you work alone."
                },
            ),
        },
        Step {
            id: "sharing",
            title: "Sharing",
            status: progress.sharing,
            body: if sharing {
                format!(
                    "<p>At least one active person needs an enabled Share sender. Each person who shares files needs their own sender.</p>\
                     <p><a href=\"/app/admin/people/{user}?from=onboarding#h-share\">Open your Share access</a></p>"
                )
            } else {
                "<p>Share is not set up on this server. The server operator sets it up.</p>".to_owned()
            },
        },
    ];
    let optional = [
        signing,
        Step {
            id: "plugins",
            title: "Plugins",
            status: if plugins { Status::Review } else { Status::NotSetUp },
            body: link("/app/admin/plugins", "Manage plugins", "Plugins add tools from other services. Each plugin needs its own access."),
        },
        Step {
            id: "recording",
            title: "Recording",
            status: Status::set(recording),
            body: link("/app/admin/recording", "Open Recording", "Staff record meetings, and this server makes the transcripts."),
        },
    ];
    let done = progress.done();
    // One step is open: the one that the person used, or the first one with work to do.
    let open = open.or_else(|| steps.iter().find(|step| !step.status.complete()).map(|step| step.id));
    let list = |steps: &[Step]| -> String { steps.iter().map(|step| step.html(open == Some(step.id))).collect() };
    format!(
        "<h1>Get started with Linchpin</h1>{note}\
         <p role=\"status\">{done} of {} steps done</p>\
         <p class=\"muted\">Set up email before you add people, because each new person signs in with an emailed code. \
         Configured describes the setup on this server. It does not confirm that a service works.</p>\
         <ol class=\"setup-steps\" aria-label=\"Firm setup checklist\">{}</ol>\
         <h2 id=\"h-optional\">Optional</h2><ul class=\"setup-steps\" aria-labelledby=\"h-optional\">{}</ul>",
        steps.len(),
        list(&steps),
        list(&optional)
    )
}

#[cfg(any(test, feature = "catalog"))]
pub(super) fn sign_mockup(code_pending: bool, text: &str, target: &str) -> String {
    let progress = Progress { firm: Status::Done, email: Status::Done, people: Status::Done, sharing: Status::Done };
    let signing = Step {
        id: "signing",
        title: "Signing",
        status: if code_pending { Status::Review } else { Status::NotSetUp },
        body: link(target, "Open Signing", text),
    };
    checklist(progress, "sample-admin", (true, false, false), signing, "", Some("signing"))
}

#[derive(serde::Deserialize)]
pub(super) struct DoneQuery {
    pub(super) from: Option<String>,
    step: Option<String>,
    pub(super) done: Option<String>,
}

/// Administrator-only destination after initial sign-in.
pub(super) async fn show(State(s): State<AppState>, headers: HeaderMap, Query(q): Query<DoneQuery>) -> Response {
    let (token, user) = match admin_gate(&s, &headers).await {
        Ok(admin) => admin,
        Err(response) => return *response,
    };
    let (note, open) = match q.done.as_deref() {
        Some("share_sender_saved") => (Message::good("Share sender updated.").to_string(), Some("sharing")),
        Some("firm") => (Message::good("Firm details saved.").to_string(), Some("firm")),
        Some(key) => match people::added_message(key) {
            Some(message) => (message.to_string(), Some("people")),
            None => mail_changed_message(key).map(|message| (message.to_string(), Some("email"))).unwrap_or_default(),
        },
        None => (String::new(), q.step.as_deref().filter(|step| matches!(*step, "firm" | "people" | "email" | "sharing"))),
    };
    navigation(render(&s, &token, &user, &note, open).await, &headers, &session_tag(&token))
}
