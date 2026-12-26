//! SMTP submission transport (#375): one message per connection, synchronous,
//! over `std::net` and rustls. The deadline covers connect, TLS, AUTH, MAIL,
//! RCPT, DATA and the final reply. Name resolution runs inside the deadline
//! budget but cannot be interrupted, so like process spawn for the sendmail
//! transport it is a soft bound.
//!
//! Result mapping: every failure before the final `.` of DATA is sent is
//! [`MailError::Failed`], as is a 4xx/5xx reply to it. After the final `.`,
//! a missing reply, a dropped connection or an unexpected reply is
//! [`MailError::Timeout`]: the server may have accepted the message.
//!
//! The certificate is always verified (the OS verifier); there is no option
//! to skip it. Plain SMTP is accepted only to a loopback host. The password is
//! read once from `password_file`, held in zeroizing memory, and never
//! appears in `Debug`, errors or logs. This module logs nothing.
//!
//! AUTH uses PLAIN when the server offers it, otherwise LOGIN; no other
//! mechanism (no OAuth2). A message with any non-ASCII byte is sent with
//! `BODY=8BITMIME` when the server offers 8BITMIME, and refused as
//! [`MailError::Failed`] when it does not: the transport never re-encodes.
//! ASCII messages need no extension. Line endings are normalized to CRLF,
//! including a lone CR or LF, so no bare CR reaches the wire.

use std::io::{self, Read, Write};
use std::net::{IpAddr, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rustls::pki_types::ServerName;
use zeroize::Zeroizing;

use crate::{MailConfigError, MailError, MailTransport, read_private, recipient};

/// Longest reply line accepted from the server (RFC 5321 allows 512).
const MAX_LINE: usize = 4096;
/// Most lines accepted in one multiline reply.
const MAX_REPLY_LINES: usize = 64;
/// Write chunk; the deadline is re-armed between chunks.
const CHUNK: usize = 64 * 1024;

/// How the connection is protected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SmtpTls {
    /// TLS from the first byte (usually port 465).
    Implicit,
    /// Plain greeting, then a required STARTTLS (usually port 587).
    Starttls,
    /// No TLS. Accepted only to a loopback host, such as a local relay.
    Plain,
}

/// The `smtp` form of a mail delivery setting. Holds a path to the password,
/// never the password itself.
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct SmtpConfig {
    pub host: String,
    pub port: u16,
    pub tls: SmtpTls,
    /// Set together with `password_file`, or neither (an unauthenticated relay).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// Absolute path to a file holding only the password or API key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password_file: Option<PathBuf>,
    /// Envelope sender, and the `From` header when the message has none.
    pub from: String,
}

impl SmtpConfig {
    /// Checks the setting without reading any file.
    pub fn validate(&self) -> Result<(), MailConfigError> {
        let host = self.host.as_str();
        let ip = host.parse::<IpAddr>().ok();
        let dns = !host.is_empty()
            && host.len() <= 253
            && host.split('.').all(|l| {
                (1..=63).contains(&l.len()) && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') && !l.starts_with('-') && !l.ends_with('-')
            });
        if ip.is_none() && !dns {
            return Err(MailConfigError::Host);
        }
        if self.port == 0 {
            return Err(MailConfigError::Port);
        }
        let loopback = ip.is_some_and(|ip| ip.is_loopback()) || host.eq_ignore_ascii_case("localhost");
        if self.tls == SmtpTls::Plain && !loopback {
            return Err(MailConfigError::PlainNotLoopback);
        }
        if recipient(&self.from).is_err() {
            return Err(MailConfigError::From);
        }
        match (&self.username, &self.password_file) {
            (None, None) => Ok(()),
            (Some(user), Some(_)) if user.is_empty() || user.len() > 256 || user.chars().any(char::is_control) => Err(MailConfigError::Credentials),
            (Some(_), Some(path)) if !path.is_absolute() => Err(MailConfigError::RelativePasswordFile),
            (Some(_), Some(_)) => Ok(()),
            _ => Err(MailConfigError::Credentials),
        }
    }

