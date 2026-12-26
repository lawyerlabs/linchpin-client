//! Mail transports behind one seam, [`MailTransport`]. Configuration chooses
//! one through [`MailDelivery`]: the operator's local sendmail-compatible
//! executable (plan D7), or SMTP submission ([`smtp`], #375). No message,
//! recipient, login code, link or server reply is ever written to a log by
//! this crate. Login codes are transient: they exist in the returned challenge
//! and in the composed message only, never in storage.
//!
//! **Sendmail executable**: run directly — argv, no shell — with the message
//! on its standard input. There is no sender setting: the sender identity is
//! whatever the operator's sendmail configuration produces, and the service
//! adds no `From` header of its own. The child's standard output and error are
//! discarded, never logged.
//!
//! **SMTP**: the configured `from` address is the envelope sender and is
//! added as the `From` header when a message has none. The password is read
//! from `password_file` at start-up and never appears in configuration,
//! `Debug`, errors or logs. See [`smtp`] for the TLS and result rules.
//!
//! **Operator executable contract**: the configured executable must behave as a
//! synchronous sendmail-compatible submission agent — it must return only after
//! the message has been accepted or rejected by the local MTA, must not
//! background delivery or other descendants, and must not move itself or any
//! child out of its process group (via `setsid`, `nohup`, or equivalent). The
//! invocation spawns the executable in its own process group; a best-effort
//! group kill is sent when the deadline expires or when the direct child exits
//! (including with status zero), to clean up in-group descendants. The exit is
//! observed without reaping, so the group id stays reserved until the kill. MTA-managed delivery after acceptance
//! is naturally outside the invocation and not affected by the kill. An
//! executable that backgrounds descendants or escapes the group breaks the
//! contract; this module cannot reliably clean up after such a tool and does
//! not claim to do so.

use std::fmt;
use std::time::Duration;

// The sendmail-executable transport is unix-only: it spawns the child in its
// own process group and reaps it without racing a recycled pgid. The SMTP
// transport and the message/recipient policy are cross-platform.
#[cfg(unix)]
use std::io::Write;
#[cfg(unix)]
use std::os::unix::process::CommandExt as _;
#[cfg(unix)]
use std::path::PathBuf;
#[cfg(unix)]
use std::process::{Child, Command, Stdio};
#[cfg(unix)]
use std::sync::mpsc;
#[cfg(unix)]
use std::time::Instant;

mod private_file;
mod setting;
pub mod smtp;
pub use private_file::read_private;
#[cfg(unix)]
pub use setting::MailChange;
pub use setting::{FirmMail, MailSetting, MailSource, OffWord};
pub use smtp::{SmtpConfig, SmtpTls};

/// Delivery failure. `Display` is a fixed phrase that never quotes a
/// recipient, a message, or subprocess output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MailError {
    /// Not accepted: the message was refused before spawn, the executable
    /// could not be run, the stdin write failed, or it exited unsuccessfully.
    /// The MTA did not accept the message.
    Failed,
    /// Uncertain: the executable did not finish by the deadline and its group
    /// was killed. The MTA may already have accepted the message. Callers must
    /// not redispatch automatically; an operator reconciles the send.
    Timeout,
}

impl fmt::Display for MailError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Failed => write!(f, "mail delivery failed"),
            Self::Timeout => write!(f, "mail delivery timed out"),
        }
    }
}

impl std::error::Error for MailError {}

/// The maximum deadline for [`SendmailTransport::new`] (the Auth transport).
/// A recorded decision, not configuration.
pub const SENDMAIL_TIMEOUT: Duration = Duration::from_secs(10);

/// The maximum deadline for [`SendmailTransport::with_limits`], the explicit
/// large-message constructor used by Sign. A recorded decision, not
/// configuration.
pub const SIGN_MAIL_TIMEOUT: Duration = Duration::from_secs(30);

