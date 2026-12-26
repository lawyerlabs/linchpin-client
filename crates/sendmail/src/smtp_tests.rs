//! SMTP transport tests against a scripted loopback stub. The stub's
//! certificate is generated per test; no real mail is sent. These are unit
//! tests because the test-root constructor exists only under `cfg(test)`.

use super::*;
use crate::MailDelivery;
use std::net::TcpListener;
use std::sync::mpsc;
use std::thread;

const TO: &str = "ada@example.invalid";
const FROM: &str = "sign@example.invalid";
const SHORT: Duration = Duration::from_millis(700);

#[derive(Clone, Copy, PartialEq)]
enum Stall {
    Never,
    AtMail,
    AfterFinalDot,
}

#[derive(Clone)]
struct Script {
    /// TLS the stub speaks; `Plain` with `offer_starttls` false is a plain server.
    tls: SmtpTls,
    offer_starttls: bool,
    auth_ok: bool,
    /// AUTH mechanisms advertised after TLS.
    auth_mechs: &'static str,
    eight_bit_mime: bool,
    rcpt_code: u16,
    final_code: u16,
    stall: Stall,
}

impl Default for Script {
    fn default() -> Self {
        Self {
            tls: SmtpTls::Starttls,
            offer_starttls: true,
            auth_ok: true,
            auth_mechs: "LOGIN PLAIN",
            eight_bit_mime: true,
            rcpt_code: 250,
            final_code: 250,
            stall: Stall::Never,
        }
    }
}

#[derive(Debug, Default)]
struct Received {
    mail_from: String,
    rcpt: String,
    auth: Option<String>,
    data: String,
    complete: bool,
}

trait Rw: Read + Write {}
impl<T: Read + Write> Rw for T {}

fn read_line(s: &mut dyn Rw) -> Option<String> {
    let mut out = Vec::new();
    let mut b = [0u8; 1];
    loop {
        match s.read(&mut b) {
            Ok(1) => out.push(b[0]),
            _ => return None,
        }
        if out.ends_with(b"\r\n") {
            out.truncate(out.len() - 2);
            return Some(String::from_utf8_lossy(&out).into_owned());
        }
    }
}

fn say(s: &mut dyn Rw, line: &str) {
    let _ = s.write_all(format!("{line}\r\n").as_bytes()).and_then(|()| s.flush());
}

/// Blocks until the client hangs up (it does so at its deadline).
fn wait_for_hangup(s: &mut dyn Rw) {
    while read_line(s).is_some() {}
}

struct Stub {
    port: u16,
    root: rustls::pki_types::CertificateDer<'static>,
    done: mpsc::Receiver<Received>,
}

fn server_tls(names: &[&str]) -> (Arc<rustls::ServerConfig>, rustls::pki_types::CertificateDer<'static>) {
    let names: Vec<String> = names.iter().map(|n| (*n).to_owned()).collect();
    let rcgen::CertifiedKey { cert, signing_key } = rcgen::generate_simple_self_signed(names).unwrap();
    let key = rustls::pki_types::PrivateKeyDer::Pkcs8(signing_key.serialize_der().into());
    let config = rustls::ServerConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert.der().clone()], key)
        .unwrap();
    (Arc::new(config), cert.der().clone())
}

fn stub(script: Script) -> Stub {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tls, root) = server_tls(&["localhost"]);
    let (tx, done) = mpsc::channel();
    thread::spawn(move || {
        let (tcp, _) = listener.accept().unwrap();
        let mut got = Received::default();
        serve(tcp, &script, &tls, &mut got);
        let _ = tx.send(got);
    });
    Stub { port, root, done }
}

fn upgrade(tcp: TcpStream, tls: &Arc<rustls::ServerConfig>) -> Option<Box<dyn Rw>> {
    let conn = rustls::ServerConnection::new(tls.clone()).ok()?;
    let mut s = rustls::StreamOwned::new(conn, tcp);
    while s.conn.is_handshaking() {
        s.conn.complete_io(&mut s.sock).ok()?;
    }
    Some(Box::new(s))
}

