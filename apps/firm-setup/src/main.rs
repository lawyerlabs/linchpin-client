//! Native, read-only firm setup status window. No live credentials are read.

use craft_ui_shell::{
    runtime::frame::FrameInput,
    shell::embed::{self, CloseDecision},
};
use linchpin_firm_setup::{
    host::{self, Assessment},
    release::{self, ReleaseState, VerifiedRelease},
    release_state::{self, RecordError},
    status_ui::{self, Candidate, Image, Metadata, Recorded, View},
};
use linchpin_theme::LinchpinTheme;
use std::{
    error::Error,
    io,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::Duration,
};

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1).peekable();
    let headless = args.next_if(|arg| arg == "--status").is_some();
    let candidate = match (args.next(), args.next(), args.next()) {
        (None, None, None) => None,
        (Some(flag), Some(path), None) if flag == "--candidate" => Some(PathBuf::from(path)),
        _ => {
            eprintln!("Usage: linchpin-firm-setup [--status] [--candidate ENVELOPE.json]");
            return ExitCode::from(2);
        }
    };
    if headless {
        return Snapshot::read(candidate.as_deref()).print_status();
    }
    match run_window(candidate) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Firm setup status is unavailable: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run_window(candidate: Option<PathBuf>) -> eframe::Result {
    eframe::run_native(
        "Linchpin Firm Setup",
        eframe::NativeOptions::default(),
        Box::new(move |cc| {
            let (sender, receiver) = mpsc::channel();
            let ctx = cc.egui_ctx.clone();
            std::thread::Builder::new().name("firm-setup-status".into()).spawn(move || {
                let snapshot = Snapshot::read(candidate.as_deref());
                if sender.send(snapshot).is_ok() {
                    ctx.request_repaint();
                }
            })?;
            Ok(Box::new(App::new(&cc.egui_ctx, receiver)?))
        }),
    )
}

struct Snapshot {
    assessment: Assessment,
    candidate: Option<Result<VerifiedRelease, release::VerifyError>>,
    recorded: Result<Option<VerifiedRelease>, RecordError>,
}

impl Snapshot {
    fn read(candidate: Option<&Path>) -> Self {
        let candidate = candidate.and_then(|path| release::read_candidate(path).ok());
        let recorded = local_state_dir().and_then(|path| release_state::load_accepted(&path));
        Self { assessment: host::probe(), candidate, recorded }
    }

    fn print_status(&self) -> ExitCode {
        println!("Host prerequisites: {:?}", self.assessment.overall());
        for (label, check) in [
            ("Windows", &self.assessment.windows),
            ("WSL 2", &self.assessment.wsl2),
            ("WSL container CLI", &self.assessment.wslc),
            ("Tailscale", &self.assessment.tailscale),
            ("Storage", &self.assessment.storage),
            ("Write permissions", &self.assessment.permissions),
        ] {
            println!("{label}: {:?}. {}", check.status, check.guidance);
        }
        let candidate_ok = match &self.candidate {
            Some(Ok(release)) => {
                print_release("Candidate", release);
                release.manifest().state == ReleaseState::Published
            }
            Some(Err(_)) => {
                println!("Candidate: invalid");
                false
            }
            None => {
                println!("Candidate: unavailable");
                false
            }
        };
        match &self.recorded {
            Ok(Some(release)) => print_release("Last recorded release", release),
            Ok(None) => println!("Last recorded release: none"),
            Err(_) => println!("Last recorded release: unavailable or invalid"),
        }
        println!("A checked or recorded release is not an installed or running stack.");
        if self.assessment.overall() == host::Status::Confirmed && candidate_ok && self.recorded.is_ok() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        }
    }
}

fn print_release(label: &str, release: &VerifiedRelease) {
    let manifest = release.manifest();
    println!("{label}: verified {:?}, {} (revision {})", manifest.state, manifest.release_id, manifest.revision);
    for image in &manifest.images {
        println!("  {}: {}", image.role, image.reference);
    }
}

fn local_state_dir() -> Result<PathBuf, RecordError> {
    #[cfg(windows)]
    if let Some(base) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).filter(|path| path.is_absolute()) {
        return Ok(base.join("Linchpin").join("Firm Setup"));
    }
    Err(RecordError::Io(io::ErrorKind::NotFound.into()))
}