/// Largest message [`SendmailTransport::new`] accepts. Larger messages need
/// [`SendmailTransport::with_limits`]. The deadline is checked between polls,
/// so it is a soft bound: it starts before spawn but cannot interrupt the OS
/// spawn call itself or a child in uninterruptible sleep, and the group kill
/// does not reach descendants that left the group (`setsid`).
const MAX_MESSAGE_BYTES: usize = 4096;

/// Upper cap for a caller-chosen message size: the final encoded message,
/// headers included. A 10 MiB PDF is about 13.4 MiB once base64 encoded, so
/// 16 MiB leaves room for headers and text.
pub const MAX_LARGE_MESSAGE_BYTES: usize = 16 * 1024 * 1024;

/// Poll granularity while waiting for the child to finish.
const POLL: Duration = Duration::from_millis(25);

/// The delivery seam. The notice worker takes one of these; tests use
/// [`FakeSink`] or their own implementation, and the real executable is
/// exercised only against a stub fixture. Implementations must bound their own
/// runtime and must not log the message.
pub trait MailTransport: Send + Sync {
    /// Delivers one message to one validated recipient.
    fn deliver(&self, recipient: &str, message: &str) -> Result<(), MailError>;

    /// Whether a message can be submitted now. Only [`FirmMail`] can be off.
    fn is_on(&self) -> bool {
        true
    }
}

/// The real transport: the operator-configured sendmail-compatible executable.
/// The invocation is fixed — argv is exactly the executable path and the
/// recipient, the message is the child's stdin — so neither the message nor
/// its recipient is ever interpreted by a shell.
#[cfg(unix)]
pub struct SendmailTransport {
    executable: PathBuf,
    timeout: Duration,
    max_bytes: usize,
}

#[cfg(unix)]
impl SendmailTransport {
    /// Builds the transport for `email_delivery.executable`. The path is used
    /// verbatim as argv[0]; configuration validation already required an
    /// absolute operator-owned path (that file's ownership and contents are
    /// the operator's responsibility; the service only requires the path to be
    /// absolute). The timeout is normally [`SENDMAIL_TIMEOUT`]; tests inject a
    /// shorter one, and a longer request is capped to it.
    pub fn new(executable: &str, timeout: Duration) -> Self {
        Self { executable: PathBuf::from(executable), timeout: timeout.min(SENDMAIL_TIMEOUT), max_bytes: MAX_MESSAGE_BYTES }
    }

    /// Like [`new`](Self::new) for a larger message, such as a signed PDF. The
    /// timeout is capped to [`SIGN_MAIL_TIMEOUT`] and the size to
    /// [`MAX_LARGE_MESSAGE_BYTES`]. The message is written from a helper thread
    /// while the deadline runs, so a child that reads slowly cannot hold the call
    /// past the timeout.
    pub fn with_limits(executable: &str, timeout: Duration, max_bytes: usize) -> Self {
        Self { executable: PathBuf::from(executable), timeout: timeout.min(SIGN_MAIL_TIMEOUT), max_bytes: max_bytes.min(MAX_LARGE_MESSAGE_BYTES) }
    }
}

#[cfg(unix)]
impl MailTransport for SendmailTransport {
    fn deliver(&self, to: &str, message: &str) -> Result<(), MailError> {
        self.deliver_with(to, message, write_message)
    }
}

