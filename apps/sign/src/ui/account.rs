//! Staff sign-in panel (#186). Native only; Linux is the only qualified platform.
//!
//! Network and keyring work runs on one worker thread at a time; the UI polls its result, so the
//! event loop never blocks. Signing in grants no product permission: Send stays unavailable.

use craft_ui_shell::buttons::Button;
use craft_ui_shell::contract::{Bind, Props as _, Show as _, Sizing};
use craft_ui_shell::display::Text;
use craft_ui_shell::notices::Notice;
use craft_ui_shell::text::TextField;
use linchpin_auth_client::{Client, Config, Error, Server, SessionInfo, Trust};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

pub mod text {
    pub const HEADING: &str = "Staff sign-in";
    pub const SERVER: &str = "Sign-in server address";
    pub const CONNECT: &str = "Connect server";
    pub const SIGN_IN: &str = "Sign in with browser";
    pub const CANCEL: &str = "Cancel sign-in";
    pub const SIGN_OUT: &str = "Sign out";
    pub const CHECK: &str = "Check sign-in";
    pub const INVALID_CALLBACK: &str = "An unrelated sign-in response was ignored. Continue in the browser.";
    pub const NO_SERVER: &str = "No sign-in server connected.";
    pub const CONNECTED: &str = "Server configured. Not signed in.";
    pub const CHECKING: &str = "Checking saved sign-in…";
    pub const WAITING: &str = "Waiting for the browser. Finish signing in there, or cancel.";
    pub const SIGNING_OUT: &str = "Signing out…";
    pub const SIGNED_IN: &str = "Last verified as";
    pub const SIGNED_OUT: &str = "Signed out on this device and the server.";
    pub const NO_PERMISSION: &str = "Signing in does not enable sending.";
    pub const UNSUPPORTED: &str = "Staff sign-in is not supported on this platform. Linux only.";
}

const BROWSER_TIMEOUT: Duration = Duration::from_secs(300);

enum Phase {
    Idle,
    Busy(&'static str),
    SignedIn(SessionInfo),
}

type Outcome = (Client, Result<Option<SessionInfo>, Error>);

pub struct Account {
    server_text: String,
    client: Option<Client>,
    phase: Phase,
    message: Option<(bool, String)>,
    job: Option<Receiver<Outcome>>,
    cancel: Arc<AtomicBool>,
    state_dir: Option<PathBuf>,
    trust: Trust,
    bus_address: Option<String>,
    focus: bool,
    /// Phase before the running job, restored when a sign-out fails.
    previous: Option<Phase>,
    /// The startup check treats "nothing stored" as a plain signed-out state.
    quiet_not_signed_in: bool,
    announced: String,
    callback_failures: Option<Arc<AtomicUsize>>,
    invalid_callback_seen: bool,
}

impl Default for Account {
    fn default() -> Self {
        Self {
            server_text: String::new(),
            client: None,
            phase: Phase::Idle,
            message: None,
            job: None,
            cancel: Arc::new(AtomicBool::new(false)),
            state_dir: default_state_dir(),
            trust: Trust::Platform,
            bus_address: None,
            focus: false,
            previous: None,
            quiet_not_signed_in: false,
            announced: String::new(),
            callback_failures: None,
            invalid_callback_seen: false,
        }
    }
}

fn default_state_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))?;
    Some(base.join("linchpin-sign"))
}

impl Account {
    /// Explicit environment for an isolated proof run: non-secret state dir, owned CA roots (still
    /// verified) and a private Secret Service bus. Production uses `Default`.
    pub fn with_environment(state_dir: PathBuf, trust: Trust, bus_address: Option<String>) -> Self {
        let mut account = Self::default();
        account.state_dir = Some(state_dir);
        account.trust = trust;
        account.bus_address = bus_address;
        account
    }

    /// Restores the saved server, if any, and checks its stored sign-in in the background.
    pub fn restore(&mut self) {
        if let Some(server) = self.state_dir.as_deref().and_then(linchpin_auth_client::load_server) {
            self.server_text = server.as_str().to_owned();
            if self.make_client(server).is_ok() {
                self.run(text::CHECKING, |c, _| c.session().map(Some));
                // A fresh install has nothing stored; that is not an error to show.
                self.quiet_not_signed_in = true;
            }
        }
    }

    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    pub fn signed_in(&self) -> Option<&SessionInfo> {
        match &self.phase {
            Phase::SignedIn(info) => Some(info),
            _ => None,
        }
    }

