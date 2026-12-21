//! Native sign-in for Linchpin desktop apps (#186). Linux is the only qualified platform.
//!
//! Flow: system browser + literal-loopback callback with random state and S256 PKCE, then
//! `POST /native/exchange`. The refresh credential lives only in the OS Secret Service; access
//! token, state and verifier stay in memory. Every other platform reports `Error::Unsupported`.

pub mod admission;
mod callback;
mod client;
pub mod entitlement;
mod error;
pub mod members;
pub mod plan;
mod secret;
pub mod session_bridge;
mod store;
mod transport;

pub use callback::{Callback, Pending, parse_callback};
pub use client::{Client, Config, load_server, open_browser, save_server};
pub use error::{Error, Result};
pub use secret::Secret;
pub use store::{CredentialLock, SecretStore};
pub use transport::{Delegated, MailStatus, Server, SessionInfo, StaffUser, TlsMode, Tokens, Trust, map_status};

/// True only where sign-in and protected storage are qualified.
pub const PLATFORM_QUALIFIED: bool = cfg!(target_os = "linux");