#[cfg(unix)]
impl SendmailTransport {
    /// The delivery body, with the stdin write injected so a write failure on a
    /// child that still exits zero is testable without a pipe race.
    fn deliver_with(
        &self,
        to: &str,
        message: &str,
        write: impl FnOnce(&mut std::process::ChildStdin, &str) -> std::io::Result<()> + Send + 'static,
    ) -> Result<(), MailError> {
        let arg = recipient(to)?;
        if message.len() > self.max_bytes {
            return Err(MailError::Failed);
        }
        // The deadline starts before spawn so setup time counts against the
        // bound, not just the child's own run time.
        let deadline = Instant::now() + self.timeout;
        let mut child = Command::new(&self.executable)
            .arg(&arg)
            .stdin(Stdio::piped())
            // Subprocess output is discarded, never read or logged (plan D7).
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            // Place the child in its own process group so the kill-on-timeout
            // reaches all descendants, not only the direct child.
            .process_group(0)
            .spawn()
            .map_err(|_| MailError::Failed)?;
        let Some(stdin) = child.stdin.take() else {
            abort(&mut child);
            return Err(MailError::Failed);
        };
        // The writer runs beside the wait loop. A child that stops reading
        // blocks only this thread; the wait loop's kill closes the pipe and
        // releases it. The result travels back on a channel so the caller
        // never joins a thread that a surviving descendant may hold open.
        let (sent, result) = mpsc::channel();
        let owned = message.to_owned();
        let writer = std::thread::Builder::new().spawn(move || {
            let mut stdin = stdin;
            let _ = sent.send(write(&mut stdin, &owned));
        });
        if writer.is_err() {
            abort(&mut child);
            return Err(MailError::Failed);
        }
        wait_for_exit(&mut child, deadline)?;
        // The child exited with success. A write that failed is a failed
        // delivery. A write still unfinished at the deadline is uncertain: the
        // MTA may have taken the message, so it is a timeout, not a failure.
        match result.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(Ok(())) if Instant::now() < deadline => Ok(()),
            Ok(Ok(())) | Err(mpsc::RecvTimeoutError::Timeout) => Err(MailError::Timeout),
            Ok(Err(_)) | Err(mpsc::RecvTimeoutError::Disconnected) => Err(MailError::Failed),
        }
    }
}

/// Waits for the direct child to exit, without reaping, then kills its group
/// and reaps it. Returns `Ok` only when the child exited with status zero. On
/// deadline or wait error the group is killed and the child reaped first.
#[cfg(unix)]
fn wait_for_exit(child: &mut Child, deadline: Instant) -> Result<(), MailError> {
    // Observe the child's exit WITHOUT reaping it (`NOWAIT`). An unreaped
    // zombie keeps its pid, and so the process-group id, reserved: the group
    // kill below can only reach our own group, never a recycled id.
    let pid = rustix::process::Pid::from_child(child);
    let options = rustix::process::WaitIdOptions::EXITED | rustix::process::WaitIdOptions::NOHANG | rustix::process::WaitIdOptions::NOWAIT;
    loop {
        match rustix::process::waitid(rustix::process::WaitId::Pid(pid), options) {
            Ok(Some(_)) => {
                // The direct child is done. Best-effort: kill any member left
                // in its group (a backgrounded descendant), then reap and judge
                // by the child's own exit status.
                kill_group(pid);
                return match child.wait() {
                    Ok(status) if status.success() && Instant::now() < deadline => Ok(()),
                    // Success seen only after the deadline is uncertain, not accepted.
                    Ok(status) if status.success() => Err(MailError::Timeout),
                    _ => Err(MailError::Failed),
                };
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    // Deadline: kill the whole group, then reap.
                    abort(child);
                    return Err(MailError::Timeout);
                }
                std::thread::sleep(POLL);
            }
            Err(_) => {
                abort(child);
                return Err(MailError::Failed);
            }
        }
    }
}

/// The configured mail delivery: `{ "executable": "/abs/path" }` or
/// `{ "smtp": { ... } }`. One shape for the shared `mail_file`, Auth
/// `email_delivery` and Sign `sign.mail`.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MailDelivery {
    /// Absolute path to a synchronous sendmail-compatible executable.
    Executable(String),
    /// SMTP submission; see [`SmtpConfig`].
    Smtp(SmtpConfig),
}

/// A mail delivery setting that cannot be used. `Display` is a fixed phrase
/// that never quotes the setting, the password or its path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MailConfigError {
    RelativeExecutable,
    Host,
    Port,
    PlainNotLoopback,
    From,
    Credentials,
    RelativePasswordFile,
    PasswordFile,
    Tls,
    RelativeSettingFile,
    SettingFile,
    /// The sendmail-executable transport drives a child process group, which is
    /// unix-only; on Windows only the SMTP transport is available.
    ExecutableUnsupported,
}

