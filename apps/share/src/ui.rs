//! Native Unified workspace over registered commands and the bounded sender worker.

use crate::commands::{Command, Controller};
use crate::composition::{NO_PASSWORD_WARNING, PASSWORD_HINT, PasswordMode};
use craft_theme::TypeRole;
use craft_ui_shell::buttons::{Button, IconButton};
use craft_ui_shell::contract::{Props, Show, ShowContainer, Trigger};
use craft_ui_shell::display::Text;
use craft_ui_shell::menu::{Menu, MenuItem};
use craft_ui_shell::runtime::{access, env::Word, frame::FrameInput};
use linchpin_share_client::DeviceStatus;
use linchpin_theme::LinchpinTheme;
use linchpin_workspace::{self as workspace, Layout, Region, Shell, Side};
use std::path::PathBuf;
use std::sync::Arc;
use zeroize::{Zeroize, Zeroizing};

#[derive(Clone, Copy)]
enum Intent {
    New,
    Close,
}

pub struct ShareApp {
    theme: LinchpinTheme,
    pub controller: Controller,
    note: String,
    server: String,
    code: Zeroizing<String>,
    name: String,
    first: Zeroizing<String>,
    second: Zeroizing<String>,
    expanded: [bool; 2],
    narrow_pane: Option<Side>,
    previous_narrow: bool,
    focus_toggle: Option<Side>,
    confirm: Option<Intent>,
    focus_confirm: bool,
    allow_close: bool,
    settings_open: bool,
    focus_message: bool,
    focus_back: bool,
}

