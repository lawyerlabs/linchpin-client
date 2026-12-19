//! Test-only client for the synthetic retained Go fixture, not a service backup.
use std::{
    io::{self, Read, Write},
    os::{fd::OwnedFd, unix::net::UnixStream},
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Evidence {
    attempt: [u8; 16],
    archive_sha256: [u8; 32],
}

impl Evidence {
    pub(super) fn identifiers(&self) -> (String, String) {
        use std::fmt::Write;
        let encode = |bytes: &[u8]| {
            let mut output = String::new();
            for byte in bytes {
                write!(&mut output, "{byte:02x}").expect("writing to a string cannot fail");
            }
            output
        };
        let attempt = encode(&self.attempt);
        let backup = format!("{}{}", attempt, encode(&self.archive_sha256));
        (attempt, backup)
    }
}

fn hex<const N: usize>(value: &[u8]) -> Option<[u8; N]> {
    if value.len() != N * 2 {
        return None;
    }
    let mut out = [0; N];
    for (slot, pair) in out.iter_mut().zip(value.as_chunks::<2>().0) {
        fn digit(b: u8) -> Option<u8> {
            match b {
                b'0'..=b'9' => Some(b - b'0'),
                b'a'..=b'f' => Some(b - b'a' + 10),
                _ => None,
            }
        }
        *slot = digit(pair[0])? * 16 + digit(pair[1])?;
    }
    Some(out)
}

// The longest exact line is `inspected `, a 32-byte hex string, a space,
// and a 64-byte hex string, excluding the terminating newline.
const MAX_LINE: usize = b"inspected ".len() + 32 + 1 + 64;

fn evidence(line: &[u8], operation: &[u8]) -> Option<Evidence> {
    let mut fields = line.split(|b| *b == b' ');
    if fields.next()? != operation {
        return None;
    }
    let attempt = hex(fields.next()?)?;
    let archive_sha256 = hex(fields.next()?)?;
    if fields.next().is_some() {
        return None;
    }
    Some(Evidence { attempt, archive_sha256 })
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid fixture response")
}
fn timeout() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, "fixture deadline exceeded")
}

pub(super) struct Wire(pub(super) UnixStream);
impl Wire {
    fn check_deadline(deadline: Instant) -> io::Result<()> {
        if Instant::now() >= deadline { Err(timeout()) } else { Ok(()) }
    }
    fn pause(deadline: Instant) -> io::Result<()> {
        Self::check_deadline(deadline)?;
        thread::sleep(Duration::from_millis(1).min(deadline.saturating_duration_since(Instant::now())));
        Ok(())
    }
    pub(super) fn exchange(&mut self, command: &[u8], deadline: Instant) -> io::Result<Vec<u8>> {
        // Reject already buffered unsolicited output. Operation tags below also
        // distinguish a delayed inspect reply from a genuine restore reply.
        let mut probe = [0; 1];
        match self.0.read(&mut probe) {
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
            _ => return Err(invalid()),
        }
        let mut remaining = command;
        while !remaining.is_empty() {
            Self::check_deadline(deadline)?;
            match self.0.write(remaining) {
                Ok(0) => return Err(invalid()),
                Ok(n) => remaining = &remaining[n..],
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => Self::pause(deadline)?,
                Err(e) => return Err(e),
            }
        }
        let mut line = Vec::new();
        loop {
            Self::check_deadline(deadline)?;
            let mut byte = [0; 1];
            match self.0.read(&mut byte) {
                Ok(0) => return Err(invalid()),
                Ok(_) if byte[0] == b'\n' => break,
                Ok(_) if line.len() < MAX_LINE => line.push(byte[0]),
                Ok(_) => return Err(invalid()),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => Self::pause(deadline)?,
                Err(e) => return Err(e),
            }
        }
        Self::check_deadline(deadline)?;
        Ok(line)
    }
}

/// Exec'ing a freshly written script races other threads' forks: the forked child
/// carries the script's inherited write descriptor until it execs, and exec fails
/// ETXTBSY while any write description is live. That window is transient and widens
/// under load, so retry briefly rather than fail fixture setup. `spawn` is
/// documented as unbounded by the caller's deadline, consistent with this retry.
fn spawn_child(executable: &Path, scratch: &tempfile::TempDir, socket: &UnixStream) -> io::Result<Child> {
    let mut attempts = 0;
    loop {
        let mut command = Command::new(executable);
        command
            .arg("-test.run=^TestFixtureChild$")
            .env_clear()
            .env("LINCHPIN_FIXTURE_CHILD", "1")
            .env("TMPDIR", scratch.path())
            .stdin(Stdio::from(OwnedFd::from(socket.try_clone()?)))
            .stdout(Stdio::from(OwnedFd::from(socket.try_clone()?)))
            .stderr(Stdio::null());
        match command.spawn() {
            Err(error) if error.kind() == io::ErrorKind::ExecutableFileBusy && attempts < 100 => {
                attempts += 1;
                thread::sleep(Duration::from_millis(1));
            }
            result => return result,
        }
    }
}