fn serve(tcp: TcpStream, script: &Script, tls: &Arc<rustls::ServerConfig>, got: &mut Received) {
    let raw = tcp.try_clone().unwrap();
    let mut s: Box<dyn Rw> = if script.tls == SmtpTls::Implicit {
        match upgrade(tcp, tls) {
            Some(s) => s,
            None => return,
        }
    } else {
        Box::new(tcp)
    };
    let mut raw = Some(raw);
    say(&mut *s, "220 stub ready");
    while let Some(line) = read_line(&mut *s) {
        let upper = line.to_ascii_uppercase();
        if upper.starts_with("EHLO") {
            let secure = raw.is_none() || script.tls == SmtpTls::Implicit;
            if script.offer_starttls && !secure {
                say(&mut *s, "250-stub");
                say(&mut *s, "250 STARTTLS");
            } else {
                say(&mut *s, "250-stub");
                if script.eight_bit_mime {
                    say(&mut *s, "250-8BITMIME");
                }
                say(&mut *s, &format!("250 AUTH {}", script.auth_mechs));
            }
        } else if upper == "STARTTLS" {
            say(&mut *s, "220 go ahead");
            drop(s);
            match raw.take().and_then(|t| upgrade(t, tls)) {
                Some(up) => s = up,
                None => return,
            }
        } else if let Some(token) = line.strip_prefix("AUTH PLAIN ") {
            got.auth = Some(token.to_owned());
            say(&mut *s, if script.auth_ok { "235 ok" } else { "535 refused" });
        } else if upper == "AUTH LOGIN" {
            say(&mut *s, "334 VXNlcm5hbWU6");
            let user = read_line(&mut *s).unwrap_or_default();
            say(&mut *s, "334 UGFzc3dvcmQ6");
            let pass = read_line(&mut *s).unwrap_or_default();
            got.auth = Some(format!("LOGIN {user} {pass}"));
            say(&mut *s, if script.auth_ok { "235 ok" } else { "535 refused" });
        } else if upper.starts_with("MAIL FROM:") {
            got.mail_from = line[10..].to_owned();
            if script.stall == Stall::AtMail {
                return wait_for_hangup(&mut *s);
            }
            say(&mut *s, "250 ok");
        } else if upper.starts_with("RCPT TO:") {
            got.rcpt = line[8..].to_owned();
            say(&mut *s, &format!("{} rcpt", script.rcpt_code));
        } else if upper == "DATA" {
            say(&mut *s, "354 send");
            while let Some(l) = read_line(&mut *s) {
                if l == "." {
                    got.complete = true;
                    break;
                }
                got.data.push_str(&l);
                got.data.push_str("\r\n");
            }
            if script.stall == Stall::AfterFinalDot {
                return wait_for_hangup(&mut *s);
            }
            say(&mut *s, &format!("{} queued", script.final_code));
        } else if upper == "QUIT" {
            say(&mut *s, "221 bye");
            return;
        } else {
            say(&mut *s, "500 what");
        }
    }
}

fn config(port: u16, tls: SmtpTls, password: Option<&Path>) -> SmtpConfig {
    SmtpConfig {
        host: "localhost".into(),
        port,
        tls,
        username: password.map(|_| "sign".to_owned()),
        password_file: password.map(Path::to_path_buf),
        from: FROM.into(),
    }
}

