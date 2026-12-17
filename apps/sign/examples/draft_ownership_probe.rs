//! Scripted two-process draft-ownership evidence probe.
//!
//! Each invocation runs ONE role in the two-process scenario. The shell orchestration
//! script starts two separate processes (P1 = owner, P2 = blocked) and coordinates
//! them through files in the `--coord` directory.
//!
//! Usage: draft_ownership_probe INPUT_PDF EVIDENCE_JSON \
//!   --role owner|blocked-resume|blocked-discard \
//!   --coord <dir>  \
//!   [--light|--dark] [--size WIDTH HEIGHT]
mod support;

use linchpin_sign::ui::SignApp;
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;

// ── Role ───────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq)]
enum Role {
    /// Opens the PDF, saves a draft, signals P2, waits for `p1-exit-normal`, then exits.
    Owner,
    /// Opens the PDF (blocked), captures evidence, waits for P1 exit, presses Try Again,
    /// then presses Resume.
    BlockedResume,
    /// Same as BlockedResume but presses Discard instead of Resume.
    BlockedDiscard,
}

// ── Phase ──────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug)]
enum Phase {
    /// Waiting for the app to reach a stable open state.
    WaitOpen { frame: u32 },
    /// (Owner) Add a probe recipient to trigger autosave.
    SaveDraft,
    /// (Owner) Draft saved; waiting for the `p1-exit-normal` coordination file.
    WaitExit,
    /// (Blocked) Captured evidence; waiting for `p1-exited` coordination file.
    WaitP1Exit { frame: u32 },
    /// (Blocked) Inject Space to press the focused Try-Again button.
    PressRetry,
    /// (Blocked) Waiting for the draft-choice state to appear.
    WaitAfterRetry { frame: u32, shot_requested: bool },
    /// (Blocked) Inject Tab (Discard only) then Space for the choice button.
    PressChoice { tab_done: bool },
    /// (Blocked) Waiting after the choice; take final screenshot.
    WaitAfterChoice { frame: u32, shot_requested: bool },
    /// All roles: request application close.
    Done,
}

// ── Script state ───────────────────────────────────────────────────────────

struct Script {
    role: Role,
    coord: PathBuf,
    evidence_dir: PathBuf,
    /// Run prefix for screenshot names, derived from the evidence JSON stem (e.g. `a-p2`),
    /// so runs A and B never overwrite each other's captures.
    prefix: String,
    phase: Phase,
    pending_events: Vec<egui::Event>,
    /// Counts down after a screenshot is requested; zero means the callback has had time to run.
    screenshot_cooldown: u32,
}

impl Script {
    fn new(role: Role, coord: PathBuf, evidence_dir: PathBuf, prefix: String) -> Self {
        Self { role, coord, evidence_dir, prefix, phase: Phase::WaitOpen { frame: 0 }, pending_events: Vec::new(), screenshot_cooldown: 0 }
    }

    /// Per-run screenshot base name, e.g. `a-p2-draft-choice`.
    fn shot(&self, name: &str) -> String {
        format!("{}-{name}", self.prefix)
    }

    fn coord_exists(&self, name: &str) -> bool {
        self.coord.join(name).exists()
    }

    fn coord_write(&self, name: &str) {
        let _ = std::fs::write(self.coord.join(name), b"");
    }

    fn screenshot_path(&self, name: &str) -> PathBuf {
        self.evidence_dir.join(format!("{name}.png"))
    }

