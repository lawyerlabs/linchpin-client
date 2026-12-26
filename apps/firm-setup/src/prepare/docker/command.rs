use super::PullError;
use std::{
    fs::File,
    io::{self, Read},
    os::{
        fd::OwnedFd,
        unix::{net::UnixStream, process::CommandExt},
    },
    process::{Child, Command, Stdio},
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
    command.stdin(Stdio::null());
    let (result, reader, mut child) = run(command, timeout)?;
    drop(reader);
    if result.is_err() {
        let _ = child.kill();
    }
    let _ = child.wait();
    result
}

/// The command failed.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Failed {
    /// Each process of the command has ended. If not, it can still make changes.
    pub(crate) ended: bool,
}

/// `capture` for a command that changes the services. The command and each process that it starts
/// hold `fence`, an open lock file, as their input. Thus the lock stays if only the caller is
/// killed. After a failure, this function kills the processes and waits until they have ended.
pub(crate) fn capture_fenced(mut command: Command, timeout: Duration, fence: File, end: Duration) -> Result<Vec<u8>, Failed> {
    command.stdin(fence).process_group(0);
    let (result, mut reader, mut child) = run(command, timeout).map_err(|_| Failed { ended: true })?;
    result.map_err(|_| {
        // The child is not reaped yet, so its number cannot belong to another process group.
        let group = format!("-{}", child.id());
        let _ = Command::new("/bin/sh").args(["-c", "kill -s KILL -- \"$1\"", "sh", &group]).stdin(Stdio::null()).stderr(Stdio::null()).status();
        let _ = child.kill();
        let _ = child.wait();
        // Each process also has the output. The end of the output shows that all of them are gone.
        let start = Instant::now();
        let mut chunk = [0; 8192];
        while start.elapsed() < end {
            match reader.read(&mut chunk) {
                Ok(0) => return Failed { ended: true },
                Ok(_) => (),
                Err(_) => thread::sleep(Duration::from_millis(10)),
            }
        }
        Failed { ended: false }
    })
}

type Run = (Result<Vec<u8>, PullError>, UnixStream, Child);

fn run(mut command: Command, timeout: Duration) -> Result<Run, PullError> {
    let (mut reader, writer) = UnixStream::pair().map_err(|_| PullError)?;
    reader.set_nonblocking(true).map_err(|_| PullError)?;
    let stdout = OwnedFd::from(writer);
    // The owner-mail env (SMTP password) never reaches CLI children.
    command.env_remove(crate::prepare::mail_init::OWNER_MAIL_ENV);
    let mut child = command.stdout(Stdio::from(stdout)).stderr(Stdio::null()).spawn().map_err(|_| PullError)?;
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
    Ok((result, reader, child))
}
