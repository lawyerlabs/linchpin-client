//! Developer CLI: compile-time synthetic corpus and a literal loopback endpoint.
//! Exit 0 means processing completed only; it does not imply any metric
//! passed or that a matter was scored (check `date_accuracy` per matter).
#![forbid(unsafe_code)]

use std::net::SocketAddr;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let Some(raw) = args.next().and_then(|s| s.into_string().ok()) else {
        eprintln!("usage: corpus-spike <loopback SocketAddr>");
        return ExitCode::from(2);
    };
    if args.next().is_some() {
        eprintln!("usage: corpus-spike <loopback SocketAddr>");
        return ExitCode::from(2);
    }
    let Ok(addr) = raw.parse::<SocketAddr>() else {
        eprintln!("address must be a literal SocketAddr");
        return ExitCode::from(2);
    };
    if !addr.ip().is_loopback() {
        eprintln!("refusing non-loopback address");
        return ExitCode::from(2);
    }
    match linchpin_graph_eval::corpus_spike::run_corpus(addr) {
        Ok(result) => {
            let complete = result.complete();
            match serde_json::to_string_pretty(&result) {
                Ok(json) => println!("{json}"),
                Err(_) => {
                    eprintln!("report serialization failed");
                    return ExitCode::from(1);
                }
            }
            if complete { ExitCode::SUCCESS } else { ExitCode::from(1) }
        }
        Err(_) => {
            eprintln!("synthetic corpus run failed");
            ExitCode::from(1)
        }
    }
}