impl MailConfigError {
    /// The fixed reason phrase, for callers whose errors carry `&'static str`.
    pub fn reason(self) -> &'static str {
        match self {
            Self::RelativeExecutable => "mail executable must be an absolute path",
            Self::Host => "mail smtp.host must be a DNS name or IP address",
            Self::Port => "mail smtp.port must not be zero",
            Self::PlainNotLoopback => "mail smtp.tls \"plain\" is allowed only to a loopback host",
            Self::From => "mail smtp.from must be a plain address",
            Self::Credentials => "mail smtp.username and smtp.password_file must be set together",
            Self::RelativePasswordFile => "mail smtp.password_file must be an absolute path",
            Self::PasswordFile => "mail smtp.password_file is missing, unreadable, empty or not private to the service user",
            Self::Tls => "mail TLS client could not be built",
            Self::RelativeSettingFile => "mail_file must be an absolute path",
            Self::SettingFile => "mail_file is missing, unreadable, not private to the service user or not a mail setting",
            Self::ExecutableUnsupported => "sendmail executable transport is unavailable on this platform",
        }
    }
}

impl fmt::Display for MailConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.reason())
    }
}

impl std::error::Error for MailConfigError {}

impl MailDelivery {
    /// Checks the setting without reading any file.
    pub fn validate(&self) -> Result<(), MailConfigError> {
        match self {
            Self::Executable(path) if std::path::Path::new(path).is_absolute() => Ok(()),
            Self::Executable(_) => Err(MailConfigError::RelativeExecutable),
            Self::Smtp(smtp) => smtp.validate(),
        }
    }

    /// The Auth transport: deadline capped to [`SENDMAIL_TIMEOUT`], small
    /// messages only. Reads the SMTP password file now.
    pub fn transport(&self, timeout: Duration) -> Result<Box<dyn MailTransport>, MailConfigError> {
        self.build(timeout.min(SENDMAIL_TIMEOUT), MAX_MESSAGE_BYTES)
    }

    /// Checks that the SMTP password, if there is one, can be read now.
    fn check_password(&self) -> Result<(), MailConfigError> {
        match self {
            Self::Smtp(smtp) => smtp.check_password(),
            Self::Executable(_) => Ok(()),
        }
    }

    fn build(&self, timeout: Duration, max_bytes: usize) -> Result<Box<dyn MailTransport>, MailConfigError> {
        self.validate()?;
        match self {
            #[cfg(unix)]
            Self::Executable(path) => Ok(Box::new(SendmailTransport { executable: PathBuf::from(path), timeout, max_bytes })),
            #[cfg(not(unix))]
            Self::Executable(_) => Err(MailConfigError::ExecutableUnsupported),
            Self::Smtp(smtp) => Ok(Box::new(smtp::SmtpTransport::new(smtp, timeout, max_bytes)?)),
        }
    }
}

/// Kills the child's process group and reaps the direct child. Callers use it
/// only while the child is unreaped, so the group id cannot have been recycled.
#[cfg(unix)]
fn abort(child: &mut Child) {
    kill_group(rustix::process::Pid::from_child(child));
    let _ = child.wait();
}

/// Writes the whole message. Separate from `deliver` so a write failure that a
/// real pipe cannot reproduce deterministically is testable with a failing
/// writer.
#[cfg(unix)]
fn write_message(pipe: &mut impl Write, message: &str) -> std::io::Result<()> {
    pipe.write_all(message.as_bytes())
}

