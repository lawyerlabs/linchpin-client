//! Native opt-in confirmation, immutable dispatch worker and read-only status recovery.
use super::{Button, Env, SignApp, Text, reveal_focus};
use crate::submission::{DevelopmentService, Error, Intent, Snapshot, State, VerifiedReply, journal_path};
use craft_ui_shell::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft_ui_shell::dialog::Dialog;
use craft_ui_shell::runtime::focus::Initial;
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver, TryRecvError},
};

pub(super) mod text {
    pub const SEND: &str = "Send (development)";
    pub const CONFIRM: &str = "Confirm Send";
    pub const CANCEL: &str = "Keep preparing";
    pub const CHECK: &str = "Check submission status";
    pub const DEVELOPMENT: &str = "Development signing connection · synthetic data only. Real-user Send is unavailable.";
    pub const CONFIRM_NOTE: &str =
        "Confirming uploads this reviewed PDF and submits the listed recipients and fields. Provider acceptance does not confirm email delivery.";
    pub const SUBMITTING: &str = "Submitting the confirmed package. Do not send it again.";
    pub const ACCEPTED_STATUS: &str = "Submission accepted. Delivery remains unconfirmed.";
    pub const ACCEPTED: &str = "The provider accepted this package. Email delivery is not confirmed.";
    pub const UNKNOWN: &str = "Submission outcome is unverified. Do not send again; check its status.";
    pub const UNREADABLE: &str = "Submission status cannot be read on this device. Sending is blocked.";
    pub const STORAGE_REJECTED: &str =
        "The signing service could not record this request. Nothing was dispatched. Restore the service and review again before a new Send.";
    pub const RECORDED: &str = "Local draft saved. A submission record exists; its status is shown below.";
    pub const REVIEW_LOCAL: &str = "Local review ready. The existing submission is unchanged.";
    pub const EXISTING_REVIEW: &str = "This local review does not change the package already submitted.";
}

#[derive(Default)]
pub(super) struct Sending {
    service: Option<DevelopmentService>,
    intent: Option<Intent>,
    path: Option<PathBuf>,
    problem: Option<Error>,
    confirm: Option<Snapshot>,
    focus_return: Option<egui::Id>,
    worker: Option<Receiver<crate::submission::Result<VerifiedReply>>>,
}
impl Sending {
    pub(super) fn take_focus(&mut self, target: egui::Id) -> bool {
        if self.focus_return != Some(target) {
            return false;
        }
        self.focus_return = None;
        true
    }
    pub(super) fn has_record(&self) -> bool {
        self.intent.is_some() || self.problem.is_some()
    }
    pub(super) fn is_busy(&self) -> bool {
        self.worker.is_some()
    }
}
impl SignApp {
    /// Explicitly opts this app instance into the loopback-only development API.
    pub fn with_development_service(mut self, service: DevelopmentService) -> Self {
        self.sending.service = Some(service);
        self
    }
    pub fn submission_state(&self) -> Option<State> {
        self.sending.intent.as_ref().map(Intent::state)
    }

