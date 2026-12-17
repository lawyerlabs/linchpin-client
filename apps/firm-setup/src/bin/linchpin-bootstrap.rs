//! Windows launcher for the bundled prerequisite bootstrap.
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
    use base64::{Engine, engine::general_purpose::STANDARD};
    use craft_ui_shell::{runtime::frame::FrameInput, shell::embed};
    use linchpin_firm_setup::{
        prepare::{
            staff_pilot, tailscale,
            tailscale_auth::{ApprovalLink, read_output_line},
            tailscale_device, wslc,
        },
        release,
    };
    use std::{
        collections::VecDeque,
        io::{self, BufReader, Read, Write},
        os::windows::process::CommandExt,
        process::{Command, Stdio},
        sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel},
        time::Duration,
    };

    use linchpin_theme::LinchpinTheme;
    use winsafe::prelude::*;

    const INSTALL: &str = include_str!("../../../../deploy/firm/windows/install.ps1");

    pub fn run() -> eframe::Result {
        let mut options = eframe::NativeOptions::default();
        options.viewport =
            options.viewport.with_icon(egui::IconData { rgba: include_bytes!("../../assets/linchpin-icon.rgba").to_vec(), width: 128, height: 128 });
        let mut graphics = eframe::egui_wgpu::WgpuSetupCreateNew::without_display_handle();
        // Some Windows Vulkan drivers crash while wgpu enumerates adapters.
        graphics.instance_descriptor.backends = eframe::wgpu::Backends::from_env().unwrap_or(eframe::wgpu::Backends::DX12);
        options.wgpu_options.wgpu_setup = graphics.into();
        eframe::run_native(
            "Linchpin Setup",
            options,
            Box::new(|cc| {
                let theme = LinchpinTheme::load()?;
                LinchpinTheme::install_fonts(&cc.egui_ctx);
                let logo = cc.egui_ctx.load_texture(
                    "linchpin-logo",
                    egui::ColorImage::from_rgba_unmultiplied([517, 126], include_bytes!("../../assets/linchpin-logo.rgba")),
                    egui::TextureOptions::LINEAR,
                );
                Ok(Box::new(Launcher {
                    theme,
                    logo,
                    pending: None,
                    message: "",
                    browser_failed: false,
                    prerequisites_ready: false,
                    candidate: None,
                    prepared: None,
                    approval: None,
                    device: None,
                    pilot: None,
                    synthetic_code: None,
                    output: VecDeque::new(),
                }))
            }),
        )
    }

    struct Launcher {
        theme: LinchpinTheme,
        logo: egui::TextureHandle,
        pending: Option<Receiver<Event>>,
        output: VecDeque<String>,
        message: &'static str,
        browser_failed: bool,
        prerequisites_ready: bool,
        candidate: Option<release::VerifiedRelease>,
        prepared: Option<wslc::PreparedImages>,
        approval: Option<ApprovalLink>,
        device: Option<tailscale_device::StaffDevice>,
        pilot: Option<staff_pilot::RunningPilot>,
        synthetic_code: Option<zeroize::Zeroizing<String>>,
    }

    fn browser_button(ui: &mut egui::Ui, label: &str, url: &str) -> bool {
        ui.button(label).clicked() && winsafe::HWND::NULL.ShellExecute("open", url, None, None, winsafe::co::SW::SHOWNORMAL).is_err()
    }

    impl eframe::App for Launcher {
        fn raw_input_hook(&mut self, ctx: &egui::Context, _: &mut egui::RawInput) {
            embed::before_input(ctx, |_| FrameInput::new(self.theme.root_env(ctx)));
        }

        fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
            embed::before_ui(ui.ctx(), frame);
            LinchpinTheme::apply_egui(ui);
            let ctx = ui.ctx().clone();
            if let Some(pending) = &self.pending {
                let outcome = loop {
                    match pending.try_recv() {
                        Ok(Event::Output(line)) => {
                            if self.output.len() == 24 {
                                self.output.pop_front();
                            }
                            self.output.push_back(line);
                        }
                        Ok(Event::Approval(link)) => self.approval = Some(link),
                        Ok(Event::SyntheticCode(code)) => self.synthetic_code = Some(code),
                        Ok(Event::PilotReady(pilot)) => self.pilot = Some(pilot),
                        Ok(Event::Connected(device)) => self.device = Some(device),
                        Ok(Event::Prepared(images)) => self.prepared = Some(images),
                        Ok(Event::Candidate(candidate)) => self.candidate = Some(candidate),
                        Ok(Event::Done(outcome)) => break Some(outcome),
                        Err(TryRecvError::Disconnected) => break Some(Err(io::Error::other("Windows setup stopped unexpectedly."))),
                        Err(TryRecvError::Empty) => break None,
                    }
                };
                if let Some(outcome) = outcome {
                    self.approval = None;
                    if let Err(error) = &outcome {
                        self.output.push_back(error.to_string());
                    }
                    if self.message == "Checking Windows prerequisites…" {
                        self.prerequisites_ready = matches!(&outcome, Ok(Some(0)));
                    }
                    self.message = match outcome {
                        Ok(Some(0)) => "WSL container CLI check passed. Firm installation is pending.",
                        Ok(Some(3010)) => "Restart Windows and open Linchpin Setup again as the same user.",
                        Ok(Some(5)) => "Close this window and reopen Linchpin Setup without administrator privileges.",
                        Ok(Some(6)) => {
                            "Install WSL in an administrator terminal with wsl --install --no-distribution. Restart if asked, then reopen Setup."
                        }
                        Ok(Some(7)) => "Update WSL with wsl --update, then reopen Setup.",
                        Ok(Some(12)) => "Signed release metadata verified. Image execution still needs verification.",
                        Ok(Some(13)) => "Place the approved release.json beside Setup, then check the release again.",
                        Ok(Some(14)) => "The release signature or published release metadata could not be verified.",
                        Ok(Some(15)) => "Approved images downloaded and inspected. Execution is pending.",
                        Ok(Some(16)) => {
                            "Image download or verification stopped. The pilot registry requires access; check registry sign-in and try again."
                        }
                        Ok(Some(17)) => "The private Linchpin device is connected.",
                        Ok(Some(18)) => {
                            "Device setup stopped. Retry to resume a saved device. If creation was interrupted, contact your administrator."
                        }
                        Ok(Some(19)) => "The synthetic staff stack is ready.",
                        Ok(Some(20)) => "Staff setup stopped. Retry to check saved containers. An interrupted initialization may require recovery.",
                        Ok(Some(21)) => "Use the displayed code in your browser.",
                        Ok(Some(22)) => "No test code was available. Request a code in the browser and try again.",
                        Ok(Some(11)) => "This installer currently supports x64 Windows.",
                        _ => "Prerequisite setup stopped. See the details below.",
                    };
                    self.pending = None;
                }
            }
            if self.pending.is_some() && ctx.input(|i| i.viewport().close_requested()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
            egui::Frame::new().fill(ui.visuals().panel_fill).inner_margin(egui::Margin::same(24)).show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.add(egui::Image::new((self.logo.id(), egui::vec2(258.5, 63.0))).alt_text("Linchpin"));
                    ui.heading("Linchpin Setup");
                    #[cfg(feature = "windows-pilot")]
                    ui.label("Synthetic pilot: use test data only.");
                    ui.add_space(8.0);
                    ui.heading("Prepare Windows prerequisites");
                    ui.label("Open Tailscale from Windows Start and sign in to your firm’s network.");
                    let mut browser_failed = browser_button(ui, "Get Tailscale for Windows", "https://tailscale.com/download/windows");
                    browser_failed |= browser_button(ui, "Sign in to your Tailscale account", "https://login.tailscale.com/");
                    ui.label("If WSL needs a restart, restart Windows and reopen Setup using the same Windows account.");
                    browser_failed |= browser_button(ui, "Get WSL from Microsoft Store", "https://aka.ms/wslstorepage");
                    if ui.add_enabled(self.pending.is_none(), egui::Button::new("Check prerequisites")).clicked() {
                        self.prerequisites_ready = false;
                        self.candidate = None;
                        self.prepared = None;
                        self.device = None;
                        self.pilot = None;
                        self.synthetic_code = None;
                        self.output.clear();
                        let (sender, receiver) = sync_channel(128);
                        match std::thread::Builder::new().name("linchpin-bootstrap".into()).spawn(move || {
                            let outcome = prepare(&sender);
                            let _ = sender.send(Event::Done(outcome));
                        }) {
                            Ok(_) => {
                                self.pending = Some(receiver);
                                self.message = "Checking Windows prerequisites…";
                            }
                            Err(_) => self.message = "Could not start prerequisite setup.",
                        }
                    }
                    if ui.add_enabled(self.prerequisites_ready && self.pending.is_none(), egui::Button::new("Check approved release")).clicked() {
                        self.candidate = None;
                        self.prepared = None;
                        self.device = None;
                        self.pilot = None;
                        self.synthetic_code = None;
                        self.output.clear();
                        let (sender, receiver) = sync_channel(128);
                        match std::thread::Builder::new().name("linchpin-release-preview".into()).spawn(move || {
                            let result = preview_release(&sender);
                            let _ = sender.send(Event::Done(result));
                        }) {
                            Ok(_) => {
                                self.pending = Some(receiver);
                                self.message = "Checking signed release metadata…";
                            }
                            Err(_) => self.message = "Could not start the release check.",
                        }
                    }
                    if ui.add_enabled(self.candidate.is_some() && self.pending.is_none(), egui::Button::new("Download approved images")).clicked()
                        && let Some(candidate) = self.candidate.take()
                    {
                        let (sender, receiver) = sync_channel(128);
                        match std::thread::Builder::new().name("linchpin-download-release".into()).spawn(move || {
                            let prepared = std::env::current_exe().ok().and_then(|exe| {
                                wslc::prepare_release(&candidate, &exe.with_file_name("release-images"), |role| {
                                    let _ = sender.try_send(Event::Output(format!("Downloaded and inspected {role}.")));
                                })
                                .ok()
                            });
                            let _ = sender.send(Event::Candidate(candidate));
                            let code = match prepared {
                                Some(images) => {
                                    let _ = sender.send(Event::Prepared(images));
                                    15
                                }
                                None => 16,
                            };
                            let _ = sender.send(Event::Done(Ok(Some(code))));
                        }) {
                            Ok(_) => {
                                self.pending = Some(receiver);
                                self.message = "Downloading approved images…";
                            }
                            Err(_) => self.message = "Could not start the downloads. Check the release again before retrying.",
                        }
                    }
                    if ui
                        .add_enabled(
                            self.prepared.is_some() && self.device.is_none() && self.pending.is_none(),
                            egui::Button::new("Connect Linchpin to Tailscale"),
                        )
                        .clicked()
                        && let Some(images) = self.prepared.take()
                    {
                        let (sender, receiver) = sync_channel(128);
                        match std::thread::Builder::new().name("linchpin-tailscale-connect".into()).spawn(move || {
                            let result = tailscale_device::connect(&images, |link| {
                                let _ = sender.send(Event::Approval(link));
                            });
                            let _ = sender.send(Event::Prepared(images));
                            let code = match result {
                                Ok(device) => {
                                    let _ = sender.send(Event::Connected(device));
                                    17
                                }
                                Err(_) => 18,
                            };
                            let _ = sender.send(Event::Done(Ok(Some(code))));
                        }) {
                            Ok(_) => {
                                self.pending = Some(receiver);
                                self.message = "Connecting the Linchpin device. Approve it when the sign-in button appears.";
                            }
                            Err(_) => self.message = "Could not start the connection. Check the release again before retrying.",
                        }
                    }
                    if let Some(link) = &self.approval {
                        ui.label("Sign in to your firm’s Tailscale account and approve the Linchpin device.");
                        browser_failed |= browser_button(ui, "Approve Linchpin in Tailscale", link.as_str());
                    }
                    if ui
                        .add_enabled(
                            self.prepared.is_some() && self.device.is_some() && self.pilot.is_none() && self.pending.is_none(),
                            egui::Button::new("Start synthetic Linchpin pilot"),
                        )
                        .clicked()
                        && let (Some(images), Some(device)) = (self.prepared.take(), self.device.take())
                    {
                        let (sender, receiver) = sync_channel(128);
                        match std::thread::Builder::new().name("linchpin-staff-start".into()).spawn(move || {
                            let result = staff_pilot::start(&images, &device, |stage| {
                                let _ = sender.try_send(Event::Output(stage.to_owned()));
                            });
                            let _ = sender.send(Event::Prepared(images));
                            let _ = sender.send(Event::Connected(device));
                            let code = match result {
                                Ok(pilot) => {
                                    let _ = sender.send(Event::PilotReady(pilot));
                                    19
                                }
                                Err(_) => 20,
                            };
                            let _ = sender.send(Event::Done(Ok(Some(code))));
                        }) {
                            Ok(_) => {
                                self.pending = Some(receiver);
                                self.message = "Starting the synthetic firm…";
                            }
                            Err(_) => self.message = "Could not start the staff setup worker.",
                        }
                    }
                    if let Some(pilot) = &self.pilot {
                        ui.label(format!("Sign in with {} to open administrator onboarding.", staff_pilot::ADMIN_EMAIL));
                        browser_failed |= browser_button(ui, "Open administrator onboarding", &pilot.onboarding_url);
                    }
                    if ui.add_enabled(self.pilot.is_some() && self.pending.is_none(), egui::Button::new("Read synthetic sign-in code")).clicked()
                        && let Some(pilot) = self.pilot.take()
                    {
                        self.synthetic_code = None;
                        let (sender, receiver) = sync_channel(128);
                        match std::thread::Builder::new().name("linchpin-test-mailbox".into()).spawn(move || {
                            let result = pilot.synthetic_code();
                            let _ = sender.send(Event::PilotReady(pilot));
                            let code = match result {
                                Ok(code) => {
                                    let _ = sender.send(Event::SyntheticCode(code));
                                    21
                                }
                                Err(_) => 22,
                            };
                            let _ = sender.send(Event::Done(Ok(Some(code))));
                        }) {
                            Ok(_) => {
                                self.pending = Some(receiver);
                                self.message = "Reading the synthetic mailbox…";
                            }
                            Err(_) => self.message = "Could not start the synthetic mailbox reader.",
                        }
                    }
                    if let Some(code) = &self.synthetic_code {
                        ui.label(format!("Synthetic sign-in code: {}", code.as_str()));
                        if ui.button("Hide code").clicked() {
                            self.synthetic_code = None;
                        }
                    }
                    if self.pending.is_some() {
                        ui.spinner();
                        ctx.request_repaint_after(Duration::from_millis(250));
                    }
                    self.browser_failed |= browser_failed;
                    if self.browser_failed {
                        ui.label("Windows could not open the browser. Check your default browser settings and try again.");
                    }
                    if !self.message.is_empty() {
                        let status = ui.label(self.message);
                        ctx.accesskit_node_builder(status.id, |node| {
                            node.set_role(egui::accesskit::Role::Status);
                            node.set_label(self.message);
                            node.set_live(egui::accesskit::Live::Polite);
                        });
                    }
                    if !self.output.is_empty() {
                        ui.separator();
                        egui::ScrollArea::vertical().max_height(220.0).stick_to_bottom(true).show(ui, |ui| {
                            for line in &self.output {
                                ui.label(line);
                            }
                        });
                    }
                });
            });
        }
    }

    enum Event {
        SyntheticCode(zeroize::Zeroizing<String>),
        PilotReady(staff_pilot::RunningPilot),
        Approval(ApprovalLink),
        Connected(tailscale_device::StaffDevice),
        Prepared(wslc::PreparedImages),
        Candidate(release::VerifiedRelease),
        Output(String),
        Done(io::Result<Option<i32>>),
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

    fn preview_release(sender: &SyncSender<Event>) -> io::Result<Option<i32>> {
        let candidate = std::env::current_exe()?.with_file_name("release.json");
        #[cfg(feature = "windows-pilot")]
        let candidate = release::read_windows_pilot(&candidate);
        #[cfg(not(feature = "windows-pilot"))]
        let candidate = release::read_candidate(&candidate);
        let release = match candidate {
            Ok(Ok(release)) if release.is_published_v2() => release,
            Ok(_) => return Ok(Some(14)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Some(13)),
            Err(_) => return Err(io::Error::other("Setup could not read the approved release file.")),
        };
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
        let _ = sender.send(Event::Candidate(release));
        Ok(Some(12))
    }

    fn prepare(sender: &SyncSender<Event>) -> io::Result<Option<i32>> {
        let system = winsafe::GetSystemDirectory().map_err(|error| io::Error::other(error.to_string()))?;
        let executable = std::path::Path::new(&system).join("WindowsPowerShell/v1.0/powershell.exe");
        let loader = "$ProgressPreference='SilentlyContinue'; [Console]::OutputEncoding=[Text.UTF8Encoding]::new($false); Write-Output 'Checking WSL 2 prerequisites…'; $script=[Console]::In.ReadToEnd(); & ([scriptblock]::Create($script))";
        let encoded = STANDARD.encode(loader.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>());
        let mut process = Command::new(executable)
            .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-OutputFormat", "Text", "-EncodedCommand", &encoded])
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