/// Sends SIGKILL to the process group the child created with
/// `process_group(0)` (pgid == its pid). Callers invoke it only while the child
/// is still unreaped, so the id cannot have been recycled. Best effort: the
/// result is ignored because the group may already be empty. It does not reach
/// a descendant that left the group (`setsid`), and a process in
/// uninterruptible sleep dies only when the kernel releases it.
#[cfg(unix)]
fn kill_group(pid: rustix::process::Pid) {
    let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    struct BrokenPipe;
    #[cfg(unix)]
    impl Write for BrokenPipe {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[cfg(unix)]
    #[test]
    fn write_failure_fails_delivery_even_when_the_child_exits_zero() {
        // `/bin/true` ignores its argument and stdin and exits 0, so only the
        // injected write failure can make this delivery fail.
        let transport = SendmailTransport::new("/bin/true", SENDMAIL_TIMEOUT);
        let ok = transport.deliver_with("ada@example.invalid", "x", |_, _| Ok(()));
        assert_eq!(ok, Ok(()));
        let failed = transport.deliver_with("ada@example.invalid", "x", |_, _| Err(std::io::ErrorKind::BrokenPipe.into()));
        assert_eq!(failed, Err(MailError::Failed));
    }

    #[cfg(unix)]
    #[test]
    fn unfinished_write_after_successful_exit_is_a_timeout_not_a_failure() {
        // The child exits 0 at once, but the injected writer does not finish
        // before the deadline: the outcome is uncertain, so Timeout, not Failed.
        let transport = SendmailTransport::new("/bin/true", Duration::from_millis(200));
        let slow = transport.deliver_with("ada@example.invalid", "x", |_, _| {
            std::thread::sleep(Duration::from_secs(2));
            Ok(())
        });
        assert_eq!(slow, Err(MailError::Timeout));
    }

    #[cfg(unix)]
    #[test]
    fn success_observed_after_deadline_is_never_ok() {
        // `/bin/true` exits 0, but the deadline is already past when the exit
        // is observed: the delivery must not be reported as accepted.
        let transport = SendmailTransport { executable: "/bin/true".into(), timeout: Duration::ZERO, max_bytes: MAX_MESSAGE_BYTES };
        let result = transport.deliver_with("ada@example.invalid", "x", |_, _| Ok(()));
        assert_eq!(result, Err(MailError::Timeout));
    }

    #[cfg(unix)]
    #[test]
    fn default_constructor_cannot_reach_the_sign_deadline() {
        // `new` is the Auth transport: even a request for 30s is capped to 10s.
        let auth = SendmailTransport::new("/bin/true", SIGN_MAIL_TIMEOUT);
        assert_eq!(auth.timeout, SENDMAIL_TIMEOUT);
        assert!(auth.timeout < SIGN_MAIL_TIMEOUT);
        // The explicit large-message constructor keeps the 30s cap for Sign.
        let sign = SendmailTransport::with_limits("/bin/true", SIGN_MAIL_TIMEOUT, MAX_LARGE_MESSAGE_BYTES);
        assert_eq!(sign.timeout, SIGN_MAIL_TIMEOUT);
    }

    #[test]
    fn compose_preflight_rejects_the_size_cap_exactly() {
        // Encoded length grows with data size, so the largest accepted size is
        // found by bisection. At that size the final message is at or under the
        // cap; one more byte of data is refused before any encoding.
        let compose_len = |n: usize| {
            let data = vec![0u8; n];
            Multipart {
                to: "ada@example.invalid",
                subject: "s",
                text: "t",
                attachment: Attachment { filename: "a.pdf", content_type: "application/pdf", data: &data },
            }
            .compose()
            .map(|m| m.len())
        };
        let (mut lo, mut hi) = (0usize, MAX_LARGE_MESSAGE_BYTES);
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if compose_len(mid).is_ok() { lo = mid } else { hi = mid - 1 }
        }
        let fits = compose_len(lo).unwrap();
        assert!(fits <= MAX_LARGE_MESSAGE_BYTES);
        assert_eq!(compose_len(lo + 1), Err(MailError::Failed));
    }

    #[cfg(unix)]
    #[test]
    fn write_failure_is_an_error() {
        assert!(write_message(&mut BrokenPipe, "hi").is_err());
        let mut sink = Vec::new();
        write_message(&mut sink, "hi").unwrap();
        assert_eq!(sink, b"hi");
    }
}

