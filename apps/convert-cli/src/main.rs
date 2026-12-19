//! Process entry point. Argument handling and conversion live in the library
//! so tests exercise them without the process environment or real streams.

use linchpin_convert_cli::Io;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    let stdout = std::io::stdout();
    let stderr = std::io::stderr();
    let mut io = Io { stdout: &mut stdout.lock(), stderr: &mut stderr.lock() };

    match linchpin_convert_cli::parse(&args) {
        Ok(command) => ExitCode::from(linchpin_convert_cli::run(command, &mut io) as u8),
        Err(message) => {
            let _ = writeln!(io.stderr, "{message}");
            let _ = writeln!(io.stderr, "\n{}", linchpin_convert_cli::USAGE);
            ExitCode::from(2)
        }
    }
}
