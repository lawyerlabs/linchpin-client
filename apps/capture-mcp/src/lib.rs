//! `capture-mcp`: read-only MCP over Capture transcripts. The binary checks the automation roots,
//! then admission, then opens the database and serves; this library holds each step.

#![forbid(unsafe_code)]

pub mod admission;
pub mod roots;
pub mod tools;