    /// Current status sentence, as shown and announced.
    pub fn status(&self) -> String {
        if !linchpin_auth_client::PLATFORM_QUALIFIED {
            return text::UNSUPPORTED.to_owned();
        }
        match &self.phase {
            Phase::Busy(s) => (*s).to_owned(),
            Phase::SignedIn(info) => format!("{} {}", text::SIGNED_IN, info.display_name),
            Phase::Idle if self.client.is_some() => text::CONNECTED.to_owned(),
            Phase::Idle => text::NO_SERVER.to_owned(),
        }
    }

    /// Last error or confirmation, if any.
    pub fn message(&self) -> Option<&str> {
        self.message.as_ref().map(|(_, m)| m.as_str())
    }

    pub fn set_server_text(&mut self, value: &str) {
        value.clone_into(&mut self.server_text);
    }

    fn make_client(&mut self, server: Server) -> Result<(), Error> {
        let state_dir = self.state_dir.clone().ok_or(Error::Platform)?;
        let config =
            Config { server, trust: self.trust.clone(), state_dir, device_name: "Linchpin Sign".to_owned(), bus_address: self.bus_address.clone() };
        self.client = Some(Client::new(config)?);
        Ok(())
    }

    /// Validates and saves the server address. No network call.
    pub fn connect(&mut self) {
        if self.busy() || self.signed_in().is_some() {
            return;
        }
        let result = Server::parse(&self.server_text).and_then(|server| {
            self.make_client(server.clone())?;
            linchpin_auth_client::save_server(self.state_dir.as_deref().ok_or(Error::Platform)?, &server)
        });
        self.message = result.err().map(|e| (true, e.to_string()));
        self.focus = true;
    }

    /// Starts the system-browser flow in the background.
    pub fn sign_in(&mut self) {
        if self.signed_in().is_none() {
            self.run(text::WAITING, |c, cancel| c.sign_in(BROWSER_TIMEOUT, &cancel).map(Some));
        }
    }

    pub fn cancel(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    /// Rechecks saved identity and exposes remote disablement, revocation or network failure.
    pub fn check_session(&mut self) {
        self.run(text::CHECKING, |client, _| client.session().map(Some));
    }

    pub fn sign_out(&mut self) {
        if self.signed_in().is_some() {
            self.run(text::SIGNING_OUT, |c, _| c.sign_out().map(|()| None));
        }
    }

    fn run(&mut self, busy: &'static str, job: impl FnOnce(&mut Client, Arc<AtomicBool>) -> Result<Option<SessionInfo>, Error> + Send + 'static) {
        if self.busy() {
            return;
        }
        let Some(mut client) = self.client.take() else {
            self.message = Some((true, text::NO_SERVER.to_owned()));
            return;
        };
        self.callback_failures = (busy == text::WAITING).then(|| {
            let count = client.callback_failures();
            count.store(0, Ordering::Relaxed);
            count
        });
        self.invalid_callback_seen = false;
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        let (tx, rx) = channel();
        let previous = std::mem::replace(&mut self.phase, Phase::Busy(busy));
        self.previous = Some(previous);
        self.message = None;
        self.quiet_not_signed_in = false;
        std::thread::spawn(move || {
            let result = job(&mut client, cancel);
            let _ = tx.send((client, result));
        });
        self.job = Some(rx);
    }

    /// Collects a finished job. Returns true when the visible state changed.
    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.job else { return false };
        let (client, result) = match rx.try_recv() {
            Ok(outcome) => outcome,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => {
                self.job = None;
                self.phase = Phase::Idle;
                self.message = Some((true, Error::Platform.to_string()));
                return true;
            }
        };
        self.job = None;
        self.client = Some(client);
        let was = self.previous.take();
        let signing_out = matches!(self.phase, Phase::Busy(text::SIGNING_OUT));
        let quiet = std::mem::take(&mut self.quiet_not_signed_in);
        match result {
            Ok(Some(info)) => {
                self.phase = Phase::SignedIn(info);
                self.message = None;
            }
            Ok(None) => {
                self.phase = Phase::Idle;
                self.message = Some((false, text::SIGNED_OUT.to_owned()));
            }
            Err(Error::NotSignedIn) if quiet => self.phase = Phase::Idle,
            Err(e) => {
                // A failed sign-out leaves the device signed in, so the user can retry honestly.
                self.phase = match (signing_out, was) {
                    (true, Some(Phase::SignedIn(info))) => Phase::SignedIn(info),
                    _ => Phase::Idle,
                };
                self.message = Some((true, e.to_string()));
            }
        }
        self.focus = true;
        true
    }