    fn credentials(&self) -> Result<Credentials, MailConfigError> {
        match (&self.username, &self.password_file) {
            (Some(user), Some(path)) => Ok(Some((user.clone(), read_password(path)?))),
            _ => Ok(None),
        }
    }

    pub(crate) fn check_password(&self) -> Result<(), MailConfigError> {
        self.credentials().map(drop)
    }
}

/// Reads the password file: one value, a trailing newline allowed. A file that
/// is not private to this user (see [`read_private`]), or missing, unreadable,
/// empty or control-character content, is refused.
fn read_password(path: &Path) -> Result<Zeroizing<String>, MailConfigError> {
    let bytes = read_private(path).map_err(|_| MailConfigError::PasswordFile)?;
    let text = std::str::from_utf8(&bytes).map_err(|_| MailConfigError::PasswordFile)?;
    let value = text.strip_suffix('\n').map(|t| t.strip_suffix('\r').unwrap_or(t)).unwrap_or(text);
    if value.is_empty() || value.chars().any(char::is_control) {
        return Err(MailConfigError::PasswordFile);
    }
    Ok(Zeroizing::new(value.to_owned()))
}

type Credentials = Option<(String, Zeroizing<String>)>;

/// Whether a server address that a person entered in the browser can be used.
/// Private addresses can: a firm can have its own mail server. This host and its
/// link cannot, because internal services listen there.
fn reachable_from_the_browser(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => !(ip.octets()[0] == 0 || ip.is_loopback() || ip.is_link_local() || ip.is_multicast() || ip.is_broadcast()),
        // The first test is `::`, `::1` and the obsolete IPv4-compatible form.
        IpAddr::V6(ip) => !(ip.segments()[..6] == [0; 6] || ip.is_unicast_link_local() || ip.is_multicast()),
    }
}

/// The SMTP transport. Deliberately not `Debug`: it holds the password.
pub struct SmtpTransport {
    host: String,
    port: u16,
    tls: SmtpTls,
    from: String,
    credentials: Credentials,
    /// Each address of the host must pass this before a connection to it.
    allowed: fn(IpAddr) -> bool,
    tls_config: Arc<rustls::ClientConfig>,
    timeout: Duration,
    max_bytes: usize,
}

fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

fn platform_tls() -> Result<Arc<rustls::ClientConfig>, MailConfigError> {
    use rustls_platform_verifier::BuilderVerifierExt as _;
    let tls = rustls::ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .and_then(|b| b.with_platform_verifier())
        .map_err(|_| MailConfigError::Tls)?
        .with_no_client_auth();
    Ok(Arc::new(tls))
}

impl SmtpTransport {
    /// Validates `config`, reads the password file and builds the TLS client
    /// with the OS certificate verifier. Callers pass already-capped limits.
    pub(crate) fn new(config: &SmtpConfig, timeout: Duration, max_bytes: usize) -> Result<Self, MailConfigError> {
        Self::build(config, platform_tls()?, timeout, max_bytes)
    }

    /// The transport for a setting that a person entered in the browser. Its
    /// password is not in a file yet, and it connects only to an address that
    /// [`reachable_from_the_browser`] accepts.
    #[cfg(unix)]
    pub(crate) fn entered(
        config: &SmtpConfig,
        password: Option<&Zeroizing<String>>,
        timeout: Duration,
        max_bytes: usize,
    ) -> Result<Self, MailConfigError> {
        let credentials = config.username.clone().zip(password.cloned());
        Self::with_credentials(config, credentials, reachable_from_the_browser, platform_tls()?, timeout, max_bytes)
    }

    /// Test-only: trust exactly `root` instead of the OS store. There is no
    /// production way to change or skip certificate verification.
    #[cfg(test)]
    fn with_test_root(config: &SmtpConfig, root: rustls::pki_types::CertificateDer<'static>, timeout: Duration) -> Result<Self, MailConfigError> {
        let mut roots = rustls::RootCertStore::empty();
        roots.add(root).map_err(|_| MailConfigError::Tls)?;
        let tls = rustls::ClientConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .map_err(|_| MailConfigError::Tls)?
            .with_root_certificates(roots)
            .with_no_client_auth();
        Self::build(config, Arc::new(tls), timeout, crate::MAX_LARGE_MESSAGE_BYTES)
    }

