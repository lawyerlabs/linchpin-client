//! Admin's workspace gate. Shared Auth owns credentials and verifies each session.

use crate::ui::live_read_status;
use craft_ui_shell::{
    buttons::Button,
    contract::{Bind, Props, Show, Sizing},
    display::Text,
    runtime::env::{Env, Word},
    text::TextField,
};
use linchpin_auth_client::{Client, Config, Error, Server, SessionInfo, Trust, save_server};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

const RECHECK: Duration = Duration::from_secs(30);
const SESSION_LEASE: Duration = Duration::from_secs(45);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Verify,
    SignIn,
    SignOut,
}

pub(crate) struct Gate {
    state_dir: Option<PathBuf>,
    server: Option<Server>,
    address: String,
    session: Option<(SessionInfo, Instant)>,
    pending: Option<(Action, mpsc::Receiver<Result<Option<SessionInfo>, Error>>)>,
    cancel: Arc<AtomicBool>,
    status: Option<Error>,
    sign_out_failed: bool,
    focus_retry_sign_out: bool,
    focus_sign_in: bool,
}

impl Gate {
    pub(crate) fn new(state_dir: Option<PathBuf>, server: Option<Server>, ctx: &egui::Context) -> Self {
        let address = server.as_ref().map_or_else(String::new, |server| server.as_str().to_owned());
        let mut gate = Self {
            state_dir,
            server,
            address,
            session: None,
            pending: None,
            cancel: Arc::default(),
            status: None,
            sign_out_failed: false,
            focus_retry_sign_out: false,
            focus_sign_in: false,
        };
        if gate.server.is_some() {
            gate.start(Action::Verify, ctx);
        }
        gate
    }

    pub(crate) fn current(&self) -> Option<(&Server, &SessionInfo)> {
        let (session, observed) = self.session.as_ref()?;
        (observed.elapsed() < SESSION_LEASE).then_some((self.server.as_ref()?, session))
    }

    pub(crate) fn poll(&mut self, ctx: &egui::Context) {
        if let Some((action, rx)) = &self.pending {
            let result = match rx.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => Err(Error::Platform),
            };
            // NotSignedIn during sign-out means the session already ended: treat as success.
            let sign_out_err = result.as_ref().err().copied().filter(|e| *e != Error::NotSignedIn);
            self.sign_out_failed = *action == Action::SignOut && sign_out_err.is_some();
            self.focus_retry_sign_out = self.sign_out_failed;
            if self.session.is_some() && !matches!(&result, Ok(Some(_))) {
                self.focus_sign_in = true;
            }
            if *action == Action::Verify
                && let (Some((old, _)), Ok(Some(new))) = (&self.session, &result)
                && (old.user_id != new.user_id || old.device_id != new.device_id)
            {
                self.session = None;
                self.focus_sign_in = true;
                self.status = Some(Error::NotSignedIn);
            } else {
                self.status = result.as_ref().err().copied().filter(|error| *error != Error::NotSignedIn);
                self.session = result.ok().flatten().map(|session| (session, Instant::now()));
            }
            self.pending = None;
        }
        if let Some((_, observed)) = &self.session {
            if observed.elapsed() >= RECHECK {
                let remaining = SESSION_LEASE.saturating_sub(observed.elapsed());
                self.start(Action::Verify, ctx);
                ctx.request_repaint_after(remaining);
            } else {
                ctx.request_repaint_after(RECHECK.saturating_sub(observed.elapsed()));
            }
        }
    }

    pub(crate) fn sign_out(&mut self, ctx: &egui::Context) {
        self.session = None;
        self.focus_sign_in = true;
        self.start(Action::SignOut, ctx);
    }

    pub(crate) fn show(&mut self, ui: &mut egui::Ui) {
        let background = linchpin_theme::color(Env::of(ui).tokens.color.surface.background);
        ui.painter().rect_filled(ui.max_rect(), 0.0, background);
        linchpin_workspace::start_header(ui, "Admin", |_| {});
        linchpin_workspace::pane_body(ui, "admin-sign-in", |ui| {
            crate::ui::section_heading(ui, "Sign in to your firm");
            Text::new(Word::plain("Sign in through your firm's Auth server to open Admin.")).show(ui);
            if let Some((action, _)) = &self.pending {
                live_read_status(
                    ui,
                    match action {
                        Action::Verify => "Checking your firm session…",
                        Action::SignIn => "Finish signing in in your browser.",
                        Action::SignOut => "Signing out…",
                    },
                );
                if *action == Action::SignIn && Button::new(Word::plain("Cancel sign-in")).show(ui).clicked() {
                    self.cancel.store(true, Ordering::SeqCst);
                }
                return;
            }
            if let Some(error) = self.status {
                ui.label(error.to_string());
            }
            if self.sign_out_failed {
                live_read_status(ui, "Sign-out did not finish. Your session may still be active.");
                let retry = Button::new(Word::plain("Retry sign-out")).show(ui);
                if std::mem::take(&mut self.focus_retry_sign_out) {
                    retry.request_focus();
                }
                if retry.clicked() {
                    self.start(Action::SignOut, ui.ctx());
                }
                return;
            }
            if !linchpin_auth_client::PLATFORM_QUALIFIED {
                live_read_status(ui, "Native firm sign-in is unavailable on this platform.");
                return;
            }
            TextField::new("Auth server", Bind::bound(&mut self.address)).sizing(Sizing::FillWidth).show(ui);
            let sign_in = Button::new(Word::plain("Sign in")).show(ui);
            if std::mem::take(&mut self.focus_sign_in) {
                sign_in.request_focus();
            }
            if sign_in.clicked() {
                match Server::parse(&self.address) {
                    Ok(server) if self.state_dir.as_deref().is_some_and(|dir| save_server(dir, &server).is_ok()) => {
                        self.server = Some(server);
                        self.start(Action::SignIn, ui.ctx());
                    }
                    Ok(_) => self.status = Some(Error::Platform),
                    Err(error) => self.status = Some(error),
                }
            }
        });
    }

    fn start(&mut self, action: Action, ctx: &egui::Context) {
        let (Some(state_dir), Some(server)) = (self.state_dir.clone(), self.server.clone()) else {
            self.status = Some(Error::Platform);
            return;
        };
        self.cancel.store(true, Ordering::SeqCst);
        self.cancel = Arc::default();
        let cancel = self.cancel.clone();
        let (tx, rx) = mpsc::channel();
        self.pending = Some((action, rx));
        self.status = None;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = Client::new(Config { server, trust: Trust::Platform, state_dir, device_name: "Linchpin Admin".into(), bus_address: None })
                .and_then(|mut client| match action {
                    Action::Verify => client.session().map(Some),
                    Action::SignIn => client.sign_in(Duration::from_secs(120), &cancel).map(Some),
                    Action::SignOut => client.sign_out().map(|()| None),
                });
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revoked_session_closes_gate_and_returns_focus_to_sign_in() {
        let ctx = egui::Context::default();
        let server = Server::parse("https://firm.example.test").expect("valid server");
        let mut gate = Gate::new(None, None, &ctx);
        gate.server = Some(server);
        gate.session =
            Some((SessionInfo { user_id: "user".into(), display_name: "Synthetic user".into(), device_id: "device".into() }, Instant::now()));
        let (sender, receiver) = mpsc::channel();
        gate.pending = Some((Action::Verify, receiver));
        sender.send(Err(Error::DeviceRevoked)).expect("receiver open");

        gate.poll(&ctx);

        assert!(gate.current().is_none());
        assert_eq!(gate.status, Some(Error::DeviceRevoked));
        assert!(gate.focus_sign_in);
    }
}
