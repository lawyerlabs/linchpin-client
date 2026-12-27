//! Windows launcher for the seven-stage Windows setup bootstrap.
//!
//! Only the current stage is shown. Each stage revalidates itself on entry, and
//! verifying a release again invalidates every later stage and its prepared
//! state. The launcher owns workers, saved records and container state; the
//! cross-platform flow rules live in `linchpin_firm_setup::setup_wizard`.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    eprintln!("The Linchpin bootstrap runs on Windows.");
    std::process::ExitCode::FAILURE
}

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    use winsafe::prelude::*;

    match windows::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            let _ = winsafe::HWND::NULL.MessageBox(
                &format!("Linchpin Setup could not open its window. Please share this error with support:\n\n{error}"),
                "Linchpin Setup",
                winsafe::co::MB::OK | winsafe::co::MB::ICONERROR,
            );
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(windows)]
mod windows {
    use base64::{
        Engine,
        engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    };
    use craft_ui_shell::{
        runtime::frame::FrameInput,
        shell::embed::{self, CloseDecision},
    };
    use linchpin_firm_setup::{
        enrolment::configured_origin,
        prepare::{
            PilotError, mail_init, staff_pilot, tailscale,
            tailscale_auth::{ApprovalLink, read_output_line},
            tailscale_device, wslc,
        },
        release,
        setup_wizard::{Gate, Step, StepResult, Wizard},
    };
    use std::{
        collections::VecDeque,
        io::{self, BufReader, Read, Write},
        os::windows::process::CommandExt,
        process::{Command, Stdio},
        sync::{
            Arc,
            mpsc::{Receiver, SyncSender, TryRecvError, sync_channel},
        },
        time::Duration,
    };

    use linchpin_theme::LinchpinTheme;
    use winsafe::prelude::*;

    const INSTALL: &str = include_str!("../../../../deploy/firm/windows/install.ps1");

    /// A finished worker's verdict and the status to announce for its stage.
    struct Outcome {
        result: StepResult,
        status: &'static str,
    }

    fn outcome(result: StepResult, status: &'static str) -> Outcome {
        Outcome { result, status }
    }

    pub fn run() -> eframe::Result {
        let mut options = eframe::NativeOptions::default();
        options.viewport = options.viewport.with_icon(egui::IconData {
            rgba: include_bytes!("../../../../assets/linchpin-icon.rgba").to_vec(),
            width: 128,
            height: 128,
        });
        let mut graphics = eframe::egui_wgpu::WgpuSetupCreateNew::without_display_handle();
        // Some Windows Vulkan drivers crash while wgpu enumerates adapters.
        graphics.instance_descriptor.backends = eframe::wgpu::Backends::from_env().unwrap_or(eframe::wgpu::Backends::DX12);
        options.wgpu_options.wgpu_setup = graphics.into();
        eframe::run_native(
            "Linchpin Setup",
            options,
            Box::new(|cc| {
                let theme = LinchpinTheme::load()?;
                LinchpinTheme::install(&cc.egui_ctx)?;
                let logo = cc.egui_ctx.load_texture(
                    "linchpin-logo",
                    egui::ColorImage::from_rgba_unmultiplied([517, 126], include_bytes!("../../assets/linchpin-logo.rgba")),
                    egui::TextureOptions::LINEAR,
                );
                Ok(Box::new(Launcher {
                    theme,
                    logo,
                    wizard: Wizard::new(),
                    focused: None,
                    pending: None,
                    pending_is_stage: true,
                    output: VecDeque::new(),
                    browser_failed: false,
                    status: "",
                    candidate: None,
                    prepared: None,
                    approval: None,
                    device: None,
                    enrolled: None,
                    store_problem: None,
                    pilot: None,
                    synthetic_code: None,
                }))
            }),
        )
    }

    struct Launcher {
        theme: LinchpinTheme,
        logo: egui::TextureHandle,
        wizard: Wizard,
        focused: Option<Step>,
        pending: Option<Receiver<Event>>,
        /// Whether the running worker's verdict is recorded against the current stage.
        pending_is_stage: bool,
        output: VecDeque<String>,
        browser_failed: bool,
        status: &'static str,
        candidate: Option<Arc<release::VerifiedRelease>>,
        prepared: Option<Arc<wslc::PreparedImages>>,
        approval: Option<ApprovalLink>,
        device: Option<Arc<tailscale_device::StaffDevice>>,
        /// The enrolled deployment ID. Not secret.
        enrolled: Option<String>,
        store_problem: Option<&'static str>,
        pilot: Option<Arc<staff_pilot::RunningPilot>>,
        synthetic_code: Option<zeroize::Zeroizing<String>>,
    }

