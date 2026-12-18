use crate::share_management::{Connection, Device, Enrolment, Failure, Sender, StorageStatus, Verification, VerificationContext};
use crate::ui::{live_read_status, section_heading};
use craft_ui_shell::{
    buttons::Button,
    contract::{Props, Show},
    display::Text,
    runtime::env::Word,
};
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

pub(crate) struct SharePanel {
    connection: Connection,
    pending: Option<mpsc::Receiver<Result<Reply, Failure>>>,
    senders: Vec<Sender>,
    devices: Vec<Device>,
    selected: Option<String>,
    code: Option<Enrolment>,
    confirm: Option<Action>,
    focus_confirmation: bool,
    staff: Vec<linchpin_auth_client::StaffUser>,
    verification: Option<Verification>,
    verification_pending: bool,
    verification_status: &'static str,
    restore_verification_focus: bool,
    context_pending: Option<mpsc::Receiver<Result<VerificationContext, Failure>>>,
    context_checked: Option<Instant>,
    message: &'static str,
}

enum Action {
    Staff,
    List,
    Devices(String),
    Add(String, String),
    Disable(String),
    Revoke(String),
    Issue(String),
    Verify,
}
enum Reply {
    Staff(Vec<linchpin_auth_client::StaffUser>),
    Senders(Vec<Sender>),
    Devices(Vec<Device>),
    Changed,
    Code(Enrolment),
    Verification(Verification),
}

impl SharePanel {
    pub(crate) fn same_connection(&self, connection: &Connection) -> bool {
        self.connection.same_settings(connection)
    }