impl ShareApp {
    pub fn install(ctx: &egui::Context, credentials: PathBuf) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let repaint = ctx.clone();
        Self::install_with_system(ctx, credentials, craft_ui_shell::runtime::env::SystemReader::start(move || repaint.request_repaint()))
    }

    pub fn install_with_system(
        ctx: &egui::Context,
        credentials: PathBuf,
        system: craft_ui_shell::runtime::env::SystemReader,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let theme = LinchpinTheme::load()?;
        craft_ui_shell::install(
            ctx,
            craft_ui_shell::InstallSpec::new(craft_host::target::ShellInfo::current(), Arc::new(craft_window::system::NoWindows)).system(system),
        )?;
        LinchpinTheme::install_fonts(ctx);
        let controller = Controller::new(credentials).map_err(std::io::Error::other)?;
        Ok(Self {
            theme,
            controller,
            note: String::new(),
            server: String::new(),
            code: Zeroizing::new(String::new()),
            name: "Linchpin Share".into(),
            first: Zeroizing::new(String::new()),
            second: Zeroizing::new(String::new()),
            expanded: [true, true],
            narrow_pane: None,
            previous_narrow: false,
            focus_toggle: None,
            confirm: None,
            focus_confirm: false,
            allow_close: false,
            settings_open: false,
            focus_message: false,
            focus_back: false,
        })
    }

    fn run(&mut self, ctx: &egui::Context, command: Command) {
        let _id = command.id();
        if let Ok(Some(text)) = self.controller.dispatch(command) {
            ctx.copy_text(text.to_string());
        }
        access::announce(ctx, &self.controller.status, access::Politeness::Polite);
        ctx.request_repaint();
    }

    fn new_draft(&mut self, ctx: &egui::Context, discard: bool) {
        self.run(ctx, Command::NewDraft { discard });
        if !self.controller.error {
            self.note.clear();
            self.first.zeroize();
            self.second.zeroize();
            self.settings_open = false;
            self.narrow_pane = None;
            self.focus_message = true;
        }
    }

    fn toggle(&mut self, ctx: &egui::Context, side: Side, narrow: bool) {
        if narrow {
            self.settings_open = false;
            self.narrow_pane = if self.narrow_pane == Some(side) { None } else { Some(side) };
        } else {
            let index = if side == Side::Start { 0 } else { 1 };
            self.expanded[index] = !self.expanded[index];
        }
        self.focus_toggle = Some(side);
        access::announce(ctx, "Workspace pane changed. The draft is retained.", access::Politeness::Polite);
    }

    fn toggle_button(&mut self, ui: &mut egui::Ui, side: Side, narrow: bool, expanded: bool) {
        let label = match (side, expanded) {
            (Side::Start, true) => "Collapse Options",
            (Side::Start, false) => "Expand Options",
            (Side::End, true) => "Collapse My shares",
            (Side::End, false) => "Expand My shares",
        };
        if workspace::pane_toggle(
            ui,
            egui::Id::unique(("share-pane", side == Side::Start)),
            side,
            label,
            expanded,
            self.focus_toggle == Some(side),
            None,
        ) {
            self.toggle(ui.ctx(), side, narrow);
        } else if self.focus_toggle == Some(side) {
            self.focus_toggle = None;
        }
    }

    fn options(&mut self, ui: &mut egui::Ui) {
        let edit = !self.controller.busy && !self.controller.stopped && !self.controller.view.ready;
        ui.add_enabled_ui(edit, |ui| {
            heading(ui, "Expires after");
            for (secs, label) in [(3600, "1 hour"), (86400, "1 day"), (604800, "7 days"), (2592000, "30 days")] {
                if ui.radio(self.controller.view.expiry == secs, label).clicked() {
                    self.run(ui.ctx(), Command::SetExpiry(secs));
                }
            }
            let mut read_once = self.controller.view.read_once;
            if ui.checkbox(&mut read_once, "Read once").changed() {
                self.run(ui.ctx(), Command::SetReadOnce(read_once));
            }
            heading(ui, "Password");
            let mode = self.controller.view.password_mode;
            if ui.radio(mode == PasswordMode::Generated, "Generated password").clicked() {
                self.run(ui.ctx(), Command::GeneratePassword);
            }
            if ui.radio(mode == PasswordMode::Off, "No password").clicked() {
                self.run(ui.ctx(), Command::DisablePassword);
            }
            let first = field(ui, "Custom password", &mut self.first, true, false);
            let second = field(ui, "Repeat password", &mut self.second, true, false);
            if first || second {
                self.run(ui.ctx(), Command::CustomPassword { first: self.first.clone(), second: self.second.clone() });
            }
            if self.controller.password_pending() {
                Text::new(Word::plain("Both password entries must match before review.")).show(ui);
            }
        });
        if self.controller.view.password_mode != PasswordMode::Off && button(ui, "Copy password", !self.controller.busy) {
            self.run(ui.ctx(), Command::CopyPassword);
        }
        Text::new(Word::plain(PASSWORD_HINT)).show(ui);
        if self.controller.view.password_mode == PasswordMode::Off {
            Text::new(Word::plain(NO_PASSWORD_WARNING)).show(ui);
        }
    }

    fn device_settings(&mut self, ui: &mut egui::Ui) {
        heading(ui, "Device");
        match &self.controller.device {
            DeviceStatus::NotEnrolled => {
                Text::new(Word::plain("Not enrolled")).show(ui);
            }
            DeviceStatus::Enrolled { server, .. } => {
                Text::new(format!("Enrolled with {server}")).show(ui);
            }
        }
        ui.add_enabled_ui(!self.controller.busy, |ui| {
            field(ui, "Server URL", &mut self.server, false, false);
            field(ui, "Enrolment code", &mut self.code, true, false);
            field(ui, "Device name", &mut self.name, false, false);
            if button(ui, "Enrol device", !self.server.is_empty() && !self.code.is_empty()) {
                let code = std::mem::replace(&mut self.code, Zeroizing::new(String::new()));
                self.run(ui.ctx(), Command::Enrol { server: self.server.clone(), code, name: self.name.clone() });
            }
            if button(ui, "Refresh device status", true) {
                self.run(ui.ctx(), Command::Status);
            }
            if button(ui, "Forget device", matches!(self.controller.device, DeviceStatus::Enrolled { .. })) {
                self.run(ui.ctx(), Command::Forget);
            }
        });
    }

    fn compose(&mut self, ui: &mut egui::Ui) {
        heading(ui, "Compose message");
        if matches!(self.controller.device, DeviceStatus::NotEnrolled) {
            Text::new(Word::plain("No enrolled device verified. Open Settings to enrol or check this device.")).show(ui);
        }
        ui.add_enabled_ui(!self.controller.busy && !self.controller.stopped && !self.controller.view.ready, |ui| {
            let note = edit_field(ui, "Note", &mut self.note, false, true);
            if self.focus_message && !self.controller.view.ready {
                note.request_focus();
                self.focus_message = false;
            }
            if note.changed() {
                self.run(ui.ctx(), Command::SetNote(self.note.clone()));
            }
            if button(ui, "Add file", true)
                && let Some(path) = pick_file(&translated(ui, "Add file"))
            {
                self.run(ui.ctx(), Command::AddFile(path));
            }
            Text::new(Word::plain("Files are read once into this draft. Later disk edits do not change reviewed bytes.")).show(ui);
            for (index, (name, size)) in self.controller.view.files.clone().into_iter().enumerate() {
                ui.horizontal(|ui| {
                    Text::new(format!("{name} — {size} bytes")).show(ui);
                    if Button::new(format!("{} {name}", translated(ui, "Remove"))).show(ui).clicked() {
                        self.run(ui.ctx(), Command::RemoveFile(index));
                    }
                });
            }
        });
        if let Some(review) = &self.controller.view.review {
            heading(ui, "Review summary");
            Text::new(review.manifest.note.clone()).show(ui);
            for file in &review.manifest.files {
                // Hashes must break within words instead of widening the review pane.
                let label = format!("{} — {} bytes\nSHA-256: {}", file.name, file.size, file.sha256);
                let mut text = egui::text::LayoutJob::simple(
                    label.clone(),
                    egui::TextStyle::Body.resolve(ui.style()),
                    ui.visuals().text_color(),
                    ui.available_width(),
                );
                text.wrap.break_anywhere = true;
                let response = ui.add(egui::Label::new(text).wrap());
                ui.ctx().accesskit_node_builder(response.id, |node| node.set_label(label));
            }
            Text::new(format!("Expiry: {} seconds · Read once: {} · Password: {}", review.expires_in_secs, review.read_once, review.has_password))
                .show(ui);
            Text::new(Word::plain("Check this exact content and the enrolled server before uploading.")).show(ui);
        }
        if self.controller.view.failed && button(ui, "Retry same upload", !self.controller.busy) {
            self.run(ui.ctx(), Command::Retry);
        }
        if self.controller.view.ready {
            let copy = Button::new(Word::plain("Copy link")).enabled(!self.controller.busy).show(ui);
            if self.focus_message && !self.controller.busy {
                copy.request_focus();
                self.focus_message = false;
            }
            if copy.clicked() {
                self.run(ui.ctx(), Command::CopyLink);
            }
        }
        if self.controller.view.ready {
            Text::new(Word::plain("The link is held only in this window. Copy it before closing.")).show(ui);
        }
    }

    fn shares(&mut self, ui: &mut egui::Ui) {
        if button(ui, "Refresh shares", !self.controller.busy) {
            self.run(ui.ctx(), Command::List);
        }
        if self.controller.shares.is_empty() {
            Text::new(Word::plain("No shares loaded. Refresh to check the server.")).show(ui);
        }
        for share in self.controller.shares.clone() {
            ui.separator();
            Text::new(format!("{}\nState: {:?}\nExpires: {}", share.share_id, share.state, share.expires_at)).show(ui);
            for opened in &share.opens {
                Text::new(format!("Opened at {} from {} · Completed: {}", opened.at, opened.ip, opened.completed)).show(ui);
            }
            if Button::new(format!("{} {}", translated(ui, "Delete"), share.share_id)).enabled(!self.controller.busy).show(ui).clicked() {
                self.run(ui.ctx(), Command::Delete(share.share_id));
            }
        }
    }

    fn open_settings(&mut self, ui: &egui::Ui) {
        let ctx = ui.ctx();
        self.settings_open = true;
        self.narrow_pane = None;
        self.focus_toggle = None;
        self.focus_back = true;
        access::announce(ctx, translated(ui, "Device settings opened. The message is retained."), access::Politeness::Polite);
        ctx.request_repaint();
    }

    fn request_new(&mut self, ctx: &egui::Context) {
        if self.controller.requires_confirmation() {
            self.confirm = Some(Intent::New);
            self.focus_confirm = true;
            // The opening keystroke must not activate the new modal's default button.
            ctx.input_mut(|input| {
                input.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
                input.consume_key(egui::Modifiers::NONE, egui::Key::Space);
            });
        } else {
            self.new_draft(ctx, false);
        }
    }

    fn message_header(&mut self, ui: &mut egui::Ui, narrow: bool) {
        let supporting = self.settings_open || self.narrow_pane.is_some();
        let title = if self.settings_open {
            "Device settings"
        } else {
            match self.narrow_pane {
                Some(Side::Start) => "Options",
                Some(Side::End) => "My shares",
                None => "New message",
            }
        };
        let title = translated(ui, title);
        let status = self.controller.status.clone();
        let header = ui.scope(|ui| {
            workspace::centre_header(ui, &title, Some(&status), |ui| {
                if self.controller.busy {
                    ui.spinner();
                }
                if supporting {
                    let back =
                        Button::new(Word::plain("Back to message")).variant(craft_theme::Variant::GHOST).size(craft_theme::ControlSize::Sm).show(ui);
                    if self.focus_back {
                        back.request_focus();
                        self.focus_back = false;
                    }
                    if back.clicked() {
                        self.settings_open = false;
                        self.narrow_pane = None;
                        self.focus_message = !self.controller.busy && !self.controller.stopped;
                        if !self.focus_message {
                            self.focus_toggle = Some(Side::Start);
                        }
                        access::announce(ui.ctx(), translated(ui, "Message restored. The draft is retained."), access::Politeness::Polite);
                    }
                } else if !self.controller.view.ready && !self.controller.view.failed {
                    let enabled = !self.controller.busy && !self.controller.stopped && !self.controller.password_pending();
                    if self.controller.view.review.is_some() {
                        if workspace::primary_action(ui, "Upload reviewed message", enabled) {
                            self.run(ui.ctx(), Command::Upload);
                        }
                    } else if workspace::primary_action(ui, "Review message", enabled) {
                        self.run(ui.ctx(), Command::Review);
                    }
                }
                if narrow {
                    let actions = IconButton::new(workspace::icon("menu"))
                        .label(Word::plain("Message actions"))
                        .tooltip(Word::plain("Message actions"))
                        .size(craft_theme::ControlSize::Sm)
                        .popup(craft_ui_shell::contract::PopupKind::Menu)
                        .show(ui);
                    Menu::new(Word::plain("Message actions menu")).opened_by(&actions.response, Trigger::Click).show(ui, |ui, _| {
                        if MenuItem::new(Word::plain("New message")).enabled(!self.controller.busy).show(ui).ran {
                            self.request_new(ui.ctx());
                        }
                        if MenuItem::new(Word::plain("Settings")).show(ui).ran {
                            self.open_settings(ui);
                        }
                    });
                } else if workspace::secondary_action(ui, "New message", !self.controller.busy) {
                    self.request_new(ui.ctx());
                }
            });
        });
        ui.ctx().accesskit_node_builder(header.response.id, |node| {
            node.set_role(egui::accesskit::Role::Status);
            node.set_label(status);
            node.set_live(egui::accesskit::Live::Polite);
        });
    }

    fn confirmation(&mut self, ctx: &egui::Context) {
        let Some(intent) = self.confirm else { return };
        egui::Modal::new(egui::Id::unique("share-unsent-message")).show(ctx, |ui| {
            heading(ui, "Leave this message?");
            let warning = if self.controller.view.ready {
                "This window holds the only copy of the link. Copy it before closing, or explicitly discard it. The share remains on the server."
            } else {
                "This draft is held only in memory. Discard it?"
            };
            Text::new(Word::plain(warning)).show(ui);
            let cancel = Button::new(Word::plain("Keep editing")).show(ui);
            if self.focus_confirm {
                cancel.request_focus();
                self.focus_confirm = false;
            }
            if cancel.clicked() || ui.input(|input| input.key_pressed(egui::Key::Escape)) {
                self.confirm = None;
                self.focus_back = self.settings_open || self.narrow_pane.is_some();
                self.focus_message = !self.focus_back;
            }
            let discard_label = if self.controller.view.ready { "Discard uncopied link" } else { "Discard unsent message" };
            if button(ui, discard_label, !self.controller.busy) {
                self.confirm = None;
                match intent {
                    Intent::New => self.new_draft(ctx, true),
                    Intent::Close => {
                        self.allow_close = true;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
            }
        });
    }
}

impl eframe::App for ShareApp {
    fn raw_input_hook(&mut self, ctx: &egui::Context, _: &mut egui::RawInput) {
        craft_ui_shell::shell::embed::before_input(ctx, |_| FrameInput::new(self.theme.root_env(ctx)));
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        craft_ui_shell::shell::embed::before_ui(ui.ctx(), frame);
        LinchpinTheme::apply_egui(ui);
        if self.controller.poll() {
            access::announce(ui.ctx(), &self.controller.status, access::Politeness::Polite);
        }
        if self.controller.busy {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
        }
        if ui.input(|input| input.viewport().close_requested())
            && !self.allow_close
            && (self.controller.busy || self.controller.requires_confirmation())
        {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if self.controller.busy {
                self.controller.status = "Wait for the current task before closing. Its upload status is not yet known.".into();
            } else {
                self.confirm = Some(Intent::Close);
                self.focus_confirm = true;
            }
        }
        let shell = Shell::of(ui);
        let narrow = !shell.fits_both(ui, 0);
        if narrow && !self.previous_narrow {
            self.narrow_pane = None;
            if !self.settings_open {
                self.focus_toggle = Some(Side::Start);
            }
        }
        if !narrow {
            self.narrow_pane = None;
        }
        self.previous_narrow = narrow;
        let layout = Layout {
            rails: [!narrow && !self.expanded[0], !narrow && !self.expanded[1]],
            panes: [!narrow && self.expanded[0], !narrow && self.expanded[1]],
            supporting_center: self.narrow_pane.is_some() || self.settings_open,
        };
        shell.show(ui, "share-workspace", layout, |ui, region| match region {
            Region::Rail(side) => {
                workspace::pane_header(ui, |_| {}, |ui| self.toggle_button(ui, side, narrow, false));
                if side == Side::Start {
                    let settings =
                        IconButton::new(workspace::icon("settings")).label(Word::plain("Settings")).tooltip(Word::plain("Settings")).show(ui);
                    if settings.clicked() {
                        self.open_settings(ui);
                    }
                }
            }
            Region::Pane(side) => {
                if side == Side::Start {
                    workspace::start_header(ui, "Share", |ui| self.toggle_button(ui, side, narrow, true));
                    workspace::start_footer(ui, None, |ui| {
                        if ui.button(translated(ui, "Device settings")).clicked() {
                            ui.close();
                            self.open_settings(ui);
                        }
                    });
                    workspace::pane_title(ui, "Options");
                } else {
                    workspace::pane_header(ui, |ui| workspace::pane_title(ui, "My shares"), |ui| self.toggle_button(ui, side, narrow, true));
                }
                workspace::pane_body(ui, if side == Side::Start { "share-options-body" } else { "share-list-body" }, |ui| {
                    egui::ScrollArea::vertical().id_salt(if side == Side::Start { "options" } else { "shares" }).show(ui, |ui| {
                        if side == Side::Start {
                            self.options(ui);
                        } else {
                            self.shares(ui);
                        }
                    });
                });
            }
            Region::Center => {
                self.message_header(ui, narrow);
                if narrow {
                    let env = craft_ui_shell::runtime::env::Env::of(ui);
                    let layout = if env.direction.is_rtl() {
                        egui::Layout::right_to_left(egui::Align::Center)
                    } else {
                        egui::Layout::left_to_right(egui::Align::Center)
                    };
                    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), env.tokens.size.control.md), layout, |ui| {
                        self.toggle_button(ui, Side::Start, true, self.narrow_pane == Some(Side::Start));
                        self.toggle_button(ui, Side::End, true, self.narrow_pane == Some(Side::End));
                    });
                }
                let (body, scroll) = if self.settings_open {
                    ("share-device-body", "device")
                } else {
                    match self.narrow_pane {
                        Some(Side::Start) => ("share-options-body", "options"),
                        Some(Side::End) => ("share-list-body", "shares"),
                        None => ("share-primary-body", "compose"),
                    }
                };
                workspace::pane_body(ui, body, |ui| {
                    egui::ScrollArea::vertical().id_salt(scroll).show(ui, |ui| {
                        if self.settings_open {
                            self.device_settings(ui);
                        } else {
                            match self.narrow_pane {
                                Some(Side::Start) => self.options(ui),
                                Some(Side::End) => self.shares(ui),
                                None => self.compose(ui),
                            }
                        }
                    });
                });
            }
        });
        self.confirmation(ui.ctx());
    }
}

