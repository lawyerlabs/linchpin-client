use super::PullError;
use std::{
    io::{self, Read},
    os::{fd::OwnedFd, unix::net::UnixStream},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const MAX_OUTPUT: usize = 1024 * 1024;
const PULL_TIMEOUT: Duration = Duration::from_secs(300);
const INSPECT_TIMEOUT: Duration = Duration::from_secs(15);

pub(super) fn docker(args: &[&str]) -> Result<Vec<u8>, PullError> {
    let timeout = if args.get(1) == Some(&"pull") { PULL_TIMEOUT } else { INSPECT_TIMEOUT };
    let mut command = Command::new("docker");
    command.args(args);
    capture(command, timeout)
}

// The nonblocking reader is owned by this call, not by a detached thread.
// Even when an inherited descriptor delays EOF, dropping the socket ends
// local capture. We only own and reap the direct CLI child; descendants and
// daemon-side work (including partial image caching) are not ours to undo.
pub(crate) fn capture(mut command: Command, timeout: Duration) -> Result<Vec<u8>, PullError> {
    let (mut reader, writer) = UnixStream::pair().map_err(|_| PullError)?;
    reader.set_nonblocking(true).map_err(|_| PullError)?;
    let stdout = OwnedFd::from(writer);
    // The owner-mail env (SMTP password) never reaches CLI children.
    command.env_remove(crate::prepare::mail_init::OWNER_MAIL_ENV);
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::from(stdout)).stderr(Stdio::null()).spawn().map_err(|_| PullError)?;
    drop(command);
    let start = Instant::now();
    let mut output = Vec::new();
    let mut chunk = [0; 8192];
    let mut eof = false;
    let result = loop {
        if start.elapsed() >= timeout {
            break Err(PullError);
        }
        if !eof {
            match reader.read(&mut chunk) {
                Ok(0) => eof = true,
                Ok(n) if n <= MAX_OUTPUT - output.len() => {
                    output.extend_from_slice(&chunk[..n]);
                    continue;
                }
                Ok(_) => break Err(PullError),
                Err(error) if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => (),
                Err(_) => break Err(PullError),
            }
        }
        match child.try_wait() {
            Ok(Some(status)) if !status.success() => break Err(PullError),
            Ok(Some(_)) if eof => break Ok(output),
            Err(_) => break Err(PullError),
            _ => (),
        }
        thread::sleep(Duration::from_millis(10));
    };
    drop(reader);
    if result.is_err() {
        let _ = child.kill();
    }
    let _ = child.wait();
    result
}