struct App {
    theme: LinchpinTheme,
    receiver: Receiver<Snapshot>,
    snapshot: Option<Snapshot>,
    probe_failed: bool,
}

impl App {
    fn new(ctx: &egui::Context, receiver: Receiver<Snapshot>) -> Result<Self, Box<dyn Error + Send + Sync>> {
        let theme = LinchpinTheme::load()?;
        LinchpinTheme::install(ctx)?;
        Ok(Self { theme, receiver, snapshot: None, probe_failed: false })
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, ctx: &egui::Context, _: &mut egui::RawInput) {
        embed::before_input(ctx, |_| FrameInput::new(self.theme.root_env(ctx)));
    }

    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        embed::logic(ctx, || CloseDecision::Close);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        embed::before_ui(ui.ctx(), frame);
        LinchpinTheme::page(ui, |ui| self.show(ui));
    }
}

impl App {
    fn show(&mut self, ui: &mut egui::Ui) {
        if self.snapshot.is_none() && !self.probe_failed {
            match self.receiver.try_recv() {
                Ok(snapshot) => self.snapshot = Some(snapshot),
                Err(TryRecvError::Disconnected) => self.probe_failed = true,
                Err(TryRecvError::Empty) => ui.ctx().request_repaint_after(Duration::from_millis(200)),
            }
        }
        if self.probe_failed {
            status_ui::show_unavailable(ui, &english);
            return;
        }
        let Some(snapshot) = &self.snapshot else {
            let view = View { candidate: Candidate::Unavailable, recorded: Recorded::Unavailable };
            status_ui::show(ui, None, &view, &english);
            return;
        };
        let candidate_images = snapshot.candidate.as_ref().and_then(|candidate| candidate.as_ref().ok()).map(image_rows);
        let candidate = match (&snapshot.candidate, candidate_images.as_deref()) {
            (Some(Ok(release)), Some(images)) if release.manifest().state == ReleaseState::Withdrawn => {
                Candidate::Withdrawn(metadata(release, images))
            }
            (Some(Ok(release)), Some(images)) => Candidate::Verified(metadata(release, images)),
            (Some(Err(_)), _) => Candidate::Invalid,
            _ => Candidate::Unavailable,
        };
        let recorded_images = snapshot.recorded.as_ref().ok().and_then(Option::as_ref).map(image_rows);
        let recorded = match (&snapshot.recorded, recorded_images.as_deref()) {
            (Ok(Some(release)), Some(images)) => Recorded::Present(metadata(release, images)),
            (Ok(None), _) => Recorded::None,
            _ => Recorded::Unavailable,
        };
        status_ui::show(ui, Some(&snapshot.assessment), &View { candidate, recorded }, &english);
    }
}

fn image_rows(release: &VerifiedRelease) -> Vec<Image<'_>> {
    release.manifest().images.iter().map(|image| Image { role: &image.role, reference: &image.reference }).collect()
}

fn metadata<'a>(release: &'a VerifiedRelease, images: &'a [Image<'a>]) -> Metadata<'a> {
    Metadata { release_id: &release.manifest().release_id, revision: release.manifest().revision, images }
}

// English-key fallback; this tool does not select or load a translation pack yet.
fn english(key: &'static str) -> String {
    key.to_owned()
}

#[cfg(test)]
mod tests {
    use super::{App, mpsc};
    use egui_kittest::{Harness, kittest::Queryable};

    /// Runs the window's own eframe hooks in order. The runtime's debug checks fail here if the
    /// window does not install it.
    #[test]
    fn the_window_opens_and_reports_a_stopped_check() {
        let (sender, receiver) = mpsc::channel();
        let mut window = Harness::builder().build_eframe(|cc| App::new(&cc.egui_ctx, receiver).unwrap());
        window.run_steps(3);
        assert!(window.query_by_label("Checking host prerequisites").is_some());
        drop(sender);
        window.run_steps(2);
        assert!(window.query_by_label("Checking host prerequisites").is_none());
    }
}
