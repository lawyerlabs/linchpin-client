//! LinchpinShare bridge (#138, step 4, spec §8.2): the sender's device credentials, the HTTPS
//! transport and the calls to `ee/services/share`. The wire types and the crypto come from
//! `linchpin-share-workflow`.
//!
//! The bridge never logs a token, a key, a proof or file content, and it fails closed on any
//! answer share-v1 does not allow.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod credentials;
pub mod device;
mod error;
pub mod server;
pub mod share;
mod transport;

pub use credentials::{CredentialFile, Credentials};
pub use device::{Client, Clock, DeviceStatus};
pub use error::{ClientError, Result};
pub use server::ServerUrl;
pub use share::{Opened, Shared};
