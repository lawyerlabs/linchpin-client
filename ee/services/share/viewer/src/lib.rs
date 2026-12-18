//! The recipient viewer (spec §10.2): a `cdylib` that the share service's page loads to decrypt
//! a message in the browser. [`flow`] is the pure half — the status texts, the HTTP body
//! decoding and the small helpers the unit tests cover; `dom` is the browser half (spec §10.3).
//! All cryptography, parsing, validation and the file-name sanitiser come from
//! [`linchpin_share_workflow`]; none of them are reimplemented here.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

#[cfg(target_arch = "wasm32")]
mod dom;
pub mod flow;
