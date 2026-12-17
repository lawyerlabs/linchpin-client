//! The compose model (spec §9.1): what the sender sees and changes before a review. It owns a
//! [`Workflow`] and the sender's password choice, and pushes every option change back through
//! [`Workflow::set_options`], so any edit clears the review and the stage returns to `Composing`
//! (spec §8.1). No network, no UI and no file system access.

use std::fmt;

use linchpin_share_workflow::RandomSource;
use linchpin_share_workflow::keys::Password;
use linchpin_share_workflow::password;
use linchpin_share_workflow::workflow::{Review, SourceFile, Workflow};

pub use linchpin_share_workflow::wire::EXPIRY_CHOICES;

/// Where the sender's password stands. The password text itself lives in the workflow's options.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordMode {
    /// The app generated the password; the sender may copy it.
    Generated,
    /// The sender typed one.
    Custom,
    /// No password on this share.
    Off,
}

/// The reminder shown next to **Copy password** (spec §9.4).
pub const PASSWORD_HINT: &str = "For the most privacy, send the password by text or phone.";

/// The soft warning shown while the password is off (spec §9.4).
pub const NO_PASSWORD_WARNING: &str =
    "Without a password, email security scanners may open this message before your recipient, and your email provider can read it.";

/// Every registered command of the share app (spec §9.1), in the spec's order.
pub const COMMANDS: &[&str] = &[
    "share.compose.set_note",
    "share.compose.add_file",
    "share.compose.remove_file",
    "share.options.set",
    "share.review",
    "share.upload",
    "share.copy_link",
    "share.list",
    "share.delete",
    "share.device.enrol",
    "share.device.status",
    "share.device.forget",
];

/// Why a compose-model operation failed. Messages never contain password text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The workflow core refused the change (state, limit or random source).
    Workflow(linchpin_share_workflow::Error),
    /// The expiry is not one of the offered choices.
    InvalidExpiry,
    /// The two typed passwords are not the same.
    PasswordMismatch,
    /// The typed password is empty.
    EmptyPassword,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Workflow(why) => write!(f, "The share cannot be changed: {why}"),
            Error::InvalidExpiry => write!(f, "The share must expire in 1 hour, 1 day, 7 days or 30 days."),
            Error::PasswordMismatch => write!(f, "The two passwords do not match."),
            Error::EmptyPassword => write!(f, "The password must not be empty."),
        }
    }
}

impl std::error::Error for Error {}

impl From<linchpin_share_workflow::Error> for Error {
    fn from(why: linchpin_share_workflow::Error) -> Self {
        Error::Workflow(why)
    }
}

/// Results in this crate.
pub type Result<T> = std::result::Result<T, Error>;

/// The sender's draft share: the workflow's note, files and options, plus the password choice.
pub struct Composition {
    workflow: Workflow,
    mode: PasswordMode,
}

impl Composition {
    /// A new draft: read-once, seven days ([`linchpin_share_workflow::wire::DEFAULT_EXPIRY`]) and
    /// a generated password (spec §9.4).
    pub fn new(rng: RandomSource<'_>) -> Result<Self> {
        let mut composition = Self { workflow: Workflow::new(), mode: PasswordMode::Generated };
        let pw = password::generate(rng)?;
        composition.push(PasswordMode::Generated, Some(pw))?;
        Ok(composition)
    }

    /// Sets the note in the message.
    pub fn set_note(&mut self, text: &str) -> Result<()> {
        Ok(self.workflow.set_note(text)?)
    }

    /// Adds a file the host has already read into memory.
    pub fn add_file(&mut self, file: SourceFile) -> Result<()> {
        Ok(self.workflow.add_file(file)?)
    }

    /// Removes the file at `index`.
    pub fn remove_file(&mut self, index: usize) -> Result<()> {
        Ok(self.workflow.remove_file(index)?)
    }

