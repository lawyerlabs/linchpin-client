//! Developer CLI for the synthetic-only spike. Accepts exactly one
//! literal loopback `SocketAddr` argument (no DNS, no other input) and
//! prints only counts and byte offsets -- never model or fixture text.

#![forbid(unsafe_code)]

use std::net::SocketAddr;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let Some(raw) = args.next() else {
        eprintln!("usage: spike <loopback SocketAddr>");
        return ExitCode::from(2);
    };
    if args.next().is_some() {
        eprintln!("usage: spike <loopback SocketAddr>");
        return ExitCode::from(2);
    }
    let Ok(raw) = raw.into_string() else {
        eprintln!("address must be a literal SocketAddr");
        return ExitCode::from(2);
    };
    let Ok(addr) = raw.parse::<SocketAddr>() else {
        eprintln!("address must be a literal SocketAddr");
        return ExitCode::from(2);
    };
    if !addr.ip().is_loopback() {
        eprintln!("refusing non-loopback address");
        return ExitCode::from(2);
    }
    let started = std::time::Instant::now();
    match linchpin_graph_eval::spike::extract_synthetic(addr) {
        Ok(result) => {
            println!(
                "pending={} unknown={} abstained={} elapsed_ms={}",
                result.pending.len(),
                result.unknown.len(),
                result.abstained.len(),
                started.elapsed().as_millis()
            );
            for candidate in &result.pending {
                println!("pending_span={}..{}", candidate.span.0, candidate.span.1);
            }
            for candidate in &result.unknown {
                println!("unknown_span={}..{}", candidate.span.0, candidate.span.1);
            }
            ExitCode::SUCCESS
        }
        Err(_) => {
            eprintln!("extraction failed");
            ExitCode::from(1)
        }
    }
}
