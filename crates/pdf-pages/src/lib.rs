//! Draws the pages of a PDF in the browser. The Sign and Convert modules use it, and the file never leaves the page.
//!
//! [`render`] is the pure half, with native tests. `worker` runs in a dedicated worker and owns the open document.
//! `client` is the page's side of that worker.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

#[cfg(target_arch = "wasm32")]
pub mod client;
pub mod render;
#[cfg(target_arch = "wasm32")]
pub mod worker;