    pub(crate) fn leave(&mut self) {
        self.code = None;
        self.confirm = None;
        self.restore_verification_focus = false;
        if self.pending.take().is_some() {
            if std::mem::take(&mut self.verification_pending) {
                self.verification_status = "The check may have completed. Check Share before trying again.";
            } else {
                self.message = "The action may have completed. Check Share before trying again.";
            }
        }
    }
    pub(crate) fn new(connection: Connection) -> Self {
        Self {
            connection,
            pending: None,
            senders: Vec::new(),
            devices: Vec::new(),
            selected: None,
            code: None,
            confirm: None,
            focus_confirmation: false,
            staff: Vec::new(),
            verification: None,
            verification_pending: false,
            verification_status: "The Share check has not been run.",
            restore_verification_focus: false,
            context_pending: None,
            context_checked: None,
            message: "Check Share senders to begin.",
        }
    }
    fn start(&mut self, action: Action, ctx: &egui::Context) {
        self.code = None;
        self.confirm = None;
        if matches!(action, Action::Devices(_)) {
            self.devices.clear();
        }
        if matches!(action, Action::Verify) {
            self.verification = None;
            self.context_pending = None;
            self.context_checked = None;
            self.verification_pending = true;
            self.verification_status = "Checking the test share…";
        } else {
            self.verification_pending = false;
            self.message = "Checking Share…";
        }
        let connection = self.connection.clone();
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = match action {
                Action::Staff => connection.staff().map(Reply::Staff),
                Action::List => connection.senders().map(Reply::Senders),
                Action::Devices(id) => connection.devices(&id).map(Reply::Devices),
                Action::Add(user, name) => connection.add_sender(&user, &name).map(|_| Reply::Changed),
                Action::Disable(id) => connection.disable(&id).map(|_| Reply::Changed),
                Action::Revoke(id) => connection.revoke(&id).map(|_| Reply::Changed),
                Action::Issue(id) => connection.issue(&id).map(Reply::Code),
                Action::Verify => connection.verify().map(Reply::Verification),
            };
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
    fn poll(&mut self) {
        let Some(pending) = &self.pending else { return };
        let result = match pending.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err(Failure::Unavailable),
        };
        self.pending = None;
        let verification_pending = std::mem::take(&mut self.verification_pending);
        match result {
            Ok(Reply::Staff(staff)) => {
                self.staff = staff;
                self.message = "Firm people updated.";
            }
            Ok(Reply::Senders(senders)) => {
                self.senders = senders;
                self.devices.clear();
                self.selected = None;
                self.message = "Share senders updated.";
            }
            Ok(Reply::Devices(devices)) => {
                self.devices = devices;
                self.message = "Share devices updated.";
            }
            Ok(Reply::Changed) => {
                self.senders.clear();
                self.staff.clear();
                self.devices.clear();
                self.selected = None;
                self.message = "Action completed. Check Share senders again.";
            }
            Ok(Reply::Code(code)) => {
                self.code = Some(code);
                self.message = "Enrolment code issued. Share it securely with the sender.";
            }
            Ok(Reply::Verification(result)) => {
                self.verification_status = if result.recipient_verified {
                    "The test share was received and checked."
                } else {
                    "The test share could not be received and checked."
                };
                self.verification = Some(result);
                self.context_checked = Some(Instant::now());
            }
            Err(error) => {
                self.senders.clear();
                self.staff.clear();
                self.devices.clear();
                self.selected = None;
                self.code = None;
                if verification_pending {
                    self.verification = None;
                    self.context_pending = None;
                    self.context_checked = None;
                    self.verification_status = match error {
                        Failure::SignInRequired => "Sign in again to check Share.",
                        Failure::Denied => "Access denied. You cannot run the Share check.",
                        Failure::Unavailable | Failure::NotAvailable => "The Share check is unavailable. Check the connection and try again.",
                        Failure::ResultWithheld => "The check may have completed. Check Share before trying again.",
                        Failure::Conflict => "Another Share check is in progress. Try again later.",
                        Failure::InvalidResponse | Failure::InvalidRequest => "The Share check returned an invalid result.",
                    };
                } else {
                    self.verification = None;
                    self.context_pending = None;
                    self.context_checked = None;
                    self.verification_status = "Share access or connection changed. Run the check again.";
                }
                if !verification_pending {
                    self.message = match error {
                        Failure::SignInRequired => "Sign in again to manage Share.",
                        Failure::Denied => "Access denied. You cannot manage Share senders.",
                        Failure::Unavailable => "Share or Auth is unavailable. Check the connection and try again.",
                        Failure::ResultWithheld => "The action may have completed. Check Share before trying again.",
                        Failure::NotAvailable => "The Share installation, sender, or device is unavailable.",
                        Failure::Conflict => "The request conflicts with the current Share state. Check again.",
                        Failure::InvalidResponse => "Share returned an invalid response.",
                        Failure::InvalidRequest => "Share could not accept the request. Refresh and try again.",
                    };
                }
            }
        }
    }
    fn expire_code(&mut self, ctx: &egui::Context) {
        if let Some(code) = &self.code {
            let remaining = code.expires_at.saturating_sub(chrono::Utc::now().timestamp());
            if remaining <= 0 {
                self.code = None;
                self.message = "The enrolment code expired. Issue a new code if needed.";
            } else {
                ctx.request_repaint_after(std::time::Duration::from_secs(remaining as u64));
            }
        }
    }