    pub fn update(&mut self, ctx: &egui::Context) {
        if self.poll() {
            ctx.request_repaint();
        }
        if self.busy() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if matches!(self.phase, Phase::Busy(text::WAITING))
            && !self.invalid_callback_seen
            && self.callback_failures.as_ref().is_some_and(|count| count.load(Ordering::Relaxed) > 0)
        {
            self.invalid_callback_seen = true;
            self.message = Some((false, text::INVALID_CALLBACK.to_owned()));
        }
        let status = self.status();
        let announcement = match self.message() {
            Some(message) => format!("{status}. {message}"),
            None => status,
        };
        if announcement != self.announced {
            craft_ui_shell::runtime::access::announce(ctx, &announcement, craft_ui_shell::runtime::access::Politeness::Polite);
            self.announced = announcement;
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        self.update(ui.ctx());
        Text::new(text::HEADING).role(craft_theme::TypeRole::Heading).show(ui);
        if !linchpin_auth_client::PLATFORM_QUALIFIED {
            Notice::new(craft_theme::variant::Tone::Info, text::UNSUPPORTED).show(ui);
            return;
        }
        let status = self.status();
        Text::new(status).show(ui);
        if self.client.is_some() && !self.busy() && Button::new(text::CHECK).show(ui).clicked() {
            self.check_session();
        }
        if let Some((bad, message)) = &self.message {
            let tone = if *bad { craft_theme::variant::Tone::Bad } else { craft_theme::variant::Tone::Info };
            Notice::new(tone, message.clone()).show(ui);
        }
        let take_focus = std::mem::take(&mut self.focus);
        let mut connect = false;
        let response = match &self.phase {
            Phase::Busy(text::WAITING) => Some(Button::new(text::CANCEL).show(ui)).map(|b| (b, Action::Cancel)),
            Phase::Busy(_) => None,
            Phase::SignedIn(_) => {
                Text::new(text::NO_PERMISSION).shade(craft_ui_shell::display::Shade::Muted).show(ui);
                Some((Button::new(text::SIGN_OUT).show(ui), Action::SignOut))
            }
            Phase::Idle => {
                Text::new(text::SERVER).role(craft_theme::TypeRole::Caption).show(ui);
                let previous_address = self.server_text.clone();
                TextField::new(text::SERVER, Bind::bound(&mut self.server_text)).sizing(Sizing::FillWidth).show(ui);
                if self.server_text != previous_address {
                    self.client = None;
                }
                connect = Button::new(text::CONNECT).variant(craft_theme::Variant::GHOST).show(ui).clicked();
                let sign_in = Button::new(text::SIGN_IN).enabled(self.client.is_some()).show(ui);
                Some((sign_in, Action::SignIn))
            }
        };
        if connect {
            self.connect();
        }
        if let Some((button, action)) = response {
            if take_focus {
                button.request_focus();
            }
            if button.clicked() {
                match action {
                    Action::SignIn => self.sign_in(),
                    Action::Cancel => self.cancel(),
                    Action::SignOut => self.sign_out(),
                }
            }
        }
    }
}

enum Action {
    SignIn,
    Cancel,
    SignOut,
}

impl Drop for Account {
    fn drop(&mut self) {
        // A worker can outlive its panel; dropping the panel cancels its pending flow.
        self.cancel.store(true, Ordering::SeqCst);
    }
}