    /// Sets how long the share lives. Only the offered choices are accepted.
    pub fn set_expiry(&mut self, secs: u64) -> Result<()> {
        if !EXPIRY_CHOICES.contains(&secs) {
            return Err(Error::InvalidExpiry);
        }
        let mut options = self.workflow.options().clone();
        options.expires_in_secs = secs;
        Ok(self.workflow.set_options(options)?)
    }

    /// Sets read-once or reusable (spec §9.4). Switching to reusable turns a generated password
    /// off (a typed one stays); switching to read-once replaces an off password with a fresh
    /// generated one.
    pub fn set_read_once(&mut self, read_once: bool, rng: RandomSource<'_>) -> Result<()> {
        let current = self.mode;
        let (mode, password) = match (read_once, current) {
            (false, PasswordMode::Generated) => (PasswordMode::Off, None),
            (true, PasswordMode::Off) => (PasswordMode::Generated, Some(password::generate(rng)?)),
            _ => (current, self.workflow.options().password.clone()),
        };
        let mut options = self.workflow.options().clone();
        options.read_once = read_once;
        options.password = password;
        self.workflow.set_options(options)?;
        self.mode = mode;
        Ok(())
    }

    /// Replaces the password with a freshly generated one.
    pub fn use_generated_password(&mut self, rng: RandomSource<'_>) -> Result<()> {
        let pw = password::generate(rng)?;
        self.push(PasswordMode::Generated, Some(pw))
    }

    /// Turns the password off.
    pub fn turn_password_off(&mut self) -> Result<()> {
        self.push(PasswordMode::Off, None)
    }

    /// Types a custom password, entered twice. Both entries must match and be non-empty; on
    /// error the previous choice stands.
    pub fn set_custom_password(&mut self, first: &str, second: &str) -> Result<()> {
        if first != second {
            return Err(Error::PasswordMismatch);
        }
        let pw = Password::new(first).map_err(|_| Error::EmptyPassword)?;
        self.push(PasswordMode::Custom, Some(pw))
    }

    /// The sender's password choice.
    pub fn password_mode(&self) -> PasswordMode {
        self.mode
    }

    /// The generated password's text, for **Copy password**; only in [`PasswordMode::Generated`].
    pub fn generated_password(&self) -> Option<&str> {
        if self.mode != PasswordMode::Generated {
            return None;
        }
        self.workflow.options().password.as_ref().map(Password::expose)
    }

    /// The soft warning for a password-free share, shown exactly when the password is off.
    pub fn warning(&self) -> Option<&'static str> {
        (self.mode == PasswordMode::Off).then_some(NO_PASSWORD_WARNING)
    }

    /// Pushes the current options and freezes the note, files and options for the sender to
    /// confirm. `max_total` is the firm's size limit, at most 100 MiB.
    pub fn review(&mut self, max_total: u64) -> Result<&Review> {
        let options = self.workflow.options().clone();
        self.workflow.set_options(options)?;
        Ok(self.workflow.review(max_total)?)
    }

    /// The workflow core, for the bridge to upload from.
    pub fn workflow(&self) -> &Workflow {
        &self.workflow
    }

    /// The workflow core, mutably, for the bridge's upload steps.
    pub fn workflow_mut(&mut self) -> &mut Workflow {
        &mut self.workflow
    }

    /// Stores `password` under `mode` through the workflow, so the stage returns to `Composing`.
    fn push(&mut self, mode: PasswordMode, password: Option<Password>) -> Result<()> {
        let mut options = self.workflow.options().clone();
        options.password = password;
        self.workflow.set_options(options)?;
        self.mode = mode;
        Ok(())
    }
}

impl fmt::Debug for Composition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // No password text, ever: only the fact that one is set.
        f.debug_struct("Composition")
            .field("expires_in_secs", &self.workflow.options().expires_in_secs)
            .field("read_once", &self.workflow.options().read_once)
            .field("password_mode", &self.mode)
            .field("has_password", &self.workflow.options().password.is_some())
            .field("files", &self.workflow.files().len())
            .finish_non_exhaustive()
    }
}
