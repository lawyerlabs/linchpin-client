//! `capture-mcp`: roots, then admission, then the database, then the protocol. Any refusal exits
//! before standard input is read. Standard output carries MCP messages only; the access event is
//! one JSON line on standard error (ADR 0010 has not chosen a durable event store).

#![forbid(unsafe_code)]

use capture_mcp::{admission, roots::Roots, tools};
use linchpin_mcp_access::Decision;
use std::path::Path;
use std::process::ExitCode;

fn run() -> Result<(), String> {
    let roots = Roots::from_args(std::env::args_os().skip(1))?;
    let (verdict, event) = admission::admit(&admission::Request::unverified(), chrono::Utc::now());
    eprintln!("{event}");
    if verdict.decision != Decision::Allowed {
        return Err(format!("admission {}: {}", verdict.decision.as_str(), verdict.reason.0));
    }
    let path = std::env::var_os("CAPTURE_DB").ok_or("CAPTURE_DB is required (no default database path)")?;
    let database = roots.open_database(Path::new(&path))?;
    tools::serve(database, std::io::stdin().lock(), std::io::stdout().lock()).map_err(|e| format!("the MCP session failed: {e}"))
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("capture-mcp: {message}");
            ExitCode::FAILURE
        }
    }
}
