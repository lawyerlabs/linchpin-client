//! LinchpinShare service (#138, step 3): ciphertext storage, device credentials, the sender API,
//! the public surface and the admin commands of `linchpin/contracts/firm-apps/workflows/share-v1.md`.
//! The wire types, proofs and part rules come from `linchpin-share-workflow`; this crate adds
//! storage, credentials, HTTP and the admin commands.
//!
//! For ordinary shares the service never sees a key, a fragment or a file name. It stores
//! ciphertext parts and the SHA-256 of each proof. The built-in verification uses only a fixed,
//! service-generated synthetic file and its ephemeral keys.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod admission;
pub mod base32;
mod blob;
pub mod cli;
pub mod clock;
pub mod config;
pub mod entitlement;
mod error;
pub mod http;
pub mod net;
pub mod plan_management;
pub mod sender_management;
pub mod staff_shares;
pub mod store;
pub mod verification;
pub mod viewer;

pub use error::ApiError;