fn password_file(dir: &tempfile::TempDir, content: &str) -> PathBuf {
    let path = dir.path().join("smtp-password");
    std::fs::write(&path, content).unwrap();
    #[cfg(unix)]
    set_mode(&path, 0o600);
    #[cfg(windows)]
    restrict(&path);
    path
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

#[cfg(windows)]
fn restrict(path: &Path) {
    use craft_platform::owner_only;
    owner_only::restrict_to_owner(path, &owner_only::current_user_sid().unwrap()).unwrap();
}

fn send(stub: &Stub, tls: SmtpTls, password: Option<&Path>, message: &str) -> (Result<(), MailError>, Received) {
    let transport = SmtpTransport::with_test_root(&config(stub.port, tls, password), stub.root.clone(), SHORT).unwrap();
    let result = transport.deliver(TO, message);
    (result, stub.done.recv_timeout(Duration::from_secs(10)).unwrap_or_default())
}

const MESSAGE: &str = "To: ada@example.invalid\r\nSubject: Code\r\n\r\nYour code is 123456.\r\n";

#[test]
fn delivers_over_starttls_with_auth_and_adds_from() {
    let dir = tempfile::tempdir().unwrap();
    let pw = password_file(&dir, "s3cret\n");
    let stub = stub(Script::default());
    let (result, got) = send(&stub, SmtpTls::Starttls, Some(&pw), MESSAGE);
    assert_eq!(result, Ok(()));
    assert_eq!(got.mail_from, format!("<{FROM}>"));
    assert_eq!(got.rcpt, format!("<{TO}>"));
    assert!(got.data.starts_with(&format!("From: {FROM}\r\n")), "{}", got.data);
    assert!(got.data.ends_with(MESSAGE), "original message follows unchanged");
    // AUTH PLAIN carries the trimmed password, not the newline.
    let mut expected = String::new();
    crate::base64_lines(b"\0sign\0s3cret", &mut expected);
    assert_eq!(got.auth.as_deref(), Some(expected.trim_end()));
}

#[test]
fn falls_back_to_auth_login_when_plain_is_not_offered() {
    let dir = tempfile::tempdir().unwrap();
    let pw = password_file(&dir, "s3cret\n");
    let stub = stub(Script { auth_mechs: "LOGIN", ..Script::default() });
    let (result, got) = send(&stub, SmtpTls::Starttls, Some(&pw), MESSAGE);
    assert_eq!(result, Ok(()));
    let (mut user, mut pass) = (String::new(), String::new());
    crate::base64_lines(b"sign", &mut user);
    crate::base64_lines(b"s3cret", &mut pass);
    assert_eq!(got.auth, Some(format!("LOGIN {} {}", user.trim_end(), pass.trim_end())));
}

#[test]
fn eight_bit_body_needs_8bitmime() {
    let message = "To: ada@example.invalid\r\n\r\nCaf\u{e9}\r\n";
    let stub_ok = stub(Script::default());
    let (result, got) = send(&stub_ok, SmtpTls::Starttls, None, message);
    assert_eq!(result, Ok(()));
    assert!(got.mail_from.ends_with(" BODY=8BITMIME"), "{}", got.mail_from);
    let stub_no = stub(Script { eight_bit_mime: false, ..Script::default() });
    let (result, got) = send(&stub_no, SmtpTls::Starttls, None, message);
    assert_eq!(result, Err(MailError::Failed));
    assert!(got.mail_from.is_empty(), "refused before the envelope");
}

#[test]
fn bare_cr_never_reaches_the_wire() {
    let stub = stub(Script::default());
    let message = "To: ada@example.invalid\r\n\r\none\rtwo\r\n";
    let (result, got) = send(&stub, SmtpTls::Starttls, None, message);
    assert_eq!(result, Ok(()));
    assert!(got.data.contains("\r\none\r\ntwo\r\n"), "{:?}", got.data);
    assert_eq!(got.data.matches('\r').count(), got.data.matches("\r\n").count());
}

#[test]
fn delivers_over_implicit_tls_and_keeps_an_existing_from() {
    let stub = stub(Script { tls: SmtpTls::Implicit, ..Script::default() });
    let message = "From: Other <other@example.invalid>\r\nTo: ada@example.invalid\r\n\r\nhi\r\n";
    let (result, got) = send(&stub, SmtpTls::Implicit, None, message);
    assert_eq!(result, Ok(()));
    assert_eq!(got.data, message, "no From header is added when one exists");
}

#[test]
fn dot_lines_arrive_unchanged() {
    let stub = stub(Script { tls: SmtpTls::Plain, offer_starttls: false, ..Script::default() });
    let message = "To: ada@example.invalid\r\n\r\n.x\r\n..\r\n.\r\nend\r\n";
    let (result, got) = send(&stub, SmtpTls::Plain, None, message);
    assert_eq!(result, Ok(()));
    // The stub un-stuffs nothing: it sees the stuffed lines, so a lone "."
    // in the body never ended DATA early.
    assert!(got.complete);
    assert!(got.data.contains("\r\n..x\r\n...\r\n..\r\nend\r\n"), "{}", got.data);
}

#[test]
fn refused_recipient_is_failed() {
    let stub = stub(Script { rcpt_code: 550, ..Script::default() });
    let (result, got) = send(&stub, SmtpTls::Starttls, None, MESSAGE);
    assert_eq!(result, Err(MailError::Failed));
    assert!(!got.complete, "no DATA after a refused recipient");
}

#[test]
fn temporary_refusal_of_the_final_dot_is_failed() {
    let stub = stub(Script { final_code: 451, ..Script::default() });
    let (result, got) = send(&stub, SmtpTls::Starttls, None, MESSAGE);
    assert!(got.complete);
    assert_eq!(result, Err(MailError::Failed));
}

#[test]
fn unexpected_reply_to_the_final_dot_is_timeout_not_success() {
    let stub = stub(Script { final_code: 220, ..Script::default() });
    let (result, got) = send(&stub, SmtpTls::Starttls, None, MESSAGE);
    assert!(got.complete);
    assert_eq!(result, Err(MailError::Timeout));
}

#[test]
fn no_reply_after_the_final_dot_is_timeout_not_failed() {
    let stub = stub(Script { stall: Stall::AfterFinalDot, ..Script::default() });
    let (result, got) = send(&stub, SmtpTls::Starttls, None, MESSAGE);
    assert!(got.complete, "the server had the whole message");
    assert_eq!(result, Err(MailError::Timeout));
}

#[test]
fn stall_before_data_is_failed_within_the_deadline() {
    let stub = stub(Script { stall: Stall::AtMail, ..Script::default() });
    let started = Instant::now();
    let (result, got) = send(&stub, SmtpTls::Starttls, None, MESSAGE);
    assert_eq!(result, Err(MailError::Failed));
    assert!(!got.complete);
    assert!(started.elapsed() < SHORT * 10, "deadline held");
}

#[test]
fn missing_starttls_is_failed_and_sends_nothing() {
    let stub = stub(Script { offer_starttls: false, tls: SmtpTls::Plain, ..Script::default() });
    let (result, got) = send(&stub, SmtpTls::Starttls, None, MESSAGE);
    assert_eq!(result, Err(MailError::Failed));
    assert!(got.mail_from.is_empty(), "no envelope over an unprotected connection");
}

#[test]
fn untrusted_certificate_is_failed() {
    let stub = stub(Script::default());
    let (_, other_root) = server_tls(&["localhost"]);
    let transport = SmtpTransport::with_test_root(&config(stub.port, SmtpTls::Starttls, None), other_root, SHORT).unwrap();
    assert_eq!(transport.deliver(TO, MESSAGE), Err(MailError::Failed));
    assert!(stub.done.recv_timeout(Duration::from_secs(10)).unwrap_or_default().mail_from.is_empty());
}

#[test]
fn auth_refusal_is_failed() {
    let dir = tempfile::tempdir().unwrap();
    let pw = password_file(&dir, "wrong");
    let stub = stub(Script { auth_ok: false, ..Script::default() });
    let (result, got) = send(&stub, SmtpTls::Starttls, Some(&pw), MESSAGE);
    assert_eq!(result, Err(MailError::Failed));
    assert!(got.mail_from.is_empty());
}

#[test]
fn oversized_message_and_bad_recipient_fail_before_connecting() {
    // Port 9 on loopback: nothing should even try to connect there.
    let transport = SmtpTransport::with_test_root(&config(9, SmtpTls::Plain, None), server_tls(&["localhost"]).1, SHORT).unwrap();
    let small = SmtpTransport { max_bytes: 8, ..transport };
    assert_eq!(small.deliver(TO, MESSAGE), Err(MailError::Failed));
    assert_eq!(small.deliver("a@b,c@d", "x"), Err(MailError::Failed));
}

#[test]
fn password_file_must_exist_and_hold_a_value() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("absent");
    let empty = password_file(&dir, "\n");
    for path in [&missing, &empty] {
        let err = MailDelivery::Smtp(config(587, SmtpTls::Starttls, Some(path))).transport(SHORT).err();
        assert_eq!(err, Some(MailConfigError::PasswordFile));
    }
}