    fn build(config: &SmtpConfig, tls_config: Arc<rustls::ClientConfig>, timeout: Duration, max_bytes: usize) -> Result<Self, MailConfigError> {
        config.validate()?;
        // Plain SMTP never leaves the host, even if a name such as `localhost`
        // resolves elsewhere.
        let allowed: fn(IpAddr) -> bool = if config.tls == SmtpTls::Plain { |ip| ip.is_loopback() } else { |_| true };
        Self::with_credentials(config, config.credentials()?, allowed, tls_config, timeout, max_bytes)
    }

    fn with_credentials(
        config: &SmtpConfig,
        credentials: Credentials,
        allowed: fn(IpAddr) -> bool,
        tls_config: Arc<rustls::ClientConfig>,
        timeout: Duration,
        max_bytes: usize,
    ) -> Result<Self, MailConfigError> {
        let from = recipient(&config.from).map_err(|_| MailConfigError::From)?;
        Ok(Self { host: config.host.clone(), port: config.port, tls: config.tls, from, credentials, allowed, tls_config, timeout, max_bytes })
    }
}

impl MailTransport for SmtpTransport {
    fn deliver(&self, to: &str, message: &str) -> Result<(), MailError> {
        let to = recipient(to)?;
        if message.len() > self.max_bytes {
            return Err(MailError::Failed);
        }
        let deadline = Instant::now() + self.timeout;
        let body = prepare(message, &self.from);
        let mut session = Session::connect(&self.host, self.port, self.allowed, deadline)?;
        let result = self.run(&mut session, &to, &body);
        if result.is_ok() {
            // Courtesy only: the message is already accepted.
            let _ = session.write(b"QUIT\r\n");
        }
        result
    }
}

impl SmtpTransport {
    fn run(&self, s: &mut Session, to: &str, body: &str) -> Result<(), MailError> {
        let name = ServerName::try_from(self.host.clone()).map_err(|_| MailError::Failed)?;
        if self.tls == SmtpTls::Implicit {
            s.start_tls(&self.tls_config, name.clone())?;
        }
        s.expect(|c| c == 220)?;
        let mut caps = s.ehlo()?;
        if self.tls == SmtpTls::Starttls {
            if !caps.iter().any(|c| c.eq_ignore_ascii_case("STARTTLS")) {
                return Err(MailError::Failed);
            }
            s.write(b"STARTTLS\r\n")?;
            s.expect(|c| c == 220)?;
            // Bytes sent before the handshake would be trusted after it.
            if !s.buf.is_empty() {
                return Err(MailError::Failed);
            }
            s.start_tls(&self.tls_config, name)?;
            caps = s.ehlo()?;
        }
        if let Some((user, password)) = &self.credentials {
            let offers = |mech: &str| {
                caps.iter().any(|c| {
                    let upper = c.to_ascii_uppercase();
                    upper.strip_prefix("AUTH ").or_else(|| upper.strip_prefix("AUTH=")).is_some_and(|rest| rest.split([' ', '=']).any(|m| m == mech))
                })
            };
            if offers("PLAIN") {
                let mut token = Zeroizing::new(Vec::with_capacity(user.len() + password.len() + 2));
                token.push(0);
                token.extend_from_slice(user.as_bytes());
                token.push(0);
                token.extend_from_slice(password.as_bytes());
                s.write(&auth_line("AUTH PLAIN ", &token))?;
            } else if offers("LOGIN") {
                s.write(b"AUTH LOGIN\r\n")?;
                s.expect(|c| c == 334)?;
                s.write(&auth_line("", user.as_bytes()))?;
                s.expect(|c| c == 334)?;
                s.write(&auth_line("", password.as_bytes()))?;
            } else {
                return Err(MailError::Failed);
            }
            s.expect(|c| c == 235)?;
        }
        let eight_bit = !body.is_ascii();
        if eight_bit && !caps.iter().any(|c| c.eq_ignore_ascii_case("8BITMIME")) {
            return Err(MailError::Failed);
        }
        let body_param = if eight_bit { " BODY=8BITMIME" } else { "" };
        s.write(format!("MAIL FROM:<{}>{body_param}\r\n", self.from).as_bytes())?;
        s.expect(|c| c == 250)?;
        s.write(format!("RCPT TO:<{to}>\r\n").as_bytes())?;
        s.expect(|c| c == 250 || c == 251)?;
        s.write(b"DATA\r\n")?;
        s.expect(|c| c == 354)?;
        s.write(body.as_bytes())?;
        // Without the whole terminator the server cannot accept: still Failed.
        s.write(b".\r\n")?;
        // From here the server may have accepted the message: errors are uncertain.
        s.final_sent = true;
        match s.reply()?.0 {
            250 => Ok(()),
            400..=599 => Err(MailError::Failed),
            _ => Err(MailError::Timeout),
        }
    }
}

