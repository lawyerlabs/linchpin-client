//! LinchpinShare CLI and MCP host (#138, step 4c, spec §9.2–§9.4). The command line enrols a
//! device, creates and opens shares, and serves `share-cli mcp` for automation. Everything runs
//! on the bridge (`linchpin-share-client`); this crate adds no HTTP and no cryptography.
//!
//! Privacy: no error, log or listing ever contains the enrolment code, a token, a key or a
//! password. The link appears only in the one `Link:` line of a successful create.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod args;
pub mod cli;
#[cfg(feature = "mcp")]
pub mod mcp;
pub mod paths;
