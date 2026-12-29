//! The browser module of Convert (ADR 0020). The host changes the file to text; this module sends the file, shows
//! the text beside the original page, and makes the copy and the download. The pages are drawn here, from the file
//! that the person chose. Nothing goes to browser storage.
//!
//! [`result`] and [`problem`] are the pure half, with native tests. `dom` owns the page.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

#[cfg(target_arch = "wasm32")]
mod dom;
pub mod problem;
pub mod result;
