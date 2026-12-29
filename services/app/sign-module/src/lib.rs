//! The staff Sign page's browser module (#278, ADR 0017). It rasterizes chosen PDF pages with
//! a dedicated worker; PDF bytes never leave the page. `linchpin-pdf-pages`
//! draws them; `dom` owns the page UI and the other modules are pure, with native tests.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

#[cfg(target_arch = "wasm32")]
mod dom;
pub mod flow;
pub mod package;
pub mod placement;
pub mod recipient;
