//! The page that changes the firm mail setting (ADR 0023 amendment). The new
//! server is a sink. The earlier server is a small SMTP listener on loopback,
//! because the notice must go through the setting that is really in use.
use super::bootstrap_link::{ORIGIN, PEER, RP_ID, Reply, Setup, count, credential_for, send, setup, webauthn};
use super::*;
use axum::{Router, http::StatusCode};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use linchpin_auth_server::{
    mail::{FakeSink, FirmMail, MailError, MailSource, MailTransport},
    router,
};
use ring::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair};
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::Mutex;

/// Synthetic. The tests search for it in each place that must not have it.
const PASSWORD: &str = "synthetic-relay-word";

/// The new server of the test, in place of a real connection.
struct Sink(Arc<FakeSink>);

impl MailTransport for Sink {
    fn deliver(&self, recipient: &str, message: &str) -> Result<(), MailError> {
        self.0.deliver(recipient, message)
    }
}

/// A key and the byte that its credential ID repeats.
struct Authenticator(EcdsaKeyPair, u8);

impl Authenticator {
    fn new(id: u8) -> Self {
        let rng = ring::rand::SystemRandom::new();
        let key = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
        Self(EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, key.as_ref(), &rng).unwrap(), id)
    }

    fn register(&self, store: &mut Store, session: &Session) {
        let started = store.start_passkey_registration(&webauthn(), &session.token, &session.csrf).unwrap();
        let point = self.0.public_key().as_ref();
        let answer = credential_for(&serde_json::from_str(&started.options).unwrap(), self.1, &point[1..33], &point[33..]);
        store.finish_passkey_registration(&webauthn(), RP_ID, &session.token, &session.csrf, &started.ceremony_id, &answer).unwrap();
    }

    /// What a browser returns from `navigator.credentials.get`. `flags` 5 is user
    /// present and user verified; 1 is user present only.
    fn assertion(&self, options: &serde_json::Value, flags: u8) -> String {
        let challenge = options["publicKey"]["challenge"].as_str().unwrap();
        let client = serde_json::json!({ "type": "webauthn.get", "challenge": challenge, "origin": ORIGIN, "crossOrigin": false }).to_string();
        let mut auth_data = Sha256::digest(RP_ID.as_bytes()).to_vec();
        auth_data.push(flags);
        auth_data.extend([0; 4]);
        let mut signed = auth_data.clone();
        signed.extend(Sha256::digest(client.as_bytes()));
        let signature = self.0.sign(&ring::rand::SystemRandom::new(), &signed).unwrap();
        let id = URL_SAFE_NO_PAD.encode([self.1; 16]);
        serde_json::json!({
            "id": id, "rawId": id, "type": "public-key", "clientExtensionResults": {},
            "response": {
                "authenticatorData": URL_SAFE_NO_PAD.encode(auth_data),
                "clientDataJSON": URL_SAFE_NO_PAD.encode(client),
                "signature": URL_SAFE_NO_PAD.encode(signature),
            },
        })
        .to_string()
    }
}

struct Session {
    token: String,
    csrf: String,
}

impl Session {
    fn new(store: &mut Store, email: &str) -> Self {
        let started = store.start_login(email, PEER).unwrap();
        let session = store.verify_code(&started.transaction_id, &started.csrf_token, &started.code.unwrap()).unwrap();
        Self { token: session.token.to_string(), csrf: session.csrf_token.to_string() }
    }

    fn proof(&self) -> ActorProof<'_> {
        ActorProof::Browser { token: &self.token, csrf: &self.csrf }
    }
}

/// An SMTP server on loopback without encryption. It keeps each message, or
/// refuses each recipient.
fn earlier_server(accept: bool) -> (u16, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let messages = Arc::new(Mutex::new(Vec::new()));
    let kept = messages.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            stream.write_all(b"220 earlier\r\n").unwrap();
            let (mut data, mut message) = (false, String::new());
            for line in BufReader::new(stream.try_clone().unwrap()).lines() {
                let Ok(line) = line else { break };
                let reply = match line.split(' ').next().unwrap() {
                    "." if data => {
                        data = false;
                        kept.lock().unwrap().push(std::mem::take(&mut message));
                        "250 kept"
                    }
                    _ if data => {
                        message.push_str(&line);
                        message.push('\n');
                        continue;
                    }
                    "DATA" => {
                        data = true;
                        "354 go"
                    }
                    "RCPT" if !accept => "550 no",
                    "QUIT" => "221 bye",
                    _ => "250 ok",
                };
                if stream.write_all(format!("{reply}\r\n").as_bytes()).is_err() {
                    break;
                }
            }
        }
    });
    (port, messages)
}