/// Longest address the normalizer accepts, in bytes (RFC 5321 path limit).
const MAX_EMAIL_BYTES: usize = 254;

/// Normalizes an address: trimmed, ASCII, lowercase, no control or whitespace,
/// at most [`MAX_EMAIL_BYTES`] bytes, one `@` with nonempty parts.
fn normalize_email(raw: &str) -> Result<String, MailError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.is_ascii() {
        return Err(MailError::Failed);
    }
    let normalized = trimmed.to_ascii_lowercase();
    if normalized.len() > MAX_EMAIL_BYTES || normalized.chars().any(|c| c.is_ascii_control() || c.is_whitespace()) {
        return Err(MailError::Failed);
    }
    let Some((local, domain)) = normalized.split_once('@') else {
        return Err(MailError::Failed);
    };
    if local.is_empty() || domain.is_empty() || domain.contains('@') {
        return Err(MailError::Failed);
    }
    Ok(normalized)
}

/// Re-validates an address at the delivery trust boundary, before it may reach
/// argv or a message header line. This is a conservative single-mailbox policy
/// local to the mail boundary: a plain `local@domain` only. The local part is ASCII letters, digits and `._+-`,
/// without a leading `-` (option injection) or leading, trailing or doubled
/// dots. The domain is dot-separated labels of letters, digits and inner `-`.
/// Everything else is refused: lists (`,`), groups (`;` `:`), comments, angle
/// forms, quotes, and `%`/`!` routing. Addresses outside this subset fail
/// delivery rather than being passed on.
pub fn recipient(raw: &str) -> Result<String, MailError> {
    let normalized = normalize_email(raw)?;
    let Some((local, domain)) = normalized.split_once('@') else {
        return Err(MailError::Failed);
    };
    let local_ok = local.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'+' | b'-'))
        && !local.starts_with(['-', '.'])
        && !local.ends_with('.')
        && !local.contains("..");
    let domain_ok = domain.split('.').all(|label| {
        (1..=63).contains(&label.len())
            && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && !label.starts_with('-')
            && !label.ends_with('-')
    });
    if local_ok && domain_ok { Ok(normalized) } else { Err(MailError::Failed) }
}

/// Fixed MIME boundary. Composition refuses a text body that contains it, so a
/// body can never close the multipart early.
const BOUNDARY: &str = "linchpin-mime-boundary-6b1f0c2e9d4a7e3f";

/// One file attached to a [`Multipart`] message. The data is base64 encoded
/// into the message; the filename and content type are checked before use.
#[derive(Debug, Clone, Copy)]
pub struct Attachment<'a> {
    /// ASCII letters, digits and `._-`, at most 128 bytes.
    pub filename: &'a str,
    /// `type/subtype` with ASCII token characters only.
    pub content_type: &'a str,
    /// Raw file bytes.
    pub data: &'a [u8],
}

/// A single-recipient RFC 5322 message: a plain-text part and one base64
/// attachment in `multipart/mixed`. Composition needs no clock; the MTA adds
/// `Date` and `Message-ID`. The `From` header is left to the sendmail
/// configuration, as for the other messages.
#[derive(Debug, Clone, Copy)]
pub struct Multipart<'a> {
    /// The validated recipient; see [`recipient`].
    pub to: &'a str,
    /// One line of printable ASCII, at most 200 bytes.
    pub subject: &'a str,
    /// Plain-text body. Line endings are normalized to CRLF.
    pub text: &'a str,
    pub attachment: Attachment<'a>,
}

