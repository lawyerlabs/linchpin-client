//! Native firm setup: release verification and local prerequisite assessment.

#[cfg(all(feature = "production", feature = "windows-pilot"))]
compile_error!("production and windows-pilot are mutually exclusive trust modes");

#[cfg(all(feature = "synthetic-release", any(feature = "production", feature = "windows-pilot")))]
compile_error!("synthetic-release cannot be combined with another trust mode");

pub mod cutover;
pub mod deployment;
pub mod enrolment;
pub mod host;
pub(crate) mod locked;
pub mod payload;
pub mod prepare;
pub mod release;
pub mod release_state;
pub mod setup_wizard;
#[cfg(target_os = "linux")]
pub mod stack;
pub mod status_ui;