struct World {
    s: Setup,
    staff: Router,
    private: Router,
    mail_file: PathBuf,
    sink: Arc<FakeSink>,
    key: Authenticator,
    session: Session,
}

/// Ada, an administrator with a passkey, and a server that uses `setting`.
fn world(setting: &str) -> World {
    world_with(setting, FakeSink::new())
}

fn world_with(setting: &str, sink: FakeSink) -> World {
    let mut s = setup();
    let folder = s.data.parent().unwrap().join("mail");
    std::fs::create_dir(&folder).unwrap();
    let mail_file = folder.join("mail.json");
    write(&mail_file, setting);
    let session = Session::new(&mut s.store, "ada@example.invalid");
    let key = Authenticator::new(1);
    key.register(&mut s.store, &session);
    let firm = Arc::new(FirmMail::auth(MailSource::File(mail_file.clone())));
    let sink = Arc::new(sink);
    let new = sink.clone();
    let browser = router::Browser::new(Store::open(&s.data, s.clock.clone()).unwrap(), ORIGIN.into(), RP_ID.into(), firm.clone())
        .unwrap()
        .with_mail_change(firm, move |_| Ok(Box::new(Sink(new.clone()))));
    World { s, staff: router::staff_routes(browser.clone()), private: router::routes(browser), mail_file, sink, key, session }
}

fn write(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
}

fn plain(port: u16) -> String {
    serde_json::json!({ "smtp": { "host": "127.0.0.1", "port": port, "tls": "plain", "from": "old@example.invalid" } }).to_string()
}

fn form(host: &str) -> String {
    format!("host={host}&port=587&tls=starttls&username=relay&password={PASSWORD}&from=new%40example.invalid")
}

fn wrong_code(code: &str) -> String {
    format!("{:06}", (code.parse::<u32>().unwrap() + 1) % 1_000_000)
}

impl World {
    async fn post(&self, session: &Session, path: &str, body: String) -> Reply {
        let cookie = format!("__Host-auth-session={}", session.token);
        send(&self.staff, "POST", path, &[("origin", ORIGIN), ("cookie", &cookie), ("x-csrf-token", &session.csrf)], body).await
    }

    async fn page(&self, path: &str, session: &Session) -> Reply {
        send(&self.staff, "GET", path, &[("cookie", &format!("__Host-auth-session={}", session.token))], String::new()).await
    }

    /// Enters the settings; returns the passkey options.
    async fn start(&self, host: &str) -> serde_json::Value {
        let started = self.post(&self.session, "/mail/start", form(host)).await;
        assert_eq!(started.status, StatusCode::OK, "{}", started.body);
        assert!(!started.body.contains(PASSWORD));
        serde_json::from_str::<serde_json::Value>(&started.body).unwrap()["options"].clone()
    }

    async fn finish(&self, session: &Session, assertion: &str) -> Reply {
        let body = url::form_urlencoded::Serializer::new(String::new()).append_pair("credential", assertion).finish();
        self.post(session, "/mail/finish", body).await
    }

    /// The passkey check and the test message; returns the code.
    async fn code(&self, host: &str) -> String {
        let options = self.start(host).await;
        let done = self.finish(&self.session, &self.key.assertion(&options, 5)).await;
        assert_eq!(done.status, StatusCode::OK, "{}", done.body);
        let (to, message) = self.sink.deliveries().pop().unwrap();
        assert_eq!(to, "ada@example.invalid");
        message.split("Your code is ").nth(1).unwrap()[..6].to_owned()
    }

    async fn confirm(&self, code: &str) -> Reply {
        self.post(&self.session, "/mail/confirm", format!("code={code}")).await
    }

    fn setting(&self) -> String {
        std::fs::read_to_string(&self.mail_file).unwrap()
    }