/// A file that another account can use, or that stands in for another file,
/// is refused before any credential is read.
#[cfg(unix)]
#[test]
fn password_file_that_is_not_private_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let pw = password_file(&dir, "s3cret\n");
    let refused = |path: &Path| {
        let err = MailDelivery::Smtp(config(587, SmtpTls::Starttls, Some(path))).transport(SHORT).err();
        assert_eq!(err, Some(MailConfigError::PasswordFile), "{path:?}");
    };
    for mode in [0o640, 0o604, 0o620, 0o602] {
        set_mode(&pw, mode);
        refused(&pw);
    }
    set_mode(&pw, 0o400);
    assert!(MailDelivery::Smtp(config(587, SmtpTls::Starttls, Some(&pw))).transport(SHORT).is_ok());

    let link = dir.path().join("symlink");
    std::os::unix::fs::symlink(&pw, &link).unwrap();
    refused(&link);
    let hard = dir.path().join("hardlink");
    std::fs::hard_link(&pw, &hard).unwrap();
    refused(&hard);
    refused(dir.path());
}

#[test]
fn settings_refuse_unsafe_shapes() {
    let base = config(587, SmtpTls::Starttls, None);
    let refused = [
        (SmtpConfig { tls: SmtpTls::Plain, host: "smtp.example.invalid".into(), ..base.clone() }, MailConfigError::PlainNotLoopback),
        (SmtpConfig { password_file: Some("relative/pw".into()), username: Some("u".into()), ..base.clone() }, MailConfigError::RelativePasswordFile),
        (SmtpConfig { username: Some("u".into()), ..base.clone() }, MailConfigError::Credentials),
        (SmtpConfig { from: "a@b, c@d".into(), ..base.clone() }, MailConfigError::From),
        (SmtpConfig { host: "bad host".into(), ..base.clone() }, MailConfigError::Host),
    ];
    for (cfg, expected) in refused {
        assert_eq!(cfg.validate(), Err(expected));
    }
    assert_eq!(base.validate(), Ok(()));
    assert_eq!(MailDelivery::Executable("sendmail".into()).validate(), Err(MailConfigError::RelativeExecutable));
}