/// Owns exactly one child. `executable` must be supplied by trusted fixture setup,
/// never by a user or a wire message. Wire exchanges and normal exit observation
/// share the caller's deadline. OS spawn and forced child reaping are not hard
/// deadline bounded. Forced termination can bypass child cleanup, so the parent
/// owns a private temporary root and drops it after reaping the child.
pub(super) struct Fixture {
    child: Child,
    wire: Wire,
    inspected: Option<Evidence>,
    #[cfg(feature = "compose-rehearsal")]
    confirmed: bool,
    finished: bool,
    _scratch: tempfile::TempDir,
}
impl Fixture {
    pub(super) fn start(executable: &Path) -> io::Result<Self> {
        if !executable.is_absolute() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "fixture executable must have a trusted absolute path"));
        }
        let scratch = tempfile::tempdir()?;
        let (parent, child_socket) = UnixStream::pair()?;
        parent.set_nonblocking(true)?;
        let child = spawn_child(executable, &scratch, &child_socket)?;
        Ok(Self {
            child,
            wire: Wire(parent),
            inspected: None,
            #[cfg(feature = "compose-rehearsal")]
            confirmed: false,
            finished: false,
            _scratch: scratch,
        })
    }
    pub(super) fn inspect(&mut self, deadline: Instant) -> io::Result<Evidence> {
        if self.finished || self.inspected.is_some() {
            self.finished = true;
            return Err(invalid());
        }
        self.finished = true;
        let result = evidence(&self.wire.exchange(b"inspect\n", deadline)?, b"inspected").ok_or_else(invalid)?;
        self.inspected = Some(result.clone());
        self.finished = false;
        Ok(result)
    }
    #[cfg(feature = "compose-rehearsal")]
    pub(super) fn is_running(&mut self) -> bool {
        !self.finished && self.inspected.is_some() && matches!(self.child.try_wait(), Ok(None))
    }
    #[cfg(feature = "compose-rehearsal")]
    pub(super) fn confirm_retained(&mut self, deadline: Instant) -> io::Result<Evidence> {
        if self.finished || self.confirmed {
            self.finished = true;
            return Err(invalid());
        }
        self.finished = true;
        let expected = self.inspected.as_ref().ok_or_else(invalid)?;
        let current = evidence(&self.wire.exchange(b"confirm\n", deadline)?, b"retained").ok_or_else(invalid)?;
        if &current != expected {
            return Err(invalid());
        }
        self.confirmed = true;
        self.finished = false;
        Ok(current)
    }
    #[cfg(feature = "compose-rehearsal")]
    pub(super) fn expire(&mut self) -> io::Result<()> {
        self.child.kill()?;
        self.child.wait()?;
        Ok(())
    }
    pub(super) fn restore(&mut self, deadline: Instant) -> io::Result<Evidence> {
        if self.finished {
            return Err(invalid());
        }
        self.finished = true;
        let expected = self.inspected.take().ok_or_else(invalid)?;
        let result = evidence(&self.wire.exchange(b"restore\n", deadline)?, b"restored").ok_or_else(invalid)?;
        if result != expected {
            return Err(invalid());
        }
        if self.wire.exchange(b"close\n", deadline)? != b"closed" {
            return Err(invalid());
        }
        // A clean exit and EOF reject extra or delayed output after the close reply.
        loop {
            Wire::check_deadline(deadline)?;
            let mut byte = [0; 1];
            match self.wire.0.read(&mut byte) {
                Ok(0) => break,
                Ok(_) => return Err(invalid()),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => Wire::pause(deadline)?,
                Err(e) => return Err(e),
            }
        }
        loop {
            Wire::check_deadline(deadline)?;
            if let Some(status) = self.child.try_wait()? {
                return if status.success() { Ok(result) } else { Err(invalid()) };
            }
            Wire::pause(deadline)?;
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.wire.0.shutdown(std::net::Shutdown::Both);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests;