    fn audit(&self, event: &str, outcome: &str) -> i64 {
        count(&self.s.data, &format!("SELECT COUNT(*) FROM audit_events WHERE event = '{event}' AND outcome = '{outcome}'"))
    }
}

#[tokio::test]
async fn a_passkey_and_a_code_change_the_server_and_the_earlier_server_tells_each_administrator() {
    let (port, notices) = earlier_server(true);
    let mut w = world(&plain(port));
    w.s.store.create_user(w.session.proof(), "grace@example.invalid", "Grace", true).unwrap();
    w.s.store.create_user(w.session.proof(), "joan@example.invalid", "Joan", false).unwrap();
    let page = w.page("/mail", &w.session).await;
    assert!(page.body.contains("<div id=\"mail-change\">"), "auth.js looks for this part");
    assert!(page.body.contains("value=\"127.0.0.1\"") && page.body.contains("value=\"old@example.invalid\""), "{}", page.body);

    let code = w.code("smtp.example.invalid").await;
    assert_eq!(w.setting(), plain(port), "the earlier setting stays until the code is right");
    let page = w.page("/mail", &w.session).await;
    assert!(
        page.body.contains("/mail/confirm")
            && page.body.contains("smtp.example.invalid")
            && !page.body.contains(PASSWORD)
            && !page.body.contains(&code)
    );
    assert!(w.page("/mail?restart=1", &w.session).await.body.contains("/mail/start"));
    let done = w.confirm(&code).await;
    assert_eq!((done.status, done.body.as_str()), (StatusCode::OK, "Email is changed. Linchpin now uses the new server."));
    assert!(!done.notice_failed);

    let saved: serde_json::Value = serde_json::from_str(&w.setting()).unwrap();
    assert_eq!((&saved["smtp"]["host"], &saved["smtp"]["tls"]), (&"smtp.example.invalid".into(), &"starttls".into()));
    let password_file = PathBuf::from(saved["smtp"]["password_file"].as_str().unwrap());
    assert_eq!(std::fs::read_to_string(&password_file).unwrap(), PASSWORD);
    assert_eq!((file_mode(&password_file), file_mode(&w.mail_file)), (0o600, 0o600));

    let mut told: Vec<_> =
        notices.lock().unwrap().iter().map(|message| message.lines().find(|line| line.starts_with("To: ")).unwrap().to_owned()).collect();
    told.sort();
    assert_eq!(told, ["To: ada@example.invalid", "To: grace@example.invalid"]);
    assert!(notices.lock().unwrap().iter().all(|message| message.contains("smtp.example.invalid") && !message.contains(PASSWORD)));
    assert_eq!(w.sink.deliveries().len(), 1, "the notice does not go through the new server");
    for (event, rows) in [("mail_test", 1), ("mail_change_notice", 2), ("mail_change", 1)] {
        assert_eq!(w.audit(event, "succeeded"), rows, "{event}");
    }
    assert_eq!(w.audit("mail_change", "started"), 1);

    // The password is only in its own file, and the spent code does nothing.
    for file in std::fs::read_dir(&w.s.data).unwrap() {
        let bytes = std::fs::read(file.unwrap().path()).unwrap_or_default();
        assert!(!bytes.windows(PASSWORD.len()).any(|window| window == PASSWORD.as_bytes()));
    }
    let page = w.page("/mail", &w.session).await;
    assert!(page.body.contains("value=\"smtp.example.invalid\"") && !page.body.contains(PASSWORD));
    assert_eq!(w.confirm(&code).await.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn email_can_be_turned_on_when_it_is_off() {
    let w = world("\"disabled\"");
    assert!(w.page("/", &w.session).await.body.contains("<a href=\"/mail\">Set up email</a>"));
    let code = w.code("smtp.example.invalid").await;
    assert_eq!(w.confirm(&code).await.status, StatusCode::OK);
    assert!(w.setting().contains("smtp.example.invalid"));
    assert_eq!(count(&w.s.data, "SELECT COUNT(*) FROM audit_events WHERE event = 'mail_change_notice'"), 0);
}

#[tokio::test]
async fn a_notice_that_fails_does_not_stop_the_change_and_is_reported() {
    let (port, _) = earlier_server(false);
    let w = world(&plain(port));
    let code = w.code("smtp.example.invalid").await;
    let done = w.confirm(&code).await;
    assert!(done.status == StatusCode::OK && done.notice_failed && done.body.contains("did not accept the notice"), "{}", done.body);
    assert!(w.setting().contains("smtp.example.invalid"));
    assert_eq!((w.audit("mail_change_notice", "failed"), w.audit("mail_change", "succeeded")), (1, 1));
}

#[tokio::test]
async fn only_an_administrator_session_with_its_proof_reaches_a_step() {
    let mut w = world("\"disabled\"");
    w.s.store.create_user(w.session.proof(), "joan@example.invalid", "Joan", false).unwrap();
    let joan = Session::new(&mut w.s.store, "joan@example.invalid");
    assert_eq!(w.page("/mail", &joan).await.status, StatusCode::FORBIDDEN);
    assert_eq!(send(&w.staff, "GET", "/mail", &[], String::new()).await.status, StatusCode::SEE_OTHER);
    let no_proof = Session { token: w.session.token.clone(), csrf: "0".repeat(64) };
    for path in ["/mail/start", "/mail/finish", "/mail/confirm"] {
        let anonymous = send(&w.staff, "POST", path, &[("origin", ORIGIN), ("x-csrf-token", "0")], form("smtp.example.invalid")).await;
        assert_eq!(anonymous.status, StatusCode::FORBIDDEN, "{path}");
        let cookie = format!("__Host-auth-session={}", w.session.token);
        let foreign = [("origin", "https://evil.invalid"), ("cookie", cookie.as_str()), ("x-csrf-token", w.session.csrf.as_str())];
        assert_eq!(send(&w.staff, "POST", path, &foreign, form("smtp.example.invalid")).await.status, StatusCode::FORBIDDEN, "{path}");
        let private = [("origin", ORIGIN), foreign[1], foreign[2]];
        assert_eq!(send(&w.private, "POST", path, &private, form("smtp.example.invalid")).await.status, StatusCode::NOT_FOUND, "{path}");
    }
    assert_eq!(send(&w.private, "GET", "/mail", &[], String::new()).await.status, StatusCode::NOT_FOUND);
    for session in [&joan, &no_proof] {
        assert_eq!(w.post(session, "/mail/start", form("smtp.example.invalid")).await.status, StatusCode::FORBIDDEN);
    }

    // An administrator who loses the role between the steps stops there.
    let code = w.code("smtp.example.invalid").await;
    rusqlite::Connection::open(w.s.data.join("auth.db")).unwrap().execute("UPDATE users SET is_admin = 0", []).unwrap();
    assert_eq!(w.confirm(&code).await.status, StatusCode::FORBIDDEN);
    assert_eq!(w.setting(), "\"disabled\"");
}

#[tokio::test]
async fn the_removal_of_the_passkey_stops_the_change_that_it_approved() {
    let w = world("\"disabled\"");
    let code = w.code("smtp.example.invalid").await;
    rusqlite::Connection::open(w.s.data.join("auth.db")).unwrap().execute("UPDATE passkeys SET revoked = 1", []).unwrap();
    assert_eq!(w.confirm(&code).await.status, StatusCode::BAD_REQUEST);
    assert_eq!((w.setting().as_str(), w.audit("mail_change", "started")), ("\"disabled\"", 0));
}

/// The session ends while the earlier server takes the notice.
#[tokio::test]
async fn a_change_refused_after_the_notice_keeps_the_setting_and_the_records() {
    let (port, _) = earlier_server(true);
    let w = world(&plain(port));
    let code = w.code("smtp.example.invalid").await;
    let db = rusqlite::Connection::open(w.s.data.join("auth.db")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER end_session AFTER INSERT ON audit_events WHEN NEW.event = 'mail_change_notice' BEGIN UPDATE sessions SET revoked = 1; END;",
    )
    .unwrap();
    assert_eq!(w.confirm(&code).await.status, StatusCode::FORBIDDEN);
    assert_eq!(w.setting(), plain(port));
    for (event, outcome) in [("mail_change", "started"), ("mail_change_notice", "succeeded"), ("mail_change", "failed")] {
        assert_eq!(w.audit(event, outcome), 1, "{event} {outcome}");
    }
}

#[tokio::test]
async fn a_code_goes_out_only_after_a_verified_passkey_check_of_these_settings() {
    let w = world("\"disabled\"");
    let refused = async |session: &Session, assertion: &str| {
        let reply = w.finish(session, assertion).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
        assert!(w.sink.deliveries().is_empty());
    };
    // Nothing was started, so there is nothing to record.
    refused(&w.session, "{}").await;
    assert_eq!(w.audit("mail_change", "rejected"), 0);
    // A user who is present but not verified, and another authenticator.
    let options = w.start("smtp.example.invalid").await;
    refused(&w.session, &w.key.assertion(&options, 1)).await;
    let options = w.start("smtp.example.invalid").await;
    refused(&w.session, &Authenticator::new(1).assertion(&options, 5)).await;
    assert_eq!(w.audit("mail_change", "rejected"), 2);
    // The check for one set of settings does not approve the next set.
    let first = w.key.assertion(&w.start("one.example.invalid").await, 5);
    w.start("two.example.invalid").await;
    refused(&w.session, &first).await;
    // A check of one session does nothing in another session of the same person.
    let options = w.start("smtp.example.invalid").await;
    let other = Session::new(&mut Store::open(&w.s.data, w.s.clock.clone()).unwrap(), "ada@example.invalid");
    refused(&other, &w.key.assertion(&options, 5)).await;
    // The check expires after five minutes.
    let options = w.start("smtp.example.invalid").await;
    w.s.clock.advance(300);
    refused(&w.session, &w.key.assertion(&options, 5)).await;

    // A removed passkey cannot finish a check that it started.
    let options = w.start("smtp.example.invalid").await;
    let db = rusqlite::Connection::open(w.s.data.join("auth.db")).unwrap();
    db.execute("UPDATE passkeys SET revoked = 1", []).unwrap();
    refused(&w.session, &w.key.assertion(&options, 5)).await;
    let page = w.page("/mail", &w.session).await.body;
    assert!(page.contains("Register a passkey") && !page.contains("Sign in again to continue"), "{page}");
    assert_eq!(w.post(&w.session, "/mail/start", form("smtp.example.invalid")).await.status, StatusCode::CONFLICT);
    db.execute("UPDATE passkeys SET revoked = 0", []).unwrap();

    // A used check does not send a second code.
    let assertion = w.key.assertion(&w.start("smtp.example.invalid").await, 5);
    assert_eq!(w.finish(&w.session, &assertion).await.status, StatusCode::OK);
    assert_eq!(w.finish(&w.session, &assertion).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(w.sink.deliveries().len(), 1);
}

/// A stolen session can add a passkey, but that passkey cannot approve a change.
#[tokio::test]
async fn a_passkey_that_is_newer_than_the_session_approves_nothing() {
    let mut w = world("\"disabled\"");
    w.s.clock.advance(1);
    let added = Authenticator::new(2);
    added.register(&mut w.s.store, &w.session);
    let options = w.start("smtp.example.invalid").await;
    let offered: Vec<_> = options["publicKey"]["allowCredentials"].as_array().unwrap().iter().map(|allowed| allowed["id"].clone()).collect();
    assert_eq!(offered, [URL_SAFE_NO_PAD.encode([1u8; 16])]);
    assert_eq!(w.finish(&w.session, &added.assertion(&options, 5)).await.status, StatusCode::BAD_REQUEST);

    // Without the older passkey, the session has none that can approve.
    let db = rusqlite::Connection::open(w.s.data.join("auth.db")).unwrap();
    db.execute("UPDATE passkeys SET revoked = 1 WHERE created_at = ?1", [T0]).unwrap();
    let page = w.page("/mail", &w.session).await.body;
    assert!(page.contains("Sign in again to continue") && page.contains("data-redirect=\"/login?next=/app/admin/email\""), "{page}");
    assert!(!page.contains("Register a passkey") && !page.contains("smtp"), "{page}");
    assert_eq!(w.post(&w.session, "/mail/start", form("smtp.example.invalid")).await.status, StatusCode::CONFLICT);
    assert!(w.sink.deliveries().is_empty());

    // After a new sign-in, the passkey is older than the session.
    w.session = Session::new(&mut w.s.store, "ada@example.invalid");
    w.key = added;
    let code = w.code("smtp.example.invalid").await;
    assert_eq!(w.confirm(&code).await.status, StatusCode::OK);
}

#[tokio::test]
async fn wrong_and_expired_codes_change_nothing() {
    let w = world("\"disabled\"");
    let code = w.code("smtp.example.invalid").await;
    for _ in 0..5 {
        assert_eq!(w.confirm(&wrong_code(&code)).await.status, StatusCode::BAD_REQUEST);
    }
    assert_eq!(w.confirm(&code).await.status, StatusCode::BAD_REQUEST, "five wrong codes end the change");
    assert_eq!(w.audit("mail_change", "rejected"), 5);
    let code = w.code("smtp.example.invalid").await;
    w.s.clock.advance(600);
    assert_eq!(w.confirm(&code).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(w.setting(), "\"disabled\"");
    assert_eq!(w.audit("mail_change", "started"), 0);
}

#[tokio::test]
async fn a_change_that_cannot_be_recorded_does_not_occur() {
    let w = world("\"disabled\"");
    let code = w.code("smtp.example.invalid").await;
    let db = rusqlite::Connection::open(w.s.data.join("auth.db")).unwrap();
    db.execute_batch("CREATE TRIGGER fail_audit BEFORE INSERT ON audit_events WHEN NEW.event = 'mail_change' BEGIN SELECT RAISE(ABORT, 'x'); END;")
        .unwrap();
    assert_eq!(w.confirm(&code).await.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(w.setting(), "\"disabled\"");
    assert_eq!(std::fs::read_dir(w.mail_file.parent().unwrap()).unwrap().count(), 1, "no password file is left");
}

#[tokio::test]
async fn a_server_that_refuses_the_test_keeps_the_earlier_setting() {
    let w = world_with("\"disabled\"", FakeSink::failing(1, MailError::Failed));
    let assertion = w.key.assertion(&w.start("smtp.example.invalid").await, 5);
    let reply = w.finish(&w.session, &assertion).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert!(reply.body.contains("Email is not changed") && !reply.body.contains(PASSWORD));
    assert_eq!((w.audit("mail_test", "failed"), w.setting().as_str()), (1, "\"disabled\""));
    assert!(w.page("/mail", &w.session).await.body.contains("/mail/start"), "there is no code to enter");
}

#[tokio::test]
async fn mistakes_and_too_many_tests_are_refused_before_a_connection() {
    let w = world("\"disabled\"");
    for (from, to, message) in [
        ("smtp.example.invalid", "a+b", "server name"),
        ("port=587", "port=0", "port from 1"),
        ("tls=starttls", "tls=plain", "STARTTLS or TLS"),
        ("username=relay", "username=", "together"),
        ("from=new%40", "from=new%0a%40", "sender address"),
    ] {
        let reply = w.post(&w.session, "/mail/start", form("smtp.example.invalid").replace(from, to)).await;
        assert!(reply.status == StatusCode::BAD_REQUEST && reply.body.contains(message), "{to}: {}", reply.body);
    }
    for _ in 0..5 {
        w.start("smtp.example.invalid").await;
    }
    assert_eq!(w.post(&w.session, "/mail/start", form("smtp.example.invalid")).await.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!((w.audit("mail_change", "rejected"), w.audit("mail_change_rate_limited", "rejected")), (5, 1));
    assert_eq!(count(&w.s.data, "SELECT COUNT(*) FROM audit_events WHERE event LIKE 'mail_change%' AND actor_id IS NULL"), 0);
    assert!(w.sink.deliveries().is_empty());
}

#[tokio::test]
async fn a_setting_of_the_operator_is_read_only() {
    let setting = r#"{"executable":"/bin/false"}"#;
    let w = world(setting);
    let page = w.page("/mail", &w.session).await;
    assert!(page.body.contains("server operator controls email") && !page.body.contains("/mail/start"));
    let reply = w.post(&w.session, "/mail/start", form("smtp.example.invalid")).await;
    assert!(reply.status == StatusCode::BAD_REQUEST && reply.body.contains("server operator"));
    assert_eq!(w.setting(), setting);
}
