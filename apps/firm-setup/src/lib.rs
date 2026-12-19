//! Native firm setup: release verification and local prerequisite assessment.

#[cfg(all(feature = "production", feature = "windows-pilot"))]
compile_error!("production and windows-pilot are mutually exclusive trust modes");

pub mod cutover;
pub mod deployment;
pub mod enrolment;
pub mod host;
pub mod payload;
pub mod prepare;
pub mod release;
pub mod release_state;
pub mod setup_wizard;
pub mod status_ui;
