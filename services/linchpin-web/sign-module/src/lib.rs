//! The staff Sign page's browser module (#278, ADR 0017). It rasterizes chosen PDF pages with
//! `craft-pdf` in a dedicated worker; PDF bytes never leave the page. [`render`] is the pure,
//! natively tested half; `dom` owns page UI and `worker` owns parsed-document caching.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

#[cfg(target_arch = "wasm32")]
mod dom;
pub mod flow;
pub mod package;
pub mod placement;
pub mod recipient;
pub mod render;
#[cfg(target_arch = "wasm32")]
mod worker;