impl Multipart<'_> {
    /// Composes the message with CRLF line endings. Fails if any field is out
    /// of its bounds, if the body contains the boundary, or if the final
    /// encoded message exceeds [`MAX_LARGE_MESSAGE_BYTES`].
    pub fn compose(&self) -> Result<String, MailError> {
        let to = recipient(self.to)?;
        let subject_ok = !self.subject.is_empty() && self.subject.len() <= 200 && self.subject.bytes().all(|b| (0x20..0x7f).contains(&b));
        let att = self.attachment;
        let name_ok = !att.filename.is_empty()
            && att.filename.len() <= 128
            && att.filename.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
        let type_ok = att.content_type.split_once('/').is_some_and(|(main, sub)| {
            [main, sub].iter().all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'+' | b'.')))
        });
        let text = self.text.replace("\r\n", "\n").replace('\n', "\r\n");
        if !subject_ok || !name_ok || !type_ok || text.contains(BOUNDARY) {
            return Err(MailError::Failed);
        }
        let head = format!(
            "To: {to}\r\nSubject: {}\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"{BOUNDARY}\"\r\n\r\n\
             --{BOUNDARY}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: 8bit\r\n\r\n{text}\r\n\
             --{BOUNDARY}\r\nContent-Type: {}; name=\"{}\"\r\nContent-Disposition: attachment; filename=\"{}\"\r\n\
             Content-Transfer-Encoding: base64\r\n\r\n",
            self.subject, att.content_type, att.filename, att.filename
        );
        // Preflight the exact final length before any base64 text is allocated.
        // Base64 with CRLF every 76 chars: 4 chars per 3 bytes, plus one CRLF per
        // full or partial line (a final line is terminated only when non-empty).
        let b64_chars = att.data.len().div_ceil(3) * 4;
        let b64_len = b64_chars + b64_chars.div_ceil(76) * 2;
        let tail = format!("\r\n--{BOUNDARY}--\r\n");
        if head.len() + b64_len + tail.len() > MAX_LARGE_MESSAGE_BYTES {
            return Err(MailError::Failed);
        }
        let mut out = head;
        out.reserve(b64_len + tail.len());
        base64_lines(att.data, &mut out);
        out.push_str(&tail);
        Ok(out)
    }
}

/// Appends standard base64 (RFC 4648 §4, padded) wrapped at 76 columns with
/// CRLF, as RFC 2045 requires for a transfer encoding.
fn base64_lines(data: &[u8], out: &mut String) {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut line = 0;
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize]));
            } else {
                out.push('=');
            }
            line += 1;
            if line == 76 {
                out.push_str("\r\n");
                line = 0;
            }
        }
    }
    if line > 0 {
        out.push_str("\r\n");
    }
}

/// In-process fake sink for tests: records every delivery in memory and can be
/// told to fail a number of times first (retry tests). Recorded deliveries are
/// not real mail; never wire this into production.
#[derive(Debug)]
pub struct FakeSink {
    state: std::sync::Mutex<FakeSinkState>,
}

#[derive(Debug)]
struct FakeSinkState {
    deliveries: Vec<(String, String)>,
    remaining_failures: u32,
    failure: MailError,
}

impl FakeSink {
    /// A sink that always succeeds.
    pub fn new() -> Self {
        Self { state: std::sync::Mutex::new(FakeSinkState { deliveries: Vec::new(), remaining_failures: 0, failure: MailError::Failed }) }
    }

    /// A sink that fails the first `times` deliveries with `failure`, then
    /// succeeds — the retry-completion shape.
    pub fn failing(times: u32, failure: MailError) -> Self {
        Self { state: std::sync::Mutex::new(FakeSinkState { deliveries: Vec::new(), remaining_failures: times, failure }) }
    }

    /// Snapshot of every recorded delivery: `(recipient, message)` pairs.
    pub fn deliveries(&self) -> Vec<(String, String)> {
        self.state.lock().unwrap().deliveries.clone()
    }
}

impl Default for FakeSink {
    fn default() -> Self {
        Self::new()
    }
}

impl MailTransport for FakeSink {
    fn deliver(&self, recipient: &str, message: &str) -> Result<(), MailError> {
        let mut state = self.state.lock().unwrap();
        if state.remaining_failures > 0 {
            state.remaining_failures -= 1;
            return Err(state.failure);
        }
        state.deliveries.push((recipient.to_string(), message.to_string()));
        Ok(())
    }
}