    fn browser_button(ui: &mut egui::Ui, label: &str, url: &str) -> bool {
        ui.button(label).clicked() && winsafe::HWND::NULL.ShellExecute("open", url, None, None, winsafe::co::SW::SHOWNORMAL).is_err()
    }

    fn action_button(ui: &mut egui::Ui, enabled: bool, label: &str) -> bool {
        ui.add_enabled(enabled, egui::Button::new(label)).clicked()
    }

    /// Blocking recovery notice. No action here may advance the stage.
    fn recovery_notice(ui: &mut egui::Ui) {
        ui.label("Recovery is required before Setup can continue. Contact your administrator and do not delete the saved records.");
    }

    impl eframe::App for Launcher {
        fn raw_input_hook(&mut self, ctx: &egui::Context, _: &mut egui::RawInput) {
            embed::before_input(ctx, |_| FrameInput::new(self.theme.root_env(ctx)));
        }

        fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
            // A running step keeps the window open.
            embed::logic(ctx, || if self.pending.is_some() { CloseDecision::Hold } else { CloseDecision::Close });
        }

        fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
            embed::before_ui(ui.ctx(), frame);
            LinchpinTheme::page(ui, |ui| self.show(ui));
        }
    }

    impl Launcher {
        fn show(&mut self, ui: &mut egui::Ui) {
            let ctx = ui.ctx().clone();
            self.drain();
            self.auto_run();
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                match self.wizard.step() {
                    Step::Prerequisites => self.show_prerequisites(ui),
                    Step::Release => self.show_release(ui),
                    Step::Images => self.show_images(ui),
                    Step::Device => self.show_device(ui),
                    Step::Enrolment => self.show_enrolment(ui),
                    Step::Stack => self.show_stack(ui),
                    Step::Onboarding => self.show_onboarding(ui),
                }
                self.nav(ui);
                if self.pending.is_some() {
                    ui.spinner();
                    ctx.request_repaint_after(Duration::from_millis(250));
                }
                if self.browser_failed {
                    ui.label("Windows could not open the browser. Check your default browser settings and try again.");
                }
                self.status_line(ui);
                self.output_log(ui);
            });
        }
    }

    impl Launcher {
        /// Collect every queued worker event. Returns once the worker finishes.
        fn drain(&mut self) {
            let Some(pending) = self.pending.take() else { return };
            let finished = loop {
                match pending.try_recv() {
                    Ok(Event::Output(line)) => self.push_output(line),
                    Ok(Event::Approval(link)) => self.approval = Some(link),
                    Ok(Event::SyntheticCode(code)) => self.synthetic_code = Some(code),
                    Ok(Event::Candidate(value)) => self.candidate = Some(value),
                    Ok(Event::Prepared(value)) => self.prepared = Some(value),
                    Ok(Event::Connected(value)) => self.device = Some(value),
                    #[cfg(feature = "protected-store")]
                    Ok(Event::Enrolled(deployment)) => {
                        self.enrolled = Some(deployment);
                        self.store_problem = None;
                    }
                    #[cfg(feature = "protected-store")]
                    Ok(Event::StoreProblem(text)) => self.store_problem = Some(text),
                    Ok(Event::PilotReady(value)) => self.pilot = Some(value),
                    Ok(Event::Done(outcome)) => break Some(outcome),
                    Err(TryRecvError::Disconnected) => {
                        break Some(outcome(StepResult::Failed, "Windows setup stopped unexpectedly. Close and reopen Linchpin Setup."));
                    }
                    Err(TryRecvError::Empty) => break None,
                }
            };
            match finished {
                Some(outcome) => {
                    self.approval = None;
                    self.status = outcome.status;
                    if self.pending_is_stage {
                        self.wizard.record(outcome.result);
                    } else {
                        self.wizard.finish_unrecorded();
                    }
                }
                None => self.pending = Some(pending),
            }
        }

        fn push_output(&mut self, line: String) {
            if self.output.len() == 24 {
                self.output.pop_front();
            }
            self.output.push_back(line);
        }

        /// Start a worker. Non-stage workers invalidate any earlier pass but cannot
        /// record a verdict; only a later stage worker can pass the stage again.
        fn spawn(&mut self, name: &'static str, records: bool, status: &'static str, work: impl FnOnce(SyncSender<Event>) + Send + 'static) {
            self.wizard.begin();
            self.pending_is_stage = records;
            let (sender, receiver) = sync_channel(128);
            match std::thread::Builder::new().name(name.into()).spawn(move || work(sender)) {
                Ok(_) => {
                    self.pending = Some(receiver);
                    self.status = status;
                }
                Err(_) => {
                    if records {
                        self.wizard.record(StepResult::Failed);
                    } else {
                        self.wizard.finish_unrecorded();
                    }
                    self.status = "Setup could not start this step. Close and reopen Linchpin Setup to try again.";
                }
            }
        }

        /// Prerequisites and the release check run automatically when their stage
        /// is entered, so re-entry and resume revalidate without an extra click.
        fn auto_run(&mut self) {
            if self.pending.is_some() || self.wizard.current_gate() != Gate::Idle {
                return;
            }
            match self.wizard.step() {
                Step::Prerequisites => self.spawn("linchpin-bootstrap", true, "Checking Windows prerequisites…", run_prerequisites),
                Step::Release => {
                    self.clear_downstream();
                    self.spawn("linchpin-release-preview", true, "Checking signed release metadata…", run_release);
                }
                Step::Images | Step::Device | Step::Enrolment | Step::Stack | Step::Onboarding => {}
            }
        }

        /// A new release verification invalidates every prepared, device, stack and
        /// onboarding result. The verified candidate itself is re-read by the worker.
        fn clear_downstream(&mut self) {
            self.candidate = None;
            self.prepared = None;
            self.device = None;
            self.enrolled = None;
            self.store_problem = None;
            self.pilot = None;
            self.synthetic_code = None;
            self.output.clear();
        }

        fn ready_to_act(&self) -> bool {
            self.pending.is_none() && self.wizard.current_gate() != Gate::Running
        }

        fn header(&mut self, ui: &mut egui::Ui, title: &str, detail: &str) {
            ui.add(egui::Image::new((self.logo.id(), egui::vec2(258.5, 63.0))).alt_text("Linchpin"));
            let step = self.wizard.step();
            let heading = ui.add(egui::Label::new(egui::RichText::new(title).heading()).sense(egui::Sense::focusable_noninteractive()));
            if self.focused != Some(step) {
                heading.request_focus();
                self.focused = Some(step);
                self.browser_failed = false;
            }
            ui.label(detail);
            ui.label("Synthetic pilot: use test data only.");
        }

        fn nav(&mut self, ui: &mut egui::Ui) {
            ui.separator();
            ui.horizontal(|ui| {
                if ui.add_enabled(self.wizard.can_go_back() && self.pending.is_none(), egui::Button::new("Back")).clicked() {
                    self.wizard.back();
                    self.status = "";
                }
                if ui.add_enabled(self.wizard.next_enabled(self.pending.is_some()), egui::Button::new("Next")).clicked() {
                    self.wizard.advance(self.pending.is_some());
                    self.status = "";
                }
                if ui.add_enabled(self.pending.is_none(), egui::Button::new("Close")).clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        }

        fn status_line(&self, ui: &mut egui::Ui) {
            if self.status.is_empty() {
                return;
            }
            let response = ui.label(self.status);
            ui.ctx().accesskit_node_builder(response.id, |node| {
                node.set_role(egui::accesskit::Role::Status);
                node.set_label(self.status);
                node.set_live(egui::accesskit::Live::Polite);
            });
        }

        fn output_log(&self, ui: &mut egui::Ui) {
            if self.output.is_empty() {
                return;
            }
            ui.separator();
            egui::ScrollArea::vertical().max_height(220.0).stick_to_bottom(true).show(ui, |ui| {
                for line in &self.output {
                    ui.label(line);
                }
            });
        }

        fn show_prerequisites(&mut self, ui: &mut egui::Ui) {
            self.header(
                ui,
                "Windows prerequisites",
                "Setup checks Windows 11 Pro or Enterprise (x64), Tailscale, the WSL container CLI and engine, and a probe file in your local LinchpinWindowsPilot folder.",
            );
            let mut failed = browser_button(ui, "Get Tailscale for Windows", "https://tailscale.com/download/windows");
            failed |= browser_button(ui, "Sign in to your Tailscale account", "https://login.tailscale.com/");
            failed |= browser_button(ui, "Get WSL from Microsoft Store", "https://aka.ms/wslstorepage");
            ui.label("If WSL needs a restart, restart Windows and reopen Setup using the same Windows account.");
            let label = if self.wizard.current_gate() == Gate::Idle { "Check prerequisites" } else { "Check again" };
            if action_button(ui, self.ready_to_act(), label) {
                self.wizard.enter(Step::Prerequisites);
            }
            self.browser_failed |= failed;
        }

        fn show_release(&mut self, ui: &mut egui::Ui) {
            self.header(
                ui,
                "Approved release",
                "Setup reads release.json beside itself, verifies the signature and published v2 metadata, and lists every image. Nothing is downloaded here.",
            );
            if let Some(release) = &self.candidate {
                let manifest = release.manifest();
                ui.label(format!("Release {} (revision {}).", manifest.release_id, manifest.revision));
                for image in &manifest.images {
                    ui.label(format!("{}: {}", image.role, image.reference));
                }
            }
            let label = if self.wizard.current_gate() == Gate::Idle { "Check the release" } else { "Check again" };
            if action_button(ui, self.ready_to_act(), label) {
                self.wizard.enter(Step::Release);
            }
        }

        fn show_images(&mut self, ui: &mut egui::Ui) {
            self.header(ui, "Download approved images", "Setup downloads and inspects every image in the verified release. You start the download.");
            if self.prepared.is_some() {
                ui.label("Approved images are downloaded and inspected.");
            }
            let ready = self.ready_to_act() && self.candidate.is_some();
            if action_button(ui, ready, "Download approved images")
                && let Some(candidate) = self.candidate.clone()
            {
                self.prepared = None;
                self.device = None;
                self.enrolled = None;
                self.pilot = None;
                self.synthetic_code = None;
                self.spawn("linchpin-download-release", true, "Downloading and inspecting approved images…", move |sender| {
                    run_images(sender, candidate)
                });
            }
        }

        fn show_device(&mut self, ui: &mut egui::Ui) {
            self.header(
                ui,
                "Private staff device",
                "Setup creates or resumes one private Tailscale device and reports its authenticated hostname. Approve it in your browser when asked.",
            );
            if let Some(device) = &self.device {
                ui.label(format!("Connected hostname: {}", device.hostname));
            }
            if let Some(link) = &self.approval {
                ui.label("Sign in to your firm’s Tailscale account and approve the Linchpin device.");
                self.browser_failed |= browser_button(ui, "Approve Linchpin in Tailscale", link.as_str());
            }
            if self.wizard.current_gate() == Gate::Recovery {
                recovery_notice(ui);
                return;
            }
            let label = if self.device.is_some() { "Check again" } else { "Connect Linchpin to Tailscale" };
            let ready = self.ready_to_act() && self.prepared.is_some();
            if action_button(ui, ready, label)
                && let Some(images) = self.prepared.clone()
            {
                self.device = None;
                self.enrolled = None;
                self.pilot = None;
                self.synthetic_code = None;
                self.spawn(
                    "linchpin-tailscale-connect",
                    true,
                    "Connecting the Linchpin device. Approve it when the sign-in button appears.",
                    move |sender| run_device(sender, images),
                );
            }
        }

        fn show_enrolment(&mut self, ui: &mut egui::Ui) {
            self.header(
                ui,
                "Firm enrolment",
                "Setup protects a folder that only this Windows account can read, then registers this installation with the Linchpin licensing service using a new firm credential.",
            );
            if let Some(problem) = self.store_problem {
                ui.label(problem);
            }
            if let Some(deployment) = &self.enrolled {
                ui.label(format!("Enrolled deployment: {deployment}"));
            }
            if self.wizard.current_gate() == Gate::Recovery {
                recovery_notice(ui);
                return;
            }
            if configured_origin().is_none() {
                ui.label("This build of Setup cannot enrol: it was built without a licensing service address. Use a production build.");
                return;
            }
            #[cfg(not(feature = "protected-store"))]
            ui.label("This build of Setup does not include the protected credential store.");
            #[cfg(feature = "protected-store")]
            {
                if action_button(ui, self.ready_to_act(), "Protect the credential folder") {
                    self.enrolled = None;
                    self.store_problem = None;
                    self.spawn("linchpin-store-provision", false, "Waiting for administrator approval…", run_provision);
                }
                let label = if self.enrolled.is_some() { "Check again" } else { "Enrol this installation" };
                if action_button(ui, self.ready_to_act(), label) {
                    self.enrolled = None;
                    self.store_problem = None;
                    self.spawn("linchpin-enrol", true, "Enrolling this installation…", run_enrol);
                }
            }
        }

        fn show_stack(&mut self, ui: &mut egui::Ui) {
            self.header(
                ui,
                "Synthetic staff stack",
                "Setup starts the synthetic Auth, Web and Share stack and checks its health, Serve routes and that no Funnel is open.",
            );
            if self.pilot.is_some() {
                ui.label("The synthetic staff stack is ready.");
            }
            if self.wizard.current_gate() == Gate::Recovery {
                recovery_notice(ui);
                return;
            }
            let label = if self.pilot.is_some() { "Check again" } else { "Start synthetic Linchpin pilot" };
            let ready =
                self.ready_to_act() && self.prepared.is_some() && self.device.is_some() && self.enrolled.is_some() && configured_origin().is_some();
            if action_button(ui, ready, label)
                && let (Some(images), Some(device), Some(deployment)) = (self.prepared.clone(), self.device.clone(), self.enrolled.clone())
            {
                self.pilot = None;
                self.synthetic_code = None;
                self.spawn("linchpin-staff-start", true, "Starting the synthetic firm…", move |sender| {
                    run_stack(sender, images, device, deployment)
                });
            }
        }

        fn show_onboarding(&mut self, ui: &mut egui::Ui) {
            #[cfg(feature = "production")]
            let description = "Open the Linchpin firm setup checklist in your browser. Each section is verified only by its owning service.";
            #[cfg(not(feature = "production"))]
            let description =
                "Open the Linchpin firm setup checklist in your browser. Each section stays unverified unless its owning service confirms it.";
            self.header(ui, "Open the Linchpin firm setup checklist", description);
            if let Some(pilot) = &self.pilot {
                #[cfg(feature = "production")]
                let sign_in = "Sign in with the firm owner account to open the firm setup checklist.".to_owned();
                #[cfg(not(feature = "production"))]
                let sign_in = format!("Sign in with {} to open the firm setup checklist.", staff_pilot::ADMIN_EMAIL);
                ui.label(sign_in);
                self.browser_failed |= browser_button(ui, "Open the Linchpin firm setup checklist", &pilot.onboarding_url);
            }
            if let Some(code) = &self.synthetic_code {
                ui.label(format!("Synthetic sign-in code: {}", code.as_str()));
                if ui.button("Hide code").clicked() {
                    self.synthetic_code = None;
                }
            } else if action_button(ui, self.ready_to_act() && self.pilot.is_some(), "Read synthetic sign-in code")
                && let Some(pilot) = self.pilot.clone()
            {
                self.spawn("linchpin-test-mailbox", false, "Reading the synthetic mailbox…", move |sender| run_code(sender, pilot));
            }
        }
    }

    enum Event {
        Output(String),
        Approval(ApprovalLink),
        SyntheticCode(zeroize::Zeroizing<String>),
        Candidate(Arc<release::VerifiedRelease>),
        Prepared(Arc<wslc::PreparedImages>),
        Connected(Arc<tailscale_device::StaffDevice>),
        /// Enrolment succeeded; carries the deployment ID (not a secret).
        #[cfg(feature = "protected-store")]
        Enrolled(String),
        /// Store diagnosis found a problem; carries the remedy text.
        #[cfg(feature = "protected-store")]
        StoreProblem(&'static str),
        PilotReady(Arc<staff_pilot::RunningPilot>),
        Done(Outcome),
    }

    fn run_prerequisites(sender: SyncSender<Event>) {
        let finished = match prepare(&sender) {
            Ok(code) => prerequisite_outcome(code),
            Err(error) => {
                let _ = sender.try_send(Event::Output(error.to_string()));
                outcome(StepResult::Failed, "Prerequisite setup stopped. See the details below.")
            }
        };
        let _ = sender.send(Event::Done(finished));
    }

    fn prerequisite_outcome(code: Option<i32>) -> Outcome {
        match code {
            Some(0) => outcome(StepResult::Passed, "Windows prerequisites are satisfied."),
            Some(3010) => outcome(StepResult::Failed, "Restart Windows and open Linchpin Setup again as the same user."),
            Some(5) => outcome(StepResult::Failed, "Close this window and reopen Linchpin Setup without administrator privileges."),
            Some(6) => outcome(
                StepResult::Failed,
                "Install WSL in an administrator terminal with wsl --install --no-distribution. Restart if asked, then reopen Setup.",
            ),
            Some(7) => outcome(StepResult::Failed, "Update WSL with wsl --update, then reopen Setup."),
            Some(8) => {
                outcome(StepResult::Failed, "Install Tailscale for Windows from the download link, sign in to your firm’s network, then check again.")
            }
            Some(9) => outcome(StepResult::Failed, "The WSL container engine did not answer. Restart WSL, then check again."),
            Some(10) => {
                outcome(StepResult::Failed, "Setup could not create, read and delete a probe file in your local LinchpinWindowsPilot folder.")
            }
            Some(11) => outcome(StepResult::Failed, "This installer currently supports x64 Windows."),
            _ => outcome(StepResult::Failed, "Prerequisite setup stopped. See the details below."),
        }
    }

    fn run_release(sender: SyncSender<Event>) {
        let finished = preview_release(&sender);
        let _ = sender.send(Event::Done(finished));
    }

    fn preview_release(sender: &SyncSender<Event>) -> Outcome {
        let Ok(executable) = std::env::current_exe() else {
            return outcome(StepResult::Failed, "Setup could not locate its own folder.");
        };
        let candidate = executable.with_file_name("release.json");
        #[cfg(feature = "windows-pilot")]
        let candidate = release::read_windows_pilot(&candidate);
        #[cfg(not(feature = "windows-pilot"))]
        let candidate = release::read_candidate(&candidate);
        let release = match candidate {
            Ok(Ok(release)) if release.is_published() => release,
            Ok(_) => return outcome(StepResult::Failed, "The release signature or published release metadata could not be verified."),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return outcome(StepResult::Failed, "Place the approved release.json beside Setup, then check the release again.");
            }
            Err(_) => return outcome(StepResult::Failed, "Setup could not read the approved release file."),
        };
        if !release.windows_can_start() {
            return outcome(
                StepResult::Failed,
                "The release is verified, but this Setup cannot start its plugin service. Nothing was changed. Use a newer Setup.",
            );
        }
        if wslc::validate_companion_metadata(&release, &executable.with_file_name("release-images")).is_err() {
            return outcome(
                StepResult::Failed,
                "The release is verified, but the companion image metadata beside Setup could not be verified. Re-copy the signed release and its release-images folder.",
            );
        }
        let manifest = release.manifest();
        let _ = sender.try_send(Event::Output(format!("Approved Linchpin release {} (revision {}).", manifest.release_id, manifest.revision)));
        for image in &manifest.images {
            let _ = sender.try_send(Event::Output(format!("{}: {}", image.role, image.reference)));
        }
        match tailscale::resolve_latest_stable() {
            Ok(stable) => {
                let _ = sender.try_send(Event::Output(format!("Upstream stable Tailscale image (for reference): {}", stable.image_reference)));
            }
            Err(_) => {
                let _ = sender.try_send(Event::Output("The current stable Tailscale image could not be resolved.".into()));
            }
        }
        let _ = sender.send(Event::Candidate(Arc::new(release)));
        outcome(StepResult::Passed, "Signed release metadata verified.")
    }

    fn run_images(sender: SyncSender<Event>, candidate: Arc<release::VerifiedRelease>) {
        let prepared = std::env::current_exe().ok().and_then(|exe| {
            wslc::prepare_release(&candidate, &exe.with_file_name("release-images"), |role| {
                let _ = sender.try_send(Event::Output(format!("Downloaded and inspected {role}.")));
            })
            .ok()
        });
        let finished = match prepared {
            Some(images) => {
                let _ = sender.send(Event::Prepared(Arc::new(images)));
                outcome(StepResult::Passed, "Approved images downloaded and inspected.")
            }
            None => outcome(StepResult::Failed, "Image preparation stopped. Check the release metadata and registry access before retrying."),
        };
        let _ = sender.send(Event::Done(finished));
    }

    fn run_device(sender: SyncSender<Event>, images: Arc<wslc::PreparedImages>) {
        let finished = match tailscale_device::connect(&images, |link| {
            let _ = sender.send(Event::Approval(link));
        }) {
            Ok(device) => {
                let _ = sender.send(Event::Connected(Arc::new(device)));
                outcome(StepResult::Passed, "The private Linchpin device is connected.")
            }
            Err(PilotError::SavedState | PilotError::Conflict(_)) => {
                outcome(StepResult::Recovery, "A saved device record cannot be trusted. Contact your administrator before continuing.")
            }
            Err(PilotError::OwnerMail(reason)) => outcome(StepResult::Recovery, reason.recovery()),
            Err(PilotError::Recipient(reason)) => outcome(StepResult::Recovery, reason.recovery()),
            Err(PilotError::DeviceHealth) => outcome(
                StepResult::Recovery,
                "The firm device reports a health problem, such as a TLS certificate that cannot be renewed. Check the device in your tailnet, then retry.",
            ),
            Err(PilotError::Operation) => outcome(
                StepResult::Failed,
                "Device setup stopped. Retry to resume a saved device. If creation was interrupted, contact your administrator.",
            ),
        };
        let _ = sender.send(Event::Done(finished));
    }

    fn run_stack(sender: SyncSender<Event>, images: Arc<wslc::PreparedImages>, device: Arc<tailscale_device::StaffDevice>, deployment: String) {
        use linchpin_firm_setup::enrolment::{https::HttpsTransport, local_store::LocalCredentialStore};
        use zeroize::Zeroizing;

        let Some(origin) = configured_origin() else {
            let _ = sender.send(Event::Done(outcome(StepResult::Failed, "This build of Setup has no licensing service address.")));
            return;
        };
        if HttpsTransport::new(origin).is_err() {
            let _ = sender.send(Event::Done(outcome(StepResult::Failed, "The licensing service address in this build is invalid.")));
            return;
        }
        let credential = match LocalCredentialStore.load_enrolled(&deployment) {
            Ok(credential) => Zeroizing::new(credential),
            Err(_) => {
                let _ = sender.send(Event::Done(outcome(
                    StepResult::Failed,
                    "The enrolled credential is unavailable or inconsistent. Recheck firm enrolment before starting services.",
                )));
                return;
            }
        };
        let credential = Zeroizing::new(URL_SAFE_NO_PAD.encode(credential.as_ref()));
        // shortcut: env-var JSON is the interim owner/SMTP input channel; upgrade when Setup grows an interactive prompt
        let owner_mail = match mail_init::provided_from_env() {
            Ok(provided) => provided,
            Err(_) => {
                let _ = sender.send(Event::Done(outcome(
                    StepResult::Failed,
                    "The Linchpin owner mail setting from the environment is malformed. Correct it before starting the firm services.",
                )));
                return;
            }
        };
        let finished = match staff_pilot::start(&images, &device, &deployment, origin, &credential, owner_mail, |stage| {
            let _ = sender.try_send(Event::Output(stage.to_owned()));
        }) {
            Ok(pilot) => {
                let _ = sender.send(Event::PilotReady(Arc::new(pilot)));
                outcome(StepResult::Passed, "The synthetic staff stack is ready.")
            }
            Err(PilotError::SavedState) => {
                outcome(StepResult::Recovery, "A saved staff stack record does not match this device or release. Contact your administrator.")
            }
            Err(PilotError::Conflict(_)) => outcome(
                StepResult::Recovery,
                "A preparation file was left half-written and could not be verified. It has been preserved; contact your administrator before continuing.",
            ),
            Err(PilotError::OwnerMail(reason)) => outcome(StepResult::Recovery, reason.recovery()),
            Err(PilotError::Recipient(reason)) => outcome(StepResult::Recovery, reason.recovery()),
            Err(PilotError::DeviceHealth) => outcome(
                StepResult::Recovery,
                "The firm device reports a health problem, such as a TLS certificate that cannot be renewed. Check the device in your tailnet, then retry.",
            ),
            Err(PilotError::Operation) => {
                outcome(StepResult::Failed, "Staff setup stopped. Retry to check saved containers and the enrolled credential.")
            }
        };
        let _ = sender.send(Event::Done(finished));
    }

    /// Runs the provisioner elevated through a UAC prompt, then reports whether the store verifies.
    /// The verdict is never recorded against the stage; only `run_enrol` can pass it.
    #[cfg(feature = "protected-store")]
    fn run_provision(sender: SyncSender<Event>) {
        let finished = provision(&sender);
        let _ = sender.send(Event::Done(finished));
    }

    #[cfg(feature = "protected-store")]
    fn provision(sender: &SyncSender<Event>) -> Outcome {
        use linchpin_firm_setup::enrolment::windows_store::WindowsBackend;
        use linchpin_windows_store::Sid;

        let Ok(user) = Sid::current_user() else {
            return outcome(StepResult::Failed, "Setup could not determine the current Windows account.");
        };
        let Ok(executable) = std::env::current_exe() else {
            return outcome(StepResult::Failed, "Setup could not locate its own folder.");
        };
        let provisioner = executable.with_file_name("linchpin-provision-credential-store.exe");
        // The path is placed inside a single-quoted PowerShell string, so a quote could end it early.
        let Some(provisioner) = provisioner.to_str().filter(|path| !path.contains('\'')) else {
            return outcome(StepResult::Failed, "Setup is in a folder whose name Setup cannot pass safely. Move Setup to a simpler folder.");
        };
        let Ok(system) = winsafe::GetSystemDirectory() else {
            return outcome(StepResult::Failed, "Setup could not locate the Windows system directory.");
        };
        let powershell = std::path::Path::new(&system).join("WindowsPowerShell/v1.0/powershell.exe");
        let command =
            format!("$p = Start-Process -FilePath '{provisioner}' -ArgumentList '--account','{user}' -Verb RunAs -Wait -PassThru; exit $p.ExitCode");
        // A cancelled UAC prompt makes Start-Process fail; the store check below decides the real state.
        let launched = Command::new(powershell)
            .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", &command])
            .env_remove(mail_init::OWNER_MAIL_ENV)
            .creation_flags(0x0800_0000)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if launched.is_err() {
            return outcome(StepResult::Failed, "Setup could not start the provisioning command.");
        }
        match WindowsBackend::diagnose() {
            Ok(()) => outcome(StepResult::Failed, "The credential folder is protected. Enrol this installation next."),
            Err(problem) => {
                let _ = sender.try_send(Event::StoreProblem(problem.remedy()));
                outcome(StepResult::Failed, "The credential folder is not ready. See the details above.")
            }
        }
    }

    #[cfg(feature = "protected-store")]
    fn run_enrol(sender: SyncSender<Event>) {
        let finished = enrol_installation(&sender);
        let _ = sender.send(Event::Done(finished));
    }

    #[cfg(feature = "protected-store")]
    fn enrol_installation(sender: &SyncSender<Event>) -> Outcome {
        use linchpin_firm_setup::enrolment::{
            EnrolError, enrol, enrol_error_message, https::HttpsTransport, local_store::LocalCredentialStore, windows_store::WindowsBackend,
        };

        if let Err(problem) = WindowsBackend::diagnose() {
            let _ = sender.try_send(Event::StoreProblem(problem.remedy()));
            return outcome(StepResult::Failed, "The credential folder is not ready. See the details above.");
        }
        let Some(origin) = configured_origin() else {
            return outcome(StepResult::Failed, "This build of Setup cannot enrol: it was built without a licensing service address.");
        };
        let Ok(transport) = HttpsTransport::new(origin) else {
            return outcome(StepResult::Failed, "The licensing service address in this build is invalid.");
        };
        let Ok(deployment) = LocalCredentialStore.installation_deployment() else {
            return outcome(StepResult::Failed, enrol_error_message(EnrolError::Local));
        };
        match enrol(&deployment, &LocalCredentialStore, &transport) {
            Ok(_) => {
                let _ = sender.send(Event::Enrolled(deployment));
                outcome(StepResult::Passed, "This installation is enrolled with the Linchpin licensing service.")
            }
            Err(EnrolError::Denied) => outcome(StepResult::Recovery, enrol_error_message(EnrolError::Denied)),
            Err(error) => outcome(StepResult::Failed, enrol_error_message(error)),
        }
    }

    /// Reading a code never completes onboarding, so this verdict is not recorded.
    fn run_code(sender: SyncSender<Event>, pilot: Arc<staff_pilot::RunningPilot>) {
        let finished = match pilot.synthetic_code() {
            Ok(code) => {
                let _ = sender.send(Event::SyntheticCode(code));
                outcome(StepResult::Failed, "Use the displayed code in your browser.")
            }
            Err(_) => outcome(StepResult::Failed, "No test code was available. Request a code in the browser and try again."),
        };
        let _ = sender.send(Event::Done(finished));
    }

    fn relay(reader: impl Read, sender: &SyncSender<Event>) -> io::Result<()> {
        let mut reader = BufReader::new(reader);
        let mut buffer = Vec::new();
        loop {
            match read_output_line(&mut reader, &mut buffer)? {
                false => break,
                true => {
                    if buffer.is_empty() {
                        continue;
                    }
                    let Ok(line) = std::str::from_utf8(&buffer) else { continue };
                    let line = line.strip_suffix('\n').unwrap_or(line);
                    if !line.is_empty() {
                        let _ = sender.try_send(Event::Output(line.to_owned()));
                    }
                }
            }
        }
        Ok(())
    }

    fn prepare(sender: &SyncSender<Event>) -> io::Result<Option<i32>> {
        let system = winsafe::GetSystemDirectory().map_err(|error| io::Error::other(error.to_string()))?;
        let executable = std::path::Path::new(&system).join("WindowsPowerShell/v1.0/powershell.exe");
        let loader = "$ProgressPreference='SilentlyContinue'; [Console]::OutputEncoding=[Text.UTF8Encoding]::new($false); Write-Output 'Checking WSL 2 prerequisites…'; $script=[Console]::In.ReadToEnd(); & ([scriptblock]::Create($script))";
        let encoded = STANDARD.encode(loader.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>());
        let mut process = Command::new(executable)
            .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-OutputFormat", "Text", "-EncodedCommand", &encoded])
            .env_remove(mail_init::OWNER_MAIL_ENV)
            .creation_flags(0x0800_0000)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let stdout = process.stdout.take().ok_or_else(|| io::Error::other("PowerShell stdout unavailable"))?;
        let stderr = process.stderr.take().ok_or_else(|| io::Error::other("PowerShell stderr unavailable"))?;
        std::thread::scope(|scope| {
            let stdout_reader = scope.spawn(move || relay(stdout, sender));
            let stderr_reader = scope.spawn(move || relay(stderr, sender));
            let mut stdin = process.stdin.take().ok_or_else(|| io::Error::other("PowerShell stdin unavailable"))?;
            let written = stdin.write_all(INSTALL.as_bytes());
            drop(stdin);
            let status = process.wait()?;
            written?;
            stdout_reader.join().map_err(|_| io::Error::other("Setup output reader stopped unexpectedly."))??;
            stderr_reader.join().map_err(|_| io::Error::other("Setup error reader stopped unexpectedly."))??;
            Ok(status.code())
        })
    }
}