/// Picks a file with the native dialog. Returns `None` on cancel. Never reads the file.
fn pick_file(title: &str) -> Option<PathBuf> {
    rfd::FileDialog::new().set_title(title).pick_file()
}

fn heading(ui: &mut egui::Ui, label: &'static str) -> egui::Response {
    let heading = Text::new(Word::plain(label)).role(TypeRole::Heading).show(ui);
    ui.ctx().accesskit_node_builder(heading.id, |node| node.set_role(egui::accesskit::Role::Heading));
    heading
}
fn button(ui: &mut egui::Ui, label: &'static str, enabled: bool) -> bool {
    Button::new(Word::plain(label)).enabled(enabled).show(ui).clicked()
}
fn field(ui: &mut egui::Ui, label: &'static str, value: &mut String, password: bool, multiline: bool) -> bool {
    edit_field(ui, label, value, password, multiline).changed()
}
fn edit_field(ui: &mut egui::Ui, label: &'static str, value: &mut String, password: bool, multiline: bool) -> egui::Response {
    let name = Text::new(Word::plain(label)).show(ui);
    let edit = if multiline {
        egui::TextEdit::multiline(value).desired_rows(8).char_limit(linchpin_share_workflow::manifest::MAX_NOTE)
    } else {
        egui::TextEdit::singleline(value).password(password)
    };
    ui.add(edit.desired_width(f32::INFINITY)).labelled_by(name.id)
}

fn translated(ui: &egui::Ui, label: &'static str) -> String {
    craft_ui_shell::runtime::env::Label::from(Word::plain(label)).resolved(&craft_ui_shell::runtime::env::Env::of(ui).words).as_str().to_owned()
}