    fn refresh_verification_context(&mut self, ctx: &egui::Context) {
        if let Some(pending) = &self.context_pending {
            let result = match pending.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => Some(Err(Failure::Unavailable)),
            };
            if let Some(result) = result {
                self.context_pending = None;
                if result.as_ref().is_ok_and(|context| self.verification.as_ref().is_some_and(|result| result.matches_context(context))) {
                    self.context_checked = Some(Instant::now());
                } else {
                    self.verification = None;
                    self.context_checked = None;
                    self.verification_status = "Share changed or could not be checked. Run the Share check again.";
                }
            }
        }
        let Some(checked) = self.context_checked else { return };
        if checked.elapsed() >= Duration::from_secs(90) {
            self.context_pending = None;
            self.context_checked = None;
            self.verification = None;
            self.verification_status = "Share changed or could not be checked. Run the Share check again.";
        } else if checked.elapsed() >= Duration::from_secs(60) && self.context_pending.is_none() {
            let connection = self.connection.clone();
            let (tx, rx) = mpsc::channel();
            self.context_pending = Some(rx);
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(connection.verification_context());
                ctx.request_repaint();
            });
        }
        ctx.request_repaint_after(Duration::from_secs(1));
    }

    fn show_verification(&mut self, ui: &mut egui::Ui, ready: bool) {
        section_heading(ui, "Share verification");
        live_read_status(ui, self.verification_status);
        Text::new(Word::plain("The built-in check sends a test file and does not use your Share allowance.")).show(ui);
        let check = Button::new(Word::plain("Run synthetic Share check")).enabled(ready).show(ui);
        if ready && std::mem::take(&mut self.restore_verification_focus) && ui.memory(|memory| memory.focused().is_none_or(|id| id == check.id)) {
            check.request_focus();
            check.scroll_to_me(None);
        }
        if check.clicked() {
            self.restore_verification_focus = check.has_focus();
            self.start(Action::Verify, ui.ctx());
        }
        if let Some(result) = &self.verification {
            if let Some(observed) = chrono::DateTime::from_timestamp(result.observed_at, 0) {
                let value = observed.format("%Y-%m-%d %H:%M UTC").to_string();
                ui.label(crate::ui::localized(ui, "Checked {time}").as_str().replace("{time}", &value));
            }
            ui.label(crate::ui::localized(ui, "Recipient origin: {origin}").as_str().replace("{origin}", &result.recipient_origin));
            Text::new(Word::plain(match result.storage_status {
                StorageStatus::Available => "Share storage was available during the check.",
                StorageStatus::Unverified => "Share storage remains unverified.",
            }))
            .show(ui);
            if !result.cleanup_complete {
                Text::new(Word::plain("Share could not confirm temporary cleanup.")).show(ui);
            }
            Text::new(Word::plain("This result applies to the configuration at the time of the check.")).show(ui);
            Text::new(Word::plain("Backup and restore remain unverified.")).show(ui);
        }
    }

    pub(crate) fn show(&mut self, ui: &mut egui::Ui) {
        self.poll();
        self.refresh_verification_context(ui.ctx());
        self.expire_code(ui.ctx());
        let ready = self.pending.is_none();
        self.show_verification(ui, ready);
        section_heading(ui, "Share senders");
        live_read_status(ui, self.message);
        if Button::new(Word::plain("Check Share senders")).enabled(ready).show(ui).clicked() {
            self.start(Action::List, ui.ctx());
        }
        Text::new(Word::plain("Issuing a new enrolment code invalidates any earlier unused code.")).show(ui);
        if self.senders.is_empty() && self.message == "Share senders updated." {
            Text::new(Word::plain("No Share senders.")).show(ui);
        }
        let mut action = None;
        for sender in &self.senders {
            ui.push_id(&sender.sender_id, |ui| {
                ui.label(&sender.display_name);
                Text::new(Word::plain(if sender.disabled_at.is_some() {
                    "Disabled"
                } else if sender.linked {
                    "Linked"
                } else {
                    "Not linked"
                }))
                .show(ui);
                let show = Button::new(Word::plain("Show devices")).enabled(ready).show(ui);
                name_for(ui, &show, "Show devices for {name}", &sender.display_name);
                if show.clicked() {
                    self.selected = Some(sender.sender_id.clone());
                    action = Some(Action::Devices(sender.sender_id.clone()));
                }
                let disable = Button::new(Word::plain("Disable sender")).enabled(ready && sender.disabled_at.is_none()).show(ui);
                name_for(ui, &disable, "Disable sender {name}", &sender.display_name);
                if disable.clicked() {
                    action = Some(Action::Disable(sender.sender_id.clone()));
                }
                let issue = Button::new(Word::plain("Issue enrolment code")).enabled(ready && sender.disabled_at.is_none() && sender.linked).show(ui);
                name_for(ui, &issue, "Issue enrolment code for {name}", &sender.display_name);
                if issue.clicked() {
                    action = Some(Action::Issue(sender.sender_id.clone()));
                }
            });
        }
        if let Some(sender) = self.selected.as_ref().and_then(|id| self.senders.iter().find(|sender| &sender.sender_id == id)) {
            ui.label(crate::ui::localized(ui, "Devices for {name}").as_str().replace("{name}", &sender.display_name));
            if self.devices.is_empty() && self.message == "Share devices updated." {
                Text::new(Word::plain("No enrolled devices.")).show(ui);
            }
        }
        for device in &self.devices {
            ui.push_id(&device.device_id, |ui| {
                let name =
                    if device.name.trim().is_empty() { crate::ui::localized(ui, "Unnamed device").as_str().to_owned() } else { device.name.clone() };
                ui.label(&name);
                if let Some(created) = chrono::DateTime::from_timestamp(device.created_at, 0) {
                    let date = created.format("%Y-%m-%d %H:%M UTC").to_string();
                    ui.label(crate::ui::localized(ui, "Enrolled {date}").as_str().replace("{date}", &date));
                }
                Text::new(Word::plain(if device.revoked_at.is_some() { "Revoked" } else { "Active" })).show(ui);
                let revoke = Button::new(Word::plain("Revoke device")).enabled(ready && device.revoked_at.is_none()).show(ui);
                name_for(ui, &revoke, "Revoke device {name}", &format!("{} ({})", name, device.device_id));
                if revoke.clicked() {
                    action = Some(Action::Revoke(device.device_id.clone()));
                }
            });
        }
        if let Some(code) = &self.code {
            ui.label(format!("Enrolment code: {}", code.code.as_str()));
            if let Some(expiry) = chrono::DateTime::from_timestamp(code.expires_at, 0) {
                ui.label(format!("Expires {} UTC", expiry.format("%Y-%m-%d %H:%M")));
            }
            if Button::new(Word::plain("Hide enrolment code")).show(ui).clicked() {
                self.code = None;
            }
        }
        section_heading(ui, "Add Share sender");
        if Button::new(Word::plain("Check firm people")).enabled(ready).show(ui).clicked() {
            action = Some(Action::Staff);
        }
        if self.staff.is_empty() && self.message == "Firm people updated." {
            Text::new(Word::plain("No active firm people.")).show(ui);
        }
        for person in &self.staff {
            ui.push_id(&person.user_id, |ui| {
                ui.label(&person.display_name);
                ui.label(&person.email);
                let add = Button::new(Word::plain("Add as Share sender")).enabled(ready).show(ui);
                name_for(ui, &add, "Add as Share sender {name}", &person.email);
                if add.clicked() {
                    action = Some(Action::Add(person.user_id.clone(), person.display_name.clone()));
                }
            });
        }
        if let Some(action) = action {
            if matches!(action, Action::Disable(_) | Action::Revoke(_)) {
                self.confirm = Some(action);
                self.focus_confirmation = true;
            } else {
                self.start(action, ui.ctx());
            }
        }
        if self.confirm.is_some() {
            live_read_status(ui, "Confirm this action. The sender or device will lose Share access.");
            match &self.confirm {
                Some(Action::Disable(id)) => {
                    if let Some(sender) = self.senders.iter().find(|sender| &sender.sender_id == id) {
                        ui.label(&sender.display_name);
                    }
                }
                Some(Action::Revoke(id)) => {
                    if let Some(device) = self.devices.iter().find(|device| &device.device_id == id) {
                        if device.name.trim().is_empty() {
                            Text::new(Word::plain("Unnamed device")).show(ui);
                        } else {
                            ui.label(&device.name);
                        }
                    }
                }
                _ => {}
            }
            let confirm = Button::new(Word::plain("Confirm access removal")).enabled(ready).show(ui);
            if std::mem::take(&mut self.focus_confirmation) {
                confirm.request_focus();
                confirm.scroll_to_me(None);
            }
            if confirm.clicked()
                && let Some(action) = self.confirm.take()
            {
                self.start(action, ui.ctx());
            }
            if Button::new(Word::plain("Cancel access removal")).show(ui).clicked() {
                self.confirm = None;
            }
        }
    }
}