/// One base64 AUTH line, in zeroizing memory because it carries the secret.
fn auth_line(prefix: &str, secret: &[u8]) -> Zeroizing<Vec<u8>> {
    let mut line = Zeroizing::new(String::from(prefix));
    crate::base64_lines(secret, &mut line);
    line.retain(|c| c != '\r' && c != '\n');
    line.push_str("\r\n");
    Zeroizing::new(std::mem::take(&mut *line).into_bytes())
}

/// Normalizes line endings (CRLF, lone CR, lone LF) to CRLF, adds `From:` when the header block has
/// none, and dot-stuffs. The result ends with CRLF, ready for the final `.`.
fn prepare(message: &str, from: &str) -> Zeroizing<String> {
    let crlf = Zeroizing::new(message.replace("\r\n", "\n"));
    let lf = Zeroizing::new(crlf.replace('\r', "\n"));
    let head = &lf[..lf.find("\n\n").unwrap_or(lf.len())];
    let has_from = head.split('\n').any(|l| l.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("from:")));
    let mut out = Zeroizing::new(String::with_capacity(lf.len() + lf.len() / 16 + from.len() + 16));
    if !has_from {
        out.push_str("From: ");
        out.push_str(from);
        out.push_str("\r\n");
    }
    for line in lf.split_inclusive('\n') {
        if line.starts_with('.') {
            out.push('.');
        }
        out.push_str(line.strip_suffix('\n').unwrap_or(line));
        out.push_str("\r\n");
    }
    out
}

enum Conn {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
    /// Only seen if a TLS upgrade failed part-way; the session is then dead.
    Closed,
}

struct Session {
    conn: Conn,
    buf: Vec<u8>,
    deadline: Instant,
    final_sent: bool,
}

/// Sets both socket timeouts to the time left, or fails when none is left.
fn arm(tcp: &TcpStream, deadline: Instant) -> io::Result<()> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(io::ErrorKind::TimedOut.into());
    }
    tcp.set_read_timeout(Some(left))?;
    tcp.set_write_timeout(Some(left))
}

impl Session {
    /// Resolves the name one time and connects to an address that was checked.
    fn connect(host: &str, port: u16, allowed: fn(IpAddr) -> bool, deadline: Instant) -> Result<Self, MailError> {
        let addrs = (host, port).to_socket_addrs().map_err(|_| MailError::Failed)?;
        for addr in addrs.filter(|a| allowed(a.ip())) {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            if let Ok(tcp) = TcpStream::connect_timeout(&addr, left) {
                return Ok(Self { conn: Conn::Plain(tcp), buf: Vec::new(), deadline, final_sent: false });
            }
        }
        Err(MailError::Failed)
    }

    /// Maps an I/O failure by phase: before the final `.` nothing was accepted.
    fn fail(&self) -> MailError {
        if self.final_sent { MailError::Timeout } else { MailError::Failed }
    }

    fn tcp(&self) -> Option<&TcpStream> {
        match &self.conn {
            Conn::Plain(t) => Some(t),
            Conn::Tls(s) => Some(&s.sock),
            Conn::Closed => None,
        }
    }