    pub(super) fn reset_submission(&mut self) {
        let service = self.sending.service.take();
        self.sending = Sending { service, path: self.doc_draft.as_deref().map(journal_path), ..Default::default() };
        self.load_submission();
    }
    fn load_submission(&mut self) {
        let Some(path) = &self.sending.path else { return };
        self.sending.intent = None;
        self.sending.problem = None;
        match Intent::load(path) {
            Ok(intent) => {
                let matches = intent
                    .as_ref()
                    .is_none_or(|intent| self.prep.as_ref().is_some_and(|prep| super::hex(&prep.pdf().digest()) == intent.pdf_digest()));
                if matches {
                    self.sending.intent = intent;
                } else {
                    self.sending.problem = Some(Error::Protocol);
                }
            }
            Err(error) => self.sending.problem = Some(error),
        }
    }
    fn send_problem(&self) -> Option<&'static str> {
        if self.sending.service.is_none() {
            return Some(super::text::SEND_UNAVAILABLE);
        }
        if self.sending.worker.is_some() {
            return Some(text::SUBMITTING);
        }
        if self.sending.problem.is_some() {
            return Some(text::UNREADABLE);
        }
        if self.sending.intent.as_ref().zip(self.sending.service.as_ref()).is_some_and(|(intent, service)| intent.check_service(service).is_err()) {
            return Some("Restore the original connection or account to check this submission.");
        }
        if self.sending.intent.as_ref().is_some_and(|intent| intent.state() != State::Rejected) {
            return Some(text::UNKNOWN);
        }
        if self.draft_choice || self.blocked.is_some() || self.lock.is_none() || self.doc_draft.is_none() {
            return Some("Open and resume the owned local draft before Send.");
        }
        let Some(prep) = &self.prep else { return Some("Open a PDF before Send.") };
        if prep.review_snapshot().is_none() {
            return Some("Review the draft before Send.");
        }
        if prep.autosave_error().is_some() {
            return Some("Save the draft successfully before Send.");
        }
        if prep.recipients().iter().any(|recipient| recipient.email.is_empty()) {
            return Some("Enter every recipient's email before Send.");
        }
        None
    }
    pub(super) fn send_action(&mut self, ui: &mut egui::Ui, show_disabled: bool) {
        if self.sending.service.is_none() && (!show_disabled || self.workspace.narrow) {
            return;
        }
        let label = if self.sending.service.is_some() { text::SEND } else { super::text::SEND_LABEL };
        let problem = self.send_problem();
        let reviewing = self.workspace.review_open
            || (self.workspace.mobile.active() && self.workspace.mobile.surface == linchpin_workspace::responsive::Surface::Tools);
        let variant = if reviewing && self.sending.service.is_some() { craft_theme::Variant::PRIMARY } else { craft_theme::Variant::GHOST };
        let button = Button::new(craft_ui_shell::runtime::env::Word::plain(label))
            .variant(variant)
            .size(craft_theme::ControlSize::Sm)
            .id(egui::Id::unique("sign-confirmed-send"))
            .enabled(problem.is_none())
            .show(ui);
        if self.sending.take_focus(button.response.id) {
            button.request_focus();
        }
        reveal_focus(ui, &button.response);
        if let Some(problem) = problem {
            button.response.clone().on_disabled_hover_text(problem);
        }
        if button.clicked() {
            let snapshot = self
                .sending
                .service
                .as_ref()
                .zip(self.prep.as_ref())
                .ok_or(Error::Invalid("Open and review a draft before Send."))
                .and_then(|(service, prep)| Snapshot::reviewed(prep, service.destination()));
            match snapshot {
                Ok(snapshot) => {
                    self.sending.confirm = Some(snapshot);
                }
                Err(error) => self.status = error.to_string(),
            }
        }
    }
    pub(super) fn submission_status(&mut self, ui: &mut egui::Ui) {
        if self.sending.service.is_some() {
            Text::new(text::DEVELOPMENT).role(craft_theme::TypeRole::Caption).show(ui);
        }
        if !self.sending.has_record() {
            return;
        }
        let message = self.sending.intent.as_ref().map_or(text::UNREADABLE, |intent| match intent.state() {
            State::Accepted => text::ACCEPTED,
            State::Pending => text::SUBMITTING,
            State::Unknown => text::UNKNOWN,
            State::Rejected => rejection_message(intent.reason()),
        });
        Text::new(message).show(ui);
        if self.sending.intent.as_ref().is_some_and(|intent| intent.state() == State::Rejected) {
            return;
        }
        let check = Button::new(text::CHECK).enabled(self.sending.service.is_some() && self.sending.worker.is_none()).show(ui);
        reveal_focus(ui, &check.response);
        check.response.clone().on_hover_text("Reads the recorded result. Never submits or retries a package.");
        if check.clicked() {
            self.check_submission(ui.ctx());
        }
    }
    fn check_submission(&mut self, ctx: &egui::Context) {
        if self.sending.worker.is_some() {
            return;
        }
        if self.sending.intent.is_none() {
            self.load_submission();
        }
        let Some(intent) = self.sending.intent.clone() else {
            self.status = text::UNREADABLE.to_owned();
            return;
        };
        let Some(service) = self.sending.service.clone() else { return };
        self.start_submission_worker(ctx, "Checking submission status. No package is being sent.", move || service.check(&intent));
    }
    pub(super) fn poll_submission(&mut self, ctx: &egui::Context) {
        let Some(worker) = &self.sending.worker else { return };
        let answer = match worker.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(Error::Protocol),
        };
        self.sending.worker = None;
        let (Some(intent), Some(path)) = (self.sending.intent.as_mut(), self.sending.path.as_ref()) else { return };
        self.status = match intent.apply(path, answer) {
            Ok(()) => match intent.state() {
                State::Accepted => text::ACCEPTED_STATUS,
                State::Rejected => rejection_message(intent.reason()),
                _ => text::UNKNOWN,
            }
            .to_owned(),
            Err(error) => error.to_string(),
        };
        craft_ui_shell::runtime::access::announce(ctx, &self.status, craft_ui_shell::runtime::access::Politeness::Polite);
    }
    fn start_submission_worker(
        &mut self,
        ctx: &egui::Context,
        message: &'static str,
        task: impl FnOnce() -> crate::submission::Result<VerifiedReply> + Send + 'static,
    ) {
        let (sender, receiver) = mpsc::channel();
        let repaint = ctx.clone();
        match std::thread::Builder::new().name("sign-submission".into()).spawn(move || {
            let _ = sender.send(task());
            repaint.request_repaint();
        }) {
            Ok(_) => {
                self.sending.worker = Some(receiver);
                self.status = message.to_owned();
            }
            Err(_) => {
                if let (Some(intent), Some(path)) = (self.sending.intent.as_mut(), self.sending.path.as_ref()) {
                    let _ = intent.apply(path, Err(Error::Connection));
                }
                self.status = Error::Connection.to_string();
            }
        }
    }
    fn confirm_submission(&mut self, ctx: &egui::Context, candidate: Snapshot) {
        if self.send_problem().is_some() {
            self.status = "The request changed or is blocked. Review again before Send.".to_owned();
            return;
        }
        let Some(service) = self.sending.service.clone() else { return };
        let current = self
            .prep
            .as_ref()
            .ok_or(Error::Invalid("The reviewed document is no longer open."))
            .and_then(|prep| Snapshot::reviewed(prep, service.destination()));
        if !current.as_ref().is_ok_and(|current| current.digest() == candidate.digest()) {
            self.status = "The request changed. Review again before Send.".to_owned();
            return;
        }
        let Some(path) = self.sending.path.clone() else {
            self.status = Error::Local.to_string();
            return;
        };
        // Only a known pre-dispatch rejection permits a new explicit confirmed intent.
        self.sending.intent = None;
        match Intent::begin(&path, &candidate, &service) {
            Ok(intent) => {
                let mut worker_intent = intent.clone();
                self.sending.intent = Some(intent);
                self.start_submission_worker(ctx, text::SUBMITTING, move || service.submit(&mut worker_intent, &candidate));
            }
            Err(error) => {
                self.load_submission();
                self.status = error.to_string();
            }
        }
    }
    pub(super) fn submission_confirmation(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let Some(snapshot) = self.sending.confirm.clone() else { return };
        let mut confirm = false;
        let mut cancel = false;
        let mut open = true;
        let response = Dialog::new(text::CONFIRM)
            .id(egui::Id::unique("sign-confirm-send-dialog"))
            .opened(Bind::bound(&mut open))
            .closable(false)
            .initial_focus(Initial::First)
            .footer(|ui, footer| {
                let keep = Button::new(text::CANCEL).show(ui);
                cancel = keep.clicked();
                confirm = Button::new(text::CONFIRM).variant(craft_theme::Variant::PRIMARY).show(ui).clicked();
                if cancel || confirm {
                    footer.request_close();
                }
            })
            .show(ui, |ui, _| {
                crate::theme::LinchpinTheme::apply_egui(ui);
                let tokens = Env::of(ui).tokens.clone();
                ui.set_max_width((ctx.content_rect().width() - tokens.space.pad.control * 4.0).max(0.0).min(tokens.size.length.field.md * 2.0));
                Text::new(text::DEVELOPMENT).show(ui);
                Text::new(text::CONFIRM_NOTE).show(ui);
                Text::new(format!("Request title: {}", snapshot.title())).show(ui);
                Text::new(format!("Filing destination: {}", snapshot.destination())).show(ui);
                for recipient in snapshot.recipients() {
                    Text::new(format!("{} · {}", recipient.name, recipient.email)).show(ui);
                }
                for field in snapshot.fields() {
                    let recipient = snapshot.recipients().get(field.recipient).map_or("Recipient unavailable", |recipient| recipient.name.as_str());
                    Text::new(format!("{} · page {} · {recipient}", field.kind, field.page)).show(ui);
                }
                Text::new(format!("Message: {}", snapshot.message())).show(ui);
                Text::new(format!("Destination note: {}", snapshot.destination_note())).show(ui);
            });
        if !open || response.closed.is_some() || cancel || confirm {
            self.sending.confirm = None;
            ctx.request_repaint();
            let focus = if confirm || self.send_problem().is_some() { "sign-request-open" } else { "sign-confirmed-send" };
            self.sending.focus_return = Some(egui::Id::unique(focus));
            if confirm && !cancel {
                self.confirm_submission(&ctx, snapshot);
            }
        }
    }
}
fn rejection_message(reason: Option<&str>) -> &'static str {
    match reason {
        Some("state_unavailable") => text::STORAGE_REJECTED,
        Some("allowance_exhausted") => {
            "This deployment has used its five accepted sends for this UTC month. Nothing was dispatched for this request."
        }
        Some("destination_mismatch" | "destination_unavailable") => {
            "The filing destination was not approved. Nothing was dispatched for this request."
        }
        _ => "The request was rejected before dispatch. Correct the details and review again before a new Send.",
    }
}