fn name_for(ui: &egui::Ui, response: &egui::Response, template: &'static str, name: &str) {
    let label = crate::ui::localized(ui, template).as_str().replace("{name}", name);
    ui.ctx().accesskit_node_builder(response.id, |node| node.set_label(label));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel() -> SharePanel {
        let dir = tempfile::tempdir().expect("temporary directory");
        let path = dir.path().join("config.json");
        std::fs::write(&path, r#"{"auth_origin":"https://auth.example.test","auth_installation_id":"lpa_00000000000000000000000000000001","share_management_origin":"https://share.example.test","share_installation_id":"lps_00000000000000000000000000000002"}"#).expect("synthetic config");
        SharePanel::new(Connection::load(&path).expect("valid config"))
    }

    #[test]
    fn late_secret_is_discarded_when_leaving_the_task() {
        let mut panel = panel();
        let (tx, rx) = mpsc::channel();
        panel.pending = Some(rx);
        panel.leave();
        let result = tx.send(Ok(Reply::Code(Enrolment { code: zeroize::Zeroizing::new("SYNTHETIC".into()), expires_at: i64::MAX })));
        assert!(result.is_err());
        panel.poll();
        assert!(panel.code.is_none());
        assert!(panel.message.contains("may have completed"));
    }

    #[test]
    fn denial_clears_previously_shown_sender_information() {
        let mut panel = panel();
        panel.senders.push(Sender { sender_id: "snd_synthetic".into(), display_name: "Synthetic".into(), linked: true, disabled_at: None });
        let (tx, rx) = mpsc::channel();
        panel.pending = Some(rx);
        assert!(tx.send(Err(Failure::Denied)).is_ok());
        panel.poll();
        assert!(panel.senders.is_empty());
        assert!(panel.message.contains("denied"));
    }

    #[test]
    fn verification_results_are_discarded_if_the_panel_is_replaced() {
        let mut panel = panel();
        let (tx, rx) = mpsc::channel();
        panel.pending = Some(rx);
        panel.verification_pending = true;
        drop(panel);
        let result = Verification {
            auth_installation_id: "lpa_00000000000000000000000000000001".into(),
            share_installation_id: "lps_00000000000000000000000000000002".into(),
            recipient_origin: "https://share.example.test".into(),
            bundle_id: format!("sha256:{}", "a".repeat(64)),
            observed_at: 1_800_000_000,
            recipient_verified: true,
            storage_status: StorageStatus::Available,
            cleanup_complete: true,
        };
        assert!(tx.send(Ok(Reply::Verification(result))).is_err());
    }

    #[test]
    fn changed_bundle_invalidates_a_previous_verification() {
        let mut panel = panel();
        panel.verification = Some(Verification {
            auth_installation_id: "lpa_00000000000000000000000000000001".into(),
            share_installation_id: "lps_00000000000000000000000000000002".into(),
            recipient_origin: "https://share.example.test".into(),
            bundle_id: format!("sha256:{}", "a".repeat(64)),
            observed_at: 1_800_000_000,
            recipient_verified: true,
            storage_status: StorageStatus::Available,
            cleanup_complete: true,
        });
        panel.context_checked = Some(Instant::now());
        let (tx, rx) = mpsc::channel();
        panel.context_pending = Some(rx);
        tx.send(Ok(VerificationContext {
            auth_installation_id: "lpa_00000000000000000000000000000001".into(),
            share_installation_id: "lps_00000000000000000000000000000002".into(),
            recipient_origin: "https://share.example.test".into(),
            bundle_id: format!("sha256:{}", "b".repeat(64)),
        }))
        .expect("context receiver");
        panel.refresh_verification_context(&egui::Context::default());
        assert!(panel.verification.is_none());
        assert!(panel.verification_status.contains("changed"));
    }
}
