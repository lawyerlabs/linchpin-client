//! LinchpinShare workflow core (#138): the envelope, its cryptography, the wire types and the
//! share state machine. It does no IO, holds no credentials and makes no policy decisions; the
//! bridge (`share-client`), the service and the browser viewer build on it.
//!
//! The format is `linchpin/contracts/firm-apps/workflows/share-v1.md`. Behaviour comes from the
//! LinchpinShare spec (`linchpin/docs/secure-share-spec.md`) and these public sources only:
//!
//! - AES-GCM: NIST SP 800-38D.
//! - HKDF-SHA256: RFC 5869.
//! - Argon2id: RFC 9106 (§4, second recommended parameter set).
//! - STREAM: Hoang, Reyhanitabar, Rogaway and Vizár, "Online Authenticated-Encryption and its
//!   Nonce-Reuse Misuse-Resistance", CRYPTO 2015.
//! - base64url without padding: RFC 4648 §5. NFC: Unicode UAX #15.
//!
//! The crate builds for `wasm32-unknown-unknown`, where the viewer uses it to decrypt. Only the
//! sender generates secrets, so the operating-system random source is used on native targets
//! only; on wasm the caller supplies random bytes.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod b64;
mod error;
pub mod header;
pub mod keys;
pub mod link;
pub mod manifest;
pub mod password;
pub mod stream;
pub mod strict_json;
pub mod wire;
pub mod workflow;

pub use error::Error;

/// Results in this crate.
pub type Result<T> = std::result::Result<T, Error>;

/// Fills a buffer with random bytes. Native code passes [`os_random`]; tests and the browser pass
/// their own source.
pub type RandomSource<'a> = &'a mut dyn FnMut(&mut [u8]) -> Result<()>;

/// The operating system's random source.
#[cfg(not(target_arch = "wasm32"))]
pub fn os_random(buf: &mut [u8]) -> Result<()> {
    getrandom::fill(buf).map_err(|_| Error::Random)
}
