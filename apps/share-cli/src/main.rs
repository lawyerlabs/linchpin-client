//! `share-cli`: the LinchpinShare command line and MCP host (spec §9.2, §9.3). Thin: parse, then
//! run the command's behaviour from the library.

use linchpin_share_cli::args::{self, Command, USAGE};
use linchpin_share_cli::cli::{self, Io};
use std::process::ExitCode;

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let command = match args::parse(&arguments) {
        Ok(command) => command,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    if matches!(command, Command::Help) {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let credentials = match linchpin_share_cli::paths::credential_path() {
        Ok(path) => path,
        Err(message) => {
            eprintln!("share-cli: {message}");
            return ExitCode::from(1);
        }
    };
    if let Command::Mcp { read_root, write_root } = command {
        return run_mcp(&read_root, &write_root, credentials);
    }
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let stderr = std::io::stderr();
    let mut io = Io { stdin: &mut stdin.lock(), stdout: &mut stdout.lock(), stderr: &mut stderr.lock(), credentials };
    ExitCode::from(cli::run(command, &mut io) as u8)
}

#[cfg(feature = "mcp")]
fn run_mcp(read_root: &std::path::Path, write_root: &std::path::Path, credentials: std::path::PathBuf) -> ExitCode {
    match linchpin_share_cli::mcp::serve(read_root, write_root, credentials) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("share-cli mcp: {message}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(feature = "mcp"))]
fn run_mcp(_: &std::path::Path, _: &std::path::Path, _: std::path::PathBuf) -> ExitCode {
    eprintln!("MCP is deferred and is not available in this build.");
    ExitCode::FAILURE
}
