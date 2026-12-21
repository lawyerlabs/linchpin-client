//! The staff share page's browser module: a `cdylib` that `/app/share` loads to encrypt files and
//! publish a share through linchpin-app's same-origin proxy. [`flow`] is the pure half (the publish
//! steps, the status texts and the transport trait) and is unit-tested natively; `dom` is the
//! browser half. Encryption, validation and the state machine come from
//! [`linchpin_share_workflow`]; none of them are reimplemented here.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

#[cfg(target_arch = "wasm32")]
mod dom;
pub mod flow;
pub mod qr;
pub mod sent;
