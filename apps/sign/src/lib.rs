//! Linchpin Sign: local preparation/preview and opt-in native development submission.
//!
//! `preparation` holds the local draft model. `submission` is an explicit loopback-only
//! development client. Only a confirmed development Send uploads. The native account panel
//! signs staff in through shared Auth. Sign-in grants no permission to send a real request.
//! `preview` is the read-only PDF page renderer; it is native-only (not compiled on wasm32).

pub mod geometry;
pub mod package;
pub mod preparation;
/// Explicit development-only submission and read-only recovery. Native only.
#[cfg(not(target_arch = "wasm32"))]
pub mod submission;
pub mod ui;

/// Linchpin presentation tokens and native host styling.
pub mod theme;

/// Read-only PDF preview module: worker, cache, pane. Native only.
#[cfg(not(target_arch = "wasm32"))]
pub mod preview;