    /// Request an egui screenshot; conversion runs in the callback via ffmpeg.
    fn request_shot(&mut self, ctx: &egui::Context, name: &str) {
        let path = self.screenshot_path(name);
        let rgba_path = path.with_extension("rgba");
        self.screenshot_cooldown = 30;
        ctx.request_screenshot(move |image: Arc<egui::ColorImage>| {
            let w = image.width();
            let h = image.height();
            let rgba: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_array()).collect();
            if std::fs::write(&rgba_path, &rgba).is_ok() {
                let _ = std::process::Command::new("ffmpeg")
                    .args([
                        "-f",
                        "rawvideo",
                        "-pixel_format",
                        "rgba",
                        "-video_size",
                        &format!("{w}x{h}"),
                        "-i",
                        rgba_path.to_str().unwrap_or(""),
                        "-frames:v",
                        "1",
                        "-y",
                        path.to_str().unwrap_or(""),
                    ])
                    .output();
                let _ = std::fs::remove_file(&rgba_path);
            }
        });
    }

    fn inject_key(&mut self, key: egui::Key) {
        for pressed in [true, false] {
            self.pending_events.push(egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE });
        }
    }

    // ── Owner state machine ─────────────────────────────────────────────

    fn tick_owner(&mut self, app: &mut SignApp, ctx: &egui::Context, quit: &mut bool) {
        match self.phase {
            Phase::WaitOpen { frame } => {
                if app.prep().is_some() && !app.has_draft_choice() {
                    self.phase = Phase::SaveDraft;
                } else if frame > 150 {
                    eprintln!("probe owner: timeout waiting for owned-editing state");
                    *quit = true;
                } else {
                    self.phase = Phase::WaitOpen { frame: frame + 1 };
                }
            }
            Phase::SaveDraft => {
                if app.add_probe_recipient() {
                    self.coord_write("p1-ready");
                    eprintln!("probe owner: draft saved → p1-ready");
                    self.phase = Phase::WaitExit;
                } else {
                    eprintln!("probe owner: add_probe_recipient not ready, retrying");
                }
            }
            Phase::WaitExit => {
                self.take_p1_screenshot_once(ctx);
                if self.coord_exists("p1-exit-normal") {
                    eprintln!("probe owner: got p1-exit-normal → closing");
                    self.phase = Phase::Done;
                }
            }
            Phase::Done => {
                *quit = true;
            }
            _ => {}
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }

    fn take_p1_screenshot_once(&mut self, ctx: &egui::Context) {
        let name = self.shot("owner-draft-saved");
        if self.screenshot_cooldown == 0 && !self.screenshot_path(&name).exists() {
            self.request_shot(ctx, &name);
        }
        if self.screenshot_cooldown > 0 {
            self.screenshot_cooldown -= 1;
        }
    }

    // ── Blocked state machine ───────────────────────────────────────────

    fn tick_blocked(&mut self, app: &mut SignApp, ctx: &egui::Context, quit: &mut bool) {
        match self.phase {
            Phase::WaitOpen { frame } => self.blocked_wait_open(app, frame, quit),
            Phase::WaitP1Exit { frame } => self.blocked_wait_p1(frame, ctx, quit),
            Phase::PressRetry => {
                self.inject_key(egui::Key::Space);
                self.phase = Phase::WaitAfterRetry { frame: 0, shot_requested: false };
            }
            Phase::WaitAfterRetry { frame, shot_requested } => {
                self.blocked_after_retry(app, ctx, frame, shot_requested);
            }
            Phase::PressChoice { tab_done } => self.blocked_press_choice(tab_done),
            Phase::WaitAfterChoice { frame, shot_requested } => {
                self.blocked_after_choice(ctx, frame, shot_requested, quit);
            }
            Phase::Done => {
                *quit = true;
            }
            _ => {}
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }

    fn blocked_wait_open(&mut self, app: &mut SignApp, frame: u32, quit: &mut bool) {
        if app.is_blocked() {
            self.phase = Phase::WaitP1Exit { frame: 0 };
        } else if frame > 150 {
            eprintln!("probe blocked: timeout waiting for blocked state");
            *quit = true;
        } else {
            self.phase = Phase::WaitOpen { frame: frame + 1 };
        }
    }

    fn blocked_wait_p1(&mut self, frame: u32, ctx: &egui::Context, quit: &mut bool) {
        self.take_p2_blocked_screenshot_once(ctx);
        if frame == 25 {
            self.coord_write("p2-blocked-ready");
            eprintln!("probe blocked: wrote p2-blocked-ready");
        }
        if self.coord_exists("p1-exited") {
            eprintln!("probe blocked: p1 exited → pressing Try Again");
            self.phase = Phase::PressRetry;
        } else if frame > 6000 {
            eprintln!("probe blocked: timeout waiting for p1-exited");
            *quit = true;
        } else {
            self.phase = Phase::WaitP1Exit { frame: frame + 1 };
        }
    }

    fn take_p2_blocked_screenshot_once(&mut self, ctx: &egui::Context) {
        let name = self.shot("blocked");
        if self.screenshot_cooldown == 0 && !self.screenshot_path(&name).exists() {
            self.request_shot(ctx, &name);
        }
        if self.screenshot_cooldown > 0 {
            self.screenshot_cooldown -= 1;
        }
    }

    fn blocked_after_retry(&mut self, app: &mut SignApp, ctx: &egui::Context, frame: u32, shot_requested: bool) {
        if app.has_draft_choice() && !shot_requested && frame > 10 {
            self.request_shot(ctx, &self.shot("draft-choice"));
            self.phase = Phase::WaitAfterRetry { frame, shot_requested: true };
        } else if shot_requested && self.screenshot_cooldown == 0 && frame > 60 {
            // Hold the choice on screen past frame 60 so the orchestrator can copy the
            // choice-state tree JSON while the window is still open.
            self.phase = Phase::PressChoice { tab_done: false };
        } else {
            self.phase = Phase::WaitAfterRetry { frame: frame + 1, shot_requested };
        }
        if self.screenshot_cooldown > 0 {
            self.screenshot_cooldown -= 1;
        }
    }

    fn blocked_press_choice(&mut self, tab_done: bool) {
        if matches!(self.role, Role::BlockedDiscard) && !tab_done {
            self.inject_key(egui::Key::Tab);
            self.phase = Phase::PressChoice { tab_done: true };
        } else {
            self.inject_key(egui::Key::Space);
            self.phase = Phase::WaitAfterChoice { frame: 0, shot_requested: false };
        }
    }

    fn blocked_after_choice(&mut self, ctx: &egui::Context, frame: u32, shot_requested: bool, quit: &mut bool) {
        let name = match self.role {
            Role::BlockedResume => self.shot("resumed"),
            Role::BlockedDiscard => self.shot("discarded"),
            Role::Owner => self.shot("after-choice"),
        };
        if !shot_requested && frame > 10 {
            self.request_shot(ctx, &name);
            self.phase = Phase::WaitAfterChoice { frame, shot_requested: true };
        } else if shot_requested && self.screenshot_cooldown == 0 && frame > 60 {
            // Keep the window open past frame 60 so the orchestrator can screenshot the
            // final state before the app closes.
            self.coord_write("p2-done");
            eprintln!("probe blocked: wrote p2-done, closing");
            *quit = true;
        } else {
            self.phase = Phase::WaitAfterChoice { frame: frame + 1, shot_requested };
        }
        if self.screenshot_cooldown > 0 {
            self.screenshot_cooldown -= 1;
        }
    }

    /// Drive the state machine; returns `true` when the app should close.
    fn tick(&mut self, app: &mut SignApp, ctx: &egui::Context) -> bool {
        let mut quit = false;
        match self.role {
            Role::Owner => self.tick_owner(app, ctx, &mut quit),
            Role::BlockedResume | Role::BlockedDiscard => self.tick_blocked(app, ctx, &mut quit),
        }
        quit
    }

    /// Take all pending events and return them. Called from `raw_input_hook`.
    fn drain_events(&mut self) -> Vec<egui::Event> {
        std::mem::take(&mut self.pending_events)
    }
}

// ── eframe App wrapper ──────────────────────────────────────────────────────

struct Probe {
    app: SignApp,
    mode: Option<egui::Theme>,
    script: Script,
}

impl eframe::App for Probe {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        if let Some(mode) = self.mode {
            input.system_theme = Some(mode);
            input.events.push(egui::Event::SystemTheme(mode));
        }
        input.events.extend(self.script.drain_events());
        self.app.raw_input_hook(_ctx, input);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.app.ui(ui, frame);

        let prep = self.app.prep();
        let role_str = match self.script.role {
            Role::Owner => "owner",
            Role::BlockedResume => "blocked-resume",
            Role::BlockedDiscard => "blocked-discard",
        };
        let state = json!({
            "open": prep.is_some(),
            "blocked": self.app.is_blocked(),
            "draft_choice": self.app.has_draft_choice(),
            "recipients": prep.map(|p| p.recipients().len()),
            "fields": prep.map(|p| p.fields().iter().map(|f| json!({"id":f.id,"recipient":f.recipient})).collect::<Vec<_>>()),
            "save_error": prep.and_then(|p| p.autosave_error()).map(|e| e.to_string()),
            "role": role_str,
            "phase": format!("{:?}", self.script.phase),
        });
        support::metadata(&ctx, state);

        if self.script.tick(&mut self.app, &ctx) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

// ── Entry point ─────────────────────────────────────────────────────────────

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let input = PathBuf::from(args.next().ok_or("INPUT_PDF required")?);
    let evidence = PathBuf::from(args.next().ok_or("EVIDENCE_JSON required")?);

    let mut role = None::<Role>;
    let mut coord = None::<PathBuf>;
    let mut mode = None;
    let mut size = [1440.0_f32, 1000.0_f32];

    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--role") => {
                let r = args.next().ok_or("--role requires a value")?;
                role = Some(match r.to_str() {
                    Some("owner") => Role::Owner,
                    Some("blocked-resume") => Role::BlockedResume,
                    Some("blocked-discard") => Role::BlockedDiscard,
                    _ => return Err("--role must be owner|blocked-resume|blocked-discard".into()),
                });
            }
            Some("--coord") => {
                coord = Some(PathBuf::from(args.next().ok_or("--coord requires a directory")?));
            }
            Some("--light") => mode = Some(egui::Theme::Light),
            Some("--dark") => mode = Some(egui::Theme::Dark),
            Some("--size") => {
                for d in &mut size {
                    *d = args.next().ok_or("--size requires WIDTH HEIGHT")?.to_string_lossy().parse()?;
                    if !d.is_finite() || *d <= 0.0 {
                        return Err("window dimensions must be positive and finite".into());
                    }
                }
            }
            _ => return Err(format!("unknown argument: {}", arg.to_string_lossy()).into()),
        }
    }

    let role = role.ok_or("--role is required")?;
    let coord = coord.ok_or("--coord is required")?;
    std::fs::create_dir_all(&coord)?;

    let evidence_dir = evidence.parent().map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    // Screenshot names carry the evidence stem minus `-evidence` (e.g. `a-p2`) so parallel
    // runs writing into one evidence directory never overwrite each other.
    let stem = evidence.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_owned();
    let prefix = stem.strip_suffix("-evidence").map(str::to_owned).unwrap_or(stem);
    let script = Script::new(role, coord, evidence_dir, prefix);

    eframe::run_native(
        "Linchpin Sign ownership probe",
        eframe::NativeOptions { viewport: egui::ViewportBuilder::default().with_inner_size(size), ..Default::default() },
        Box::new(move |cc| {
            SignApp::install(&cc.egui_ctx)?;
            cc.egui_ctx.enable_accesskit();
            support::install(&cc.egui_ctx, evidence);
            if let Some(m) = mode {
                cc.egui_ctx.set_theme(m);
            }
            let mut app = SignApp::new();
            app.open_path(&input);
            Ok(Box::new(Probe { app, mode, script }))
        }),
    )?;
    Ok(())
}