#[test]
fn secrets_stay_out_of_debug_and_errors() {
    let dir = tempfile::tempdir().unwrap();
    let pw = password_file(&dir, "hunter2-secret");
    let cfg = config(587, SmtpTls::Starttls, Some(&pw));
    let shown = format!("{cfg:?} {} {}", MailConfigError::PasswordFile, MailError::Failed);
    assert!(!shown.contains("hunter2-secret"));
    // An inline password field is not part of the schema.
    let inline = r#"{"smtp":{"host":"h","port":1,"tls":"starttls","from":"a@b.c","password":"x"}}"#;
    assert!(serde_json::from_str::<MailDelivery>(inline).is_err());
}

#[cfg(unix)]
#[test]
fn each_message_uses_the_setting_as_it_is_then() {
    use crate::{FirmMail, MailSource};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.json");
    let write = |text: &str| {
        std::fs::write(&path, text).unwrap();
        set_mode(&path, 0o600);
    };
    let server = |stub: &Stub, password: &str| {
        let file = dir.path().join(password);
        std::fs::write(&file, password).unwrap();
        set_mode(&file, 0o600);
        serde_json::json!({ "smtp": { "host": "127.0.0.1", "port": stub.port, "tls": "plain", "from": FROM, "username": "sign", "password_file": file } })
            .to_string()
    };
    let plain = || stub(Script { tls: SmtpTls::Plain, offer_starttls: false, ..Script::default() });
    let (first, second) = (plain(), plain());
    let mail = FirmMail::auth(MailSource::File(path.clone()));

    write("\"disabled\"");
    assert!(!mail.is_on());
    assert_eq!(mail.deliver(TO, MESSAGE), Err(MailError::Failed));

    let wait = Duration::from_secs(10);
    write(&server(&first, "earlier"));
    assert!(mail.is_on());
    assert_eq!(mail.deliver(TO, MESSAGE), Ok(()));
    let earlier = first.done.recv_timeout(wait).unwrap();
    write(&server(&second, "changed"));
    assert_eq!(mail.deliver(TO, MESSAGE), Ok(()));
    let changed = second.done.recv_timeout(wait).unwrap();
    assert!(earlier.complete && changed.complete);
    assert_ne!(earlier.auth, changed.auth);

    // An unsafe setting stops mail. The last good server is not used.
    let last = plain();
    write(&server(&last, "last"));
    set_mode(&path, 0o644);
    assert!(!mail.is_on());
    assert_eq!(mail.deliver(TO, MESSAGE), Err(MailError::Failed));
    set_mode(&path, 0o600);
    set_mode(&dir.path().join("last"), 0o644);
    assert!(!mail.is_on());
    assert_eq!(mail.deliver(TO, MESSAGE), Err(MailError::Failed));
    assert!(last.done.try_recv().is_err(), "no connection was made");
}

#[test]
fn a_server_from_the_browser_is_never_this_host_or_its_link() {
    for refused in [
        "127.0.0.1",
        "127.9.9.9",
        "0.0.0.0",
        "0.1.2.3",
        "169.254.169.254",
        "224.0.0.1",
        "255.255.255.255",
        "::",
        "::1",
        "::127.0.0.1",
        "::ffff:127.0.0.1",
        "::ffff:169.254.169.254",
        "fe80::1",
        "ff02::1",
    ] {
        assert!(!reachable_from_the_browser(refused.parse().unwrap()), "{refused}");
    }
    for accepted in ["10.0.0.5", "172.16.0.5", "192.168.1.5", "203.0.113.5", "fd00::5", "2001:db8::5", "::ffff:10.0.0.5"] {
        assert!(reachable_from_the_browser(accepted.parse().unwrap()), "{accepted}");
    }
}

#[test]
fn a_refused_address_gets_no_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    // The name and the address of this host, as a person can enter them.
    for host in ["localhost", "127.0.0.1"] {
        let entered = SmtpConfig { host: host.into(), port, tls: SmtpTls::Implicit, username: None, password_file: None, from: FROM.into() };
        let transport = SmtpTransport::entered(&entered, None, SHORT, crate::MAX_MESSAGE_BYTES).unwrap();
        assert_eq!(transport.deliver(TO, "Subject: x\n\nx\n"), Err(MailError::Failed));
    }
    assert_eq!(listener.accept().unwrap_err().kind(), io::ErrorKind::WouldBlock);
}
