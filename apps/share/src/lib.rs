//! LinchpinShare native sender: local composition, registered commands and Unified workspace.
//! IO, hashing and encryption run on one bounded worker over the shared client bridge.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod commands;
pub mod composition;
pub mod ui;
