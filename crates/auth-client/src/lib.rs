//! HTTPS client for the private Auth service: admission checks, browser-session delegation,
//! member administration and plan reads. Services call it with their own service credential.

pub mod admission;
pub mod entitlement;
mod error;
pub mod members;
pub mod plan;
mod secret;
pub mod session_bridge;
mod transport;

pub use error::{Error, Result};
pub use secret::Secret;
pub use transport::{Delegated, MailStatus, Server, TlsMode, Trust, map_status};
