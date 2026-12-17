//! Read-only administration operations shared by the native and headless entry points.

pub mod add_signing;
pub mod ai_activity;
pub mod plan_connection;
mod plan_panel;
pub mod plan_usage;
pub mod share_management;
mod share_panel;
pub mod ui;
mod workspace_auth;

use linchpin_auth_client::Server;
use std::path::PathBuf;

/// The Auth browser page that manages staff. `Server` origins always end with "/", so this is the
/// origin plus the `admin` path. Auth enforces administrator access there; Admin itself infers no
/// authority from it.
pub fn staff_management_url(server: &Server) -> String {
    format!("{}admin", server.as_str())
}

/// Admin's non-secret state directory. The Auth server origin is the only thing stored here;
/// credentials live with the Auth browser session and the Auth client's own store.
pub fn default_state_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))?;
    Some(base.join("linchpin-admin"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyntheticShareResult {
    RecipientVerified,
    RecipientFailed,
}

impl SyntheticShareResult {
    pub fn label(self) -> &'static str {
        match self {
            Self::RecipientVerified => "The recipient received the exact synthetic test file.",
            Self::RecipientFailed => "The synthetic service responded, but the recipient file could not be verified.",
        }
    }
}

/// Synthetic cases contain no live endpoint, identity, or credentials.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fixture {
    Empty,
    Denied,
    Recover,
    /// Exercises partial annual bundle activation then retry success.
    PartialBundle,
}

impl Fixture {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "empty" => Some(Self::Empty),
            "denied" => Some(Self::Denied),
            "recover" => Some(Self::Recover),
            "partial-bundle" => Some(Self::PartialBundle),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Availability {
    Unavailable,
    Idle,
    Loading,
    Empty,
    Denied,
    Failed,
    FixtureReachable,
}

impl Availability {
    pub fn label(self) -> &'static str {
        match self {
            Self::Unavailable => "Service availability is unavailable until staff sign-in and service status checks are connected.",
            Self::Idle => "Ready to check the synthetic services.",
            Self::Loading => "Checking service availability…",
            Self::Empty => "The synthetic response contained no services.",
            Self::Denied => "The synthetic service refused access.",
            Self::Failed => "The synthetic service could not be reached. Try again.",
            Self::FixtureReachable => "The synthetic Sign and Share services responded.",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Refresh,
    Retry,
}

pub type ServiceAvailability = FixtureRead;

/// Read state for an explicitly selected synthetic task. Each task owns its own attempt history.
pub struct FixtureRead {
    fixture: Option<Fixture>,
    state: Availability,
    completed_attempt: bool,
}

impl FixtureRead {
    pub fn new(fixture: Option<Fixture>) -> Self {
        Self { fixture, state: if fixture.is_some() { Availability::Idle } else { Availability::Unavailable }, completed_attempt: false }
    }

    pub fn state(&self) -> Availability {
        self.state
    }

    pub fn can_run(&self, command: Command) -> bool {
        self.fixture.is_some()
            && match command {
                Command::Refresh => {
                    matches!(self.state, Availability::Idle | Availability::Empty | Availability::Denied | Availability::FixtureReachable)
                }
                Command::Retry => self.state == Availability::Failed,
            }
    }

    pub fn dispatch(&mut self, command: Command) -> bool {
        if !self.can_run(command) {
            return false;
        }
        self.state = Availability::Loading;
        true
    }

    /// Complete the current synthetic operation. The desktop host renders Loading first.
    pub fn finish(&mut self) {
        if self.state != Availability::Loading {
            return;
        }
        self.state = match self.fixture {
            Some(Fixture::Empty) => Availability::Empty,
            Some(Fixture::Denied) => Availability::Denied,
            Some(Fixture::Recover | Fixture::PartialBundle) if self.completed_attempt => Availability::FixtureReachable,
            Some(Fixture::Recover | Fixture::PartialBundle) => Availability::Failed,
            None => Availability::Unavailable,
        };
        self.completed_attempt = true;
    }
}