    fn arm(&self) -> Result<(), MailError> {
        self.tcp().ok_or(MailError::Failed).and_then(|t| arm(t, self.deadline).map_err(|_| self.fail()))
    }

    fn start_tls(&mut self, config: &Arc<rustls::ClientConfig>, name: ServerName<'static>) -> Result<(), MailError> {
        let Conn::Plain(mut tcp) = std::mem::replace(&mut self.conn, Conn::Closed) else { return Err(MailError::Failed) };
        let mut tls = rustls::ClientConnection::new(config.clone(), name).map_err(|_| MailError::Failed)?;
        // Finish the handshake (and certificate check) before sending anything.
        while tls.is_handshaking() {
            arm(&tcp, self.deadline).map_err(|_| MailError::Failed)?;
            tls.complete_io(&mut tcp).map_err(|_| MailError::Failed)?;
        }
        self.conn = Conn::Tls(Box::new(rustls::StreamOwned::new(tls, tcp)));
        Ok(())
    }

    fn write(&mut self, data: &[u8]) -> Result<(), MailError> {
        for chunk in data.chunks(CHUNK) {
            self.arm()?;
            let written = match &mut self.conn {
                Conn::Plain(t) => t.write_all(chunk).and_then(|()| t.flush()),
                Conn::Tls(s) => s.write_all(chunk).and_then(|()| s.flush()),
                Conn::Closed => Err(io::ErrorKind::NotConnected.into()),
            };
            written.map_err(|_| self.fail())?;
        }
        Ok(())
    }

    fn line(&mut self) -> Result<Vec<u8>, MailError> {
        loop {
            if let Some(i) = self.buf.windows(2).position(|w| w == b"\r\n") {
                let mut line: Vec<u8> = self.buf.drain(..i + 2).collect();
                line.truncate(i);
                return Ok(line);
            }
            if self.buf.len() > MAX_LINE {
                return Err(self.fail());
            }
            self.arm()?;
            let mut chunk = [0u8; 1024];
            let read = match &mut self.conn {
                Conn::Plain(t) => t.read(&mut chunk),
                Conn::Tls(s) => s.read(&mut chunk),
                Conn::Closed => Err(io::ErrorKind::NotConnected.into()),
            };
            match read {
                Ok(0) | Err(_) => return Err(self.fail()),
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
            }
        }
    }

    /// Reads one (possibly multiline) reply: its code and text lines. The text
    /// is used only to read EHLO capabilities and is never logged.
    fn reply(&mut self) -> Result<(u16, Vec<String>), MailError> {
        let mut lines = Vec::new();
        loop {
            let line = self.line()?;
            let code = line.get(..3).filter(|d| d.iter().all(u8::is_ascii_digit)).map(|d| d.iter().fold(0u16, |n, b| n * 10 + u16::from(b - b'0')));
            let Some(code) = code else { return Err(self.fail()) };
            lines.push(String::from_utf8_lossy(line.get(4..).unwrap_or_default()).into_owned());
            if line.get(3) != Some(&b'-') {
                return Ok((code, lines));
            }
            if lines.len() >= MAX_REPLY_LINES {
                return Err(self.fail());
            }
        }
    }

    fn expect(&mut self, ok: impl Fn(u16) -> bool) -> Result<Vec<String>, MailError> {
        let (code, lines) = self.reply()?;
        if ok(code) { Ok(lines) } else { Err(MailError::Failed) }
    }

    fn ehlo(&mut self) -> Result<Vec<String>, MailError> {
        let local = self.tcp().and_then(|t| t.local_addr().ok()).map(|a| a.ip());
        let name = match local {
            Some(IpAddr::V6(ip)) => format!("[IPv6:{ip}]"),
            Some(ip) => format!("[{ip}]"),
            None => "[127.0.0.1]".to_owned(),
        };
        self.write(format!("EHLO {name}\r\n").as_bytes())?;
        self.expect(|c| c == 250)
    }
}

#[cfg(test)]
#[path = "smtp_tests.rs"]
mod tests;
