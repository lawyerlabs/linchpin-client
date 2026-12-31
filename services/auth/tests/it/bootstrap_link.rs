//! First-administrator link tests (ADR 0012 amendment), one per security
//! requirement. The authenticator here is synthetic: attestation is "none", so
//! registration needs a well-formed public key and no signature. The key is the
//! P-256 base point, whose private key is public knowledge.
use super::*;
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::ConnectInfo,
    http::{Request, StatusCode, header},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use linchpin_auth_server::{
    mail::{FakeSink, FirmMail, MailSource, MailTransport},
    router,
    store::{notice::NoticeWorker, passkey::StartedCeremony},
};
use sha2::{Digest, Sha256};
use std::net::{IpAddr, SocketAddr};
use std::process::Command;
use tower::ServiceExt;
use webauthn_rs::prelude::{Url, Webauthn, WebauthnBuilder};

pub(super) const ORIGIN: &str = "https://auth.example.invalid";
pub(super) const RP_ID: &str = "example.invalid";
pub(super) const PEER: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(10, 9, 0, 1));
const LINK_LIFETIME: i64 = 900;

pub(super) struct Setup {
    _dir: tempfile::TempDir,
    pub(super) data: PathBuf,
    pub(super) clock: Arc<ManualClock>,
    pub(super) store: Store,
    pub(super) admin: String,
}

pub(super) fn setup() -> Setup {
    let dir = temp_root();
    let data = dir.path().join("data");
    let clock = Arc::new(ManualClock::new(T0));
    let mut store = Store::open(&data, clock.clone()).unwrap();
    let admin = store.bootstrap("ada@example.invalid", "Ada").unwrap().id;
    Setup { _dir: dir, data, clock, store, admin }
}

pub(super) fn webauthn() -> Webauthn {
    WebauthnBuilder::new(RP_ID, &Url::parse(ORIGIN).unwrap()).unwrap().build().unwrap()
}

pub(super) fn count(data: &Path, sql: &str) -> i64 {
    rusqlite::Connection::open(data.join("auth.db")).unwrap().query_row(sql, [], |row| row.get(0)).unwrap()
}

/// What a browser returns from `navigator.credentials.create` for `options`.
fn credential(options: &serde_json::Value, id: u8) -> String {
    let unhex = |text: &str| (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect::<Vec<_>>();
    let x = unhex("6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296");
    let y = unhex("4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5");
    credential_for(options, id, &x, &y)
}

/// The same for the public key at `x` and `y`.
pub(super) fn credential_for(options: &serde_json::Value, id: u8, x: &[u8], y: &[u8]) -> String {
    let challenge = options["publicKey"]["challenge"].as_str().unwrap();
    let client = serde_json::json!({ "type": "webauthn.create", "challenge": challenge, "origin": ORIGIN, "crossOrigin": false }).to_string();
    let credential_id = [id; 16];
    let mut auth_data = Sha256::digest(RP_ID.as_bytes()).to_vec();
    auth_data.push(0x45); // user present, user verified, attested credential data
    auth_data.extend([0; 4 + 16]); // counter, AAGUID
    auth_data.extend([0, 16]);
    auth_data.extend(credential_id);
    // COSE_Key: EC2, ES256, P-256, x, y.
    auth_data.extend([0xa5, 0x01, 0x02, 0x03, 0x26, 0x20, 0x01, 0x21, 0x58, 0x20]);
    auth_data.extend(x);
    auth_data.extend([0x22, 0x58, 0x20]);
    auth_data.extend(y);
    // {"fmt": "none", "attStmt": {}, "authData": bytes}
    let mut attestation = b"\xa3\x63fmt\x64none\x67attStmt\xa0\x68authData\x58".to_vec();
    attestation.push(u8::try_from(auth_data.len()).unwrap());
    attestation.extend(auth_data);
    serde_json::json!({
        "id": URL_SAFE_NO_PAD.encode(credential_id),
        "rawId": URL_SAFE_NO_PAD.encode(credential_id),
        "type": "public-key",
        "response": { "attestationObject": URL_SAFE_NO_PAD.encode(attestation), "clientDataJSON": URL_SAFE_NO_PAD.encode(client) },
        "clientExtensionResults": {},
    })
    .to_string()
}

fn answer(started: &StartedCeremony, id: u8) -> String {
    credential(&serde_json::from_str(&started.options).unwrap(), id)
}

fn finish(store: &mut Store, started: &StartedCeremony, id: u8) -> Result<linchpin_auth_server::store::challenge::Session, AuthError> {
    store.finish_bootstrap(&webauthn(), RP_ID, &started.ceremony_id, started.csrf_token.as_deref().unwrap(), &answer(started, id))
}

fn refused<T>(result: Result<T, AuthError>) -> bool {
    matches!(result, Err(AuthError::ChallengeRejected))
}

fn email_sign_in(store: &mut Store) {
    let started = store.start_login("ada@example.invalid", PEER).unwrap();
    store.verify_code(&started.transaction_id, &started.csrf_token, &started.code.unwrap()).unwrap();
}

#[test]
fn link_registers_a_passkey_and_signs_in_only_the_first_administrator() {
    let mut s = setup();
    let token = s.store.create_bootstrap_link().unwrap();
    let started = s.store.start_bootstrap(&webauthn(), &token, PEER).unwrap();
    assert_eq!(count(&s.data, "SELECT COUNT(*) FROM sessions"), 0, "there is no session before the passkey");
    let session = finish(&mut s.store, &started, 1).unwrap();
    assert_eq!(session.user_id, s.admin);
    let live = s.store.authorize_session(&session.token).unwrap().unwrap();
    assert!(live.is_admin);
    assert_eq!(s.store.list_passkeys_for(&s.admin).unwrap().len(), 1);
    assert_eq!(s.store.counts().unwrap().users, 1);
    assert!(!s.store.email_confirmed(&s.admin).unwrap(), "a link never proves the address");
    // Works once, and no later link can be made.
    assert!(refused(s.store.start_bootstrap(&webauthn(), &token, PEER)));
    assert!(matches!(s.store.create_bootstrap_link(), Err(AuthError::BootstrapClosed)));
    // The first emailed code is what confirms the address.
    email_sign_in(&mut s.store);
    assert!(s.store.email_confirmed(&s.admin).unwrap());
}

#[test]
fn any_completed_sign_in_closes_an_open_link_and_a_started_ceremony() {
    let mut s = setup();
    let token = s.store.create_bootstrap_link().unwrap();
    let started = s.store.start_bootstrap(&webauthn(), &token, PEER).unwrap();
    email_sign_in(&mut s.store);
    // The end of that session does not reopen first sign-in.
    s.clock.advance(60);
    rusqlite::Connection::open(s.data.join("auth.db")).unwrap().execute("UPDATE sessions SET revoked = 1", []).unwrap();
    assert!(refused(finish(&mut s.store, &started, 1)));
    assert!(refused(s.store.start_bootstrap(&webauthn(), &token, PEER)));
    assert!(matches!(s.store.create_bootstrap_link(), Err(AuthError::BootstrapClosed)));
    assert_eq!(count(&s.data, "SELECT COUNT(*) FROM passkeys"), 0);
}

#[test]
fn expiry_applies_to_the_start_and_to_the_finish() {
    let mut s = setup();
    let token = s.store.create_bootstrap_link().unwrap();
    s.clock.advance(LINK_LIFETIME - 1);
    let started = s.store.start_bootstrap(&webauthn(), &token, PEER).unwrap();
    s.clock.advance(1);
    assert!(refused(finish(&mut s.store, &started, 1)));
    assert!(refused(s.store.start_bootstrap(&webauthn(), &token, PEER)));
    // An expired link is recoverable: nobody has signed in yet.
    let token = s.store.create_bootstrap_link().unwrap();
    let started = s.store.start_bootstrap(&webauthn(), &token, PEER).unwrap();
    finish(&mut s.store, &started, 1).unwrap();
}

#[test]
fn a_new_link_cancels_the_earlier_link_and_its_ceremony() {
    let mut s = setup();
    let old = s.store.create_bootstrap_link().unwrap();
    let old_started = s.store.start_bootstrap(&webauthn(), &old, PEER).unwrap();
    let new = s.store.create_bootstrap_link().unwrap();
    assert!(refused(s.store.start_bootstrap(&webauthn(), &old, PEER)));
    assert!(refused(finish(&mut s.store, &old_started, 1)));
    let started = s.store.start_bootstrap(&webauthn(), &new, PEER).unwrap();
    finish(&mut s.store, &started, 1).unwrap();
}

#[test]
fn a_restart_keeps_the_link_and_a_failed_passkey_does_not_spend_it() {
    let mut s = setup();
    let token = s.store.create_bootstrap_link().unwrap();
    drop(s.store);
    let mut store = Store::open(&s.data, s.clock.clone()).unwrap();
    let started = store.start_bootstrap(&webauthn(), &token, PEER).unwrap();
    let csrf = started.csrf_token.clone().unwrap();
    // Another browser's binding is refused and leaves the ceremony usable.
    assert!(refused(store.finish_bootstrap(&webauthn(), RP_ID, &started.ceremony_id, &"0".repeat(64), &answer(&started, 1))));
    assert!(refused(store.finish_bootstrap(&webauthn(), RP_ID, &started.ceremony_id, &csrf, "{}")));
    assert!(refused(finish(&mut store, &started, 1)), "the failed answer spent this ceremony");
    let retry = store.start_bootstrap(&webauthn(), &token, PEER).unwrap();
    finish(&mut store, &retry, 1).unwrap();
}

#[test]
fn simultaneous_uses_create_one_passkey_and_one_session() {
    let mut s = setup();
    let token = s.store.create_bootstrap_link().unwrap();
    let ceremonies: Vec<_> = (1..=4).map(|_| s.store.start_bootstrap(&webauthn(), &token, PEER).unwrap()).collect();
    let barrier = std::sync::Barrier::new(ceremonies.len());
    let wins = std::thread::scope(|scope| {
        let handles: Vec<_> = ceremonies
            .iter()
            .zip(1u8..)
            .map(|(started, id)| {
                let (barrier, data, clock) = (&barrier, &s.data, s.clock.clone());
                scope.spawn(move || {
                    let mut store = Store::open(data, clock).unwrap();
                    barrier.wait();
                    finish(&mut store, started, id).is_ok()
                })
            })
            .collect();
        handles.into_iter().map(|handle| handle.join().unwrap()).filter(|won| *won).count()
    });
    assert_eq!(wins, 1);
    assert_eq!(count(&s.data, "SELECT COUNT(*) FROM passkeys"), 1);
    assert_eq!(count(&s.data, "SELECT COUNT(*) FROM sessions"), 1);
}

#[test]
fn a_failed_audit_rolls_back_the_passkey_the_link_and_the_session() {
    let mut s = setup();
    let token = s.store.create_bootstrap_link().unwrap();
    let started = s.store.start_bootstrap(&webauthn(), &token, PEER).unwrap();
    let db = rusqlite::Connection::open(s.data.join("auth.db")).unwrap();
    db.execute_batch("CREATE TRIGGER fail_audit BEFORE INSERT ON audit_events WHEN NEW.event = 'sign_in' BEGIN SELECT RAISE(ABORT, 'x'); END;")
        .unwrap();
    assert!(matches!(finish(&mut s.store, &started, 1), Err(AuthError::Database(_))));
    assert_eq!(count(&s.data, "SELECT COUNT(*) FROM passkeys"), 0);
    assert_eq!(count(&s.data, "SELECT COUNT(*) FROM sessions"), 0);
    db.execute_batch("DROP TRIGGER fail_audit;").unwrap();
    finish(&mut s.store, &started, 1).unwrap();
}

#[test]
fn guesses_share_the_sign_in_budget_and_the_token_is_never_stored() {
    let mut s = setup();
    let token = s.store.create_bootstrap_link().unwrap();
    let mut guesses = 0;
    while refused(s.store.start_bootstrap(&webauthn(), &"0".repeat(64), PEER)) {
        guesses += 1;
        assert!(guesses < 100, "guessing must reach a limit");
    }
    assert!(matches!(s.store.start_bootstrap(&webauthn(), &"0".repeat(64), PEER), Err(AuthError::RateLimited)));
    assert!(matches!(s.store.start_passkey_login(&webauthn(), PEER), Err(AuthError::RateLimited)));
    // Every client behind the proxy is one peer: a spent budget must not lock
    // the administrator out of a valid link.
    let started = s.store.start_bootstrap(&webauthn(), &token, PEER).unwrap();
    let stored = std::fs::read(s.data.join("auth.db")).unwrap();
    assert!(!stored.windows(token.len()).any(|window| window == token.as_bytes()));
    finish(&mut s.store, &started, 1).unwrap();
}

#[test]
fn a_finish_without_a_ceremony_leaves_no_trace_and_ceremonies_do_not_cross() {
    let mut s = setup();
    let token = s.store.create_bootstrap_link().unwrap();
    let audits = count(&s.data, "SELECT COUNT(*) FROM audit_events");
    assert!(refused(s.store.finish_bootstrap(&webauthn(), RP_ID, "unknown", "0", "{}")));
    assert_eq!(count(&s.data, "SELECT COUNT(*) FROM audit_events"), audits);
    // A sign-in ceremony cannot finish as a bootstrap.
    let login = s.store.start_passkey_login(&webauthn(), PEER).unwrap();
    assert!(refused(s.store.finish_bootstrap(&webauthn(), RP_ID, &login.ceremony_id, login.csrf_token.as_deref().unwrap(), "{}")));
    // A link ceremony cannot finish through the session route, or the reverse.
    let started = s.store.start_bootstrap(&webauthn(), &token, PEER).unwrap();
    let code = s.store.start_login("ada@example.invalid", PEER).unwrap();
    let session = s.store.verify_code(&code.transaction_id, &code.csrf_token, &code.code.unwrap()).unwrap();
    let crossed =
        s.store.finish_passkey_registration(&webauthn(), RP_ID, &session.token, &session.csrf_token, &started.ceremony_id, &answer(&started, 1));
    assert!(matches!(crossed, Err(AuthError::PasskeyRejected)));
    let own = s.store.start_passkey_registration(&webauthn(), &session.token, &session.csrf_token).unwrap();
    assert!(refused(s.store.finish_bootstrap(&webauthn(), RP_ID, &own.ceremony_id, &session.csrf_token, &answer(&own, 1))));
    assert_eq!(count(&s.data, "SELECT COUNT(*) FROM passkeys"), 0);
}

// ---- HTTP ----

fn app(email_off: bool) -> (Router, Router, Arc<FakeSink>, String, Setup) {
    let mut s = setup();
    let token = s.store.create_bootstrap_link().unwrap().to_string();
    let served = Store::open(&s.data, s.clock.clone()).unwrap();
    let sink = Arc::new(FakeSink::new());
    let off = || Arc::new(FirmMail::auth(MailSource::Fixed(serde_json::from_str("\"disabled\"").unwrap())));
    let transport: Arc<dyn MailTransport> = if email_off { off() } else { sink.clone() };
    let browser = router::Browser::new(served, ORIGIN.into(), RP_ID.into(), transport).unwrap();
    (router::staff_routes(browser.clone()), router::routes(browser), sink, token, s)
}

pub(super) struct Reply {
    pub(super) status: StatusCode,
    pub(super) cookies: Vec<String>,
    pub(super) csrf: Option<String>,
    /// The header that tells the application page about a notice that did not go out.
    pub(super) notice_failed: bool,
    pub(super) body: String,
}

pub(super) async fn send(router: &Router, method: &str, path: &str, headers: &[(&str, &str)], body: String) -> Reply {
    let mut request = Request::builder().method(method).uri(path).header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let mut request = request.body(Body::from(body)).unwrap();
    request.extensions_mut().insert(ConnectInfo(SocketAddr::from((PEER, 12345))));
    let response = router.clone().oneshot(request).await.unwrap();
    let cookies =
        response.headers().get_all(header::SET_COOKIE).iter().map(|value| value.to_str().unwrap().split(';').next().unwrap().to_owned()).collect();
    let csrf = response.headers().get("x-csrf-token").map(|value| value.to_str().unwrap().to_owned());
    let status = response.status();
    let notice_failed = response.headers().get("x-linchpin-notice").is_some_and(|value| value == "failed");
    let body = String::from_utf8(to_bytes(response.into_body(), 1 << 20).await.unwrap().to_vec()).unwrap();
    Reply { status, cookies, csrf, notice_failed, body }
}

/// Opens the page: the pre-auth cookie and the form proof bound to it.
async fn open(router: &Router) -> (String, String, String) {
    let page = send(router, "GET", "/bootstrap", &[], String::new()).await;
    assert!(page.body.contains("data-redirect=\"/app/admin/onboarding\""), "the first administrator starts at the setup checklist");
    assert_eq!(page.status, StatusCode::OK);
    let proof = page.body.split("data-csrf=\"").nth(1).unwrap().split('"').next().unwrap().to_owned();
    (page.cookies[0].clone(), proof, page.body)
}

#[tokio::test]
async fn first_sign_in_completes_over_http_without_any_mail() {
    let (staff, _, sink, token, s) = app(true);
    let (cookie, proof, page) = open(&staff).await;
    assert!(page.contains("Email is off"), "the administrator is warned before signing in");
    assert_eq!(count(&s.data, "SELECT COUNT(*) FROM bootstrap_links WHERE consumed = 1"), 0, "opening the page spends nothing");
    let started =
        send(&staff, "POST", "/bootstrap/start", &[("origin", ORIGIN), ("cookie", &cookie), ("x-csrf-token", &proof)], format!("token={token}"))
            .await;
    assert_eq!(started.status, StatusCode::OK, "{}", started.body);
    let envelope: serde_json::Value = serde_json::from_str(&started.body).unwrap();
    let body: String = url::form_urlencoded::Serializer::new(String::new()).append_pair("credential", &credential(&envelope["options"], 1)).finish();
    let csrf = started.csrf.unwrap();
    let done = send(&staff, "POST", "/bootstrap/finish", &[("origin", ORIGIN), ("cookie", &started.cookies[0]), ("x-csrf-token", &csrf)], body).await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.body);
    let session = done.cookies.iter().find(|cookie| cookie.starts_with("__Host-auth-session=")).unwrap();
    let home = send(&staff, "GET", "/", &[("cookie", session)], String::new()).await;
    assert!(home.body.contains("Welcome, Ada") && home.body.contains("Email is off") && home.body.contains("not confirmed"));
    assert!(sink.deliveries().is_empty());
}

#[tokio::test]
async fn every_refusal_is_the_same_and_origin_and_csrf_are_required() {
    let (staff, _, _, token, s) = app(false);
    let (cookie, proof, _) = open(&staff).await;
    let good = [("origin", ORIGIN), ("cookie", cookie.as_str()), ("x-csrf-token", proof.as_str())];
    let form = format!("token={token}");
    let foreign = send(&staff, "POST", "/bootstrap/start", &[("origin", "https://evil.invalid"), good[1], good[2]], form.clone()).await;
    assert_eq!(foreign.status, StatusCode::FORBIDDEN);
    assert_eq!(send(&staff, "POST", "/bootstrap/start", &good[..2], form.clone()).await.status, StatusCode::FORBIDDEN);
    let zeros = "0".repeat(64);
    let no_proof = send(&staff, "POST", "/bootstrap/start", &[good[0], good[1], ("x-csrf-token", &zeros)], form.clone()).await;
    let wrong = send(&staff, "POST", "/bootstrap/start", &good, format!("token={zeros}")).await;
    let missing = send(&staff, "POST", "/bootstrap/start", &good, String::new()).await;
    let finish = send(&staff, "POST", "/bootstrap/finish", &good, String::new()).await;
    s.clock.advance(LINK_LIFETIME);
    let expired = send(&staff, "POST", "/bootstrap/start", &good, form.clone()).await;
    let mut limited = send(&staff, "POST", "/bootstrap/start", &good, form.clone()).await;
    for _ in 0..12 {
        limited = send(&staff, "POST", "/bootstrap/start", &good, form.clone()).await;
    }
    assert!(count(&s.data, "SELECT COUNT(*) FROM audit_events WHERE event = 'passkey_rate_limited'") > 0);
    for reply in [no_proof, missing, finish, expired, limited] {
        assert_eq!((reply.status, &reply.body), (wrong.status, &wrong.body));
    }
    assert_eq!(wrong.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn the_private_listener_never_serves_the_link() {
    let (_, private, _, token, _s) = app(false);
    assert_eq!(send(&private, "GET", "/bootstrap", &[], String::new()).await.status, StatusCode::NOT_FOUND);
    for path in ["/bootstrap/start", "/bootstrap/finish"] {
        let reply = send(&private, "POST", path, &[("origin", ORIGIN), ("x-csrf-token", "0")], format!("token={token}")).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{path}");
    }
}

#[tokio::test]
async fn email_off_refuses_codes_for_every_address_without_issuing_one() {
    let (staff, _, sink, _, s) = app(true);
    let page = send(&staff, "GET", "/login", &[], String::new()).await;
    assert!(page.body.contains("Sign in with passkey") && !page.body.contains("action=\"/login\""));
    let proof = page.body.split("data-csrf=\"").nth(1).unwrap().split('"').next().unwrap();
    let headers = [("origin", ORIGIN), ("cookie", page.cookies[0].as_str()), ("x-csrf-token", proof)];
    let member = send(&staff, "POST", "/login", &headers, "email=ada%40example.invalid".into()).await;
    let unknown = send(&staff, "POST", "/login", &headers, "email=ghost%40example.invalid".into()).await;
    assert_eq!((member.status, &member.body), (unknown.status, &unknown.body));
    assert_eq!(member.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(count(&s.data, "SELECT COUNT(*) FROM login_transactions"), 0);
    assert!(sink.deliveries().is_empty());
}

/// One running service follows the shared file: codes and queued notices start
/// when mail is turned on, and stop when the file is unsafe.
#[tokio::test]
async fn a_changed_mail_file_needs_no_restart() {
    let mut s = setup();
    let path = s.data.parent().unwrap().join("mail.json");
    let write = |text: &str, mode| {
        std::fs::write(&path, text).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    write("\"disabled\"", 0o600);
    let mail = Arc::new(FirmMail::auth(MailSource::File(path.clone())));
    let started = s.store.start_login("ada@example.invalid", PEER).unwrap();
    s.store.verify_code(&started.transaction_id, &started.csrf_token, &started.code.unwrap()).unwrap();
    let mut worker = NoticeWorker::new(Store::open(&s.data, s.clock.clone()).unwrap(), mail.clone());
    let browser = router::Browser::new(Store::open(&s.data, s.clock.clone()).unwrap(), ORIGIN.into(), RP_ID.into(), mail).unwrap();
    let staff = router::staff_routes(browser);
    let offers_codes = async || send(&staff, "GET", "/login", &[], String::new()).await.body.contains("action=\"/login\"");
    let attempts = || count(&s.data, "SELECT COALESCE(SUM(attempts), 0) FROM notices");

    assert!(!offers_codes().await);
    assert_eq!(worker.run_due().unwrap(), Default::default());
    assert_eq!(attempts(), 0, "a notice waits while mail is off");

    // The executable refuses every message, so the attempt shows that it was used.
    let refuses = r#"{"executable":"/bin/false"}"#;
    write(refuses, 0o644);
    assert!(!offers_codes().await);
    assert_eq!(worker.run_due().unwrap(), Default::default());
    write(refuses, 0o600);
    assert!(offers_codes().await);
    assert_eq!(worker.run_due().unwrap().failed, 1);
    assert_eq!(attempts(), 1);
}

// ---- command ----

fn config(root: &Path, staff: bool) -> PathBuf {
    let mut value = serde_json::json!({
        "server_address": ORIGIN, "rp_id": RP_ID, "allowed_origins": [ORIGIN], "tls": "reverse_proxy",
        "bind_address": "127.0.0.1:0", "data_directory": root.join("data"), "email_delivery": "disabled",
    });
    if staff {
        value["staff_bind_address"] = "127.0.0.1:0".into();
    }
    let path = root.join("config.json");
    std::fs::write(&path, value.to_string()).unwrap();
    path
}

fn link_command(config: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_auth-server")).args(["bootstrap-link", "--config"]).arg(config).output().unwrap()
}

#[test]
fn command_prints_a_working_link_only_while_first_sign_in_is_open() {
    let root = temp_root();
    let path = config(root.path(), true);
    // Before setup it refuses and creates nothing, so setup still works.
    assert!(!link_command(&path).status.success());
    assert!(!root.path().join("data").exists());
    let data = root.path().join("data");
    // The command uses the system clock, so the store must too.
    let clock = Arc::new(linchpin_auth_server::clock::SystemClock);
    let mut store = Store::open(&data, clock).unwrap();
    store.bootstrap("ada@example.invalid", "Ada").unwrap();
    // The store stays open here, as it does under a running server.
    let output = link_command(&path);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let link = String::from_utf8(output.stdout).unwrap();
    let token = link.trim().strip_prefix("https://auth.example.invalid/bootstrap#").unwrap();
    assert!(!String::from_utf8_lossy(&output.stderr).contains(token));
    let started = store.start_bootstrap(&webauthn(), token, PEER).unwrap();
    finish(&mut store, &started, 1).unwrap();
    let closed = link_command(&path);
    assert!(!closed.status.success() && closed.stdout.is_empty());

    // Without the staff listener nothing would serve the page.
    let without = link_command(&config(root.path(), false));
    assert!(!without.status.success() && String::from_utf8_lossy(&without.stderr).contains("staff_bind_address"));
}

#[test]
fn host_recovery_revokes_old_access_and_registers_once_without_email() {
    let mut s = setup();
    let old = s.store.create_bootstrap_link().unwrap();
    let first = s.store.start_bootstrap(&webauthn(), &old, PEER).unwrap();
    let session = finish(&mut s.store, &first, 1).unwrap();
    let recovery = s.store.create_host_recovery_link().unwrap();
    assert!(s.store.active_session(&session.token).unwrap().is_none());
    assert_eq!(count(&s.data, "SELECT COUNT(*) FROM passkeys WHERE revoked = 0"), 0);
    assert!(refused(s.store.start_bootstrap(&webauthn(), &"0".repeat(64), PEER)));
    let started = s.store.start_bootstrap(&webauthn(), &recovery, PEER).unwrap();
    let renewed = finish(&mut s.store, &started, 2).unwrap();
    assert_eq!(renewed.user_id, s.admin);
    assert!(s.store.active_session(&renewed.token).unwrap().is_some());
    assert!(refused(s.store.start_bootstrap(&webauthn(), &recovery, PEER)));
    assert_eq!(
        count(
            &s.data,
            "SELECT COUNT(*) FROM audit_events WHERE event IN ('host_recovery_link_created', 'host_recovery_link_used') AND severity = 'high'"
        ),
        2
    );
    assert!(matches!(s.store.create_bootstrap_link(), Err(AuthError::BootstrapClosed)));
}

#[test]
fn host_recovery_requires_one_active_admin_and_replacement_invalidates_old_link() {
    let mut s = setup();
    let first = s.store.create_host_recovery_link().unwrap();
    let old_ceremony = s.store.start_bootstrap(&webauthn(), &first, PEER).unwrap();
    let second = s.store.create_host_recovery_link().unwrap();
    assert!(refused(s.store.start_bootstrap(&webauthn(), &first, PEER)));
    assert!(refused(finish(&mut s.store, &old_ceremony, 1)));
    rusqlite::Connection::open(s.data.join("auth.db")).unwrap().execute(
        "INSERT INTO users (id, firm_id, email, display_name, active, is_admin, created_at) VALUES ('other', 'firm', 'other@example.invalid', 'Other', 1, 1, 0)", [],
    ).unwrap();
    assert!(matches!(s.store.create_host_recovery_link(), Err(AuthError::RecoveryNotReady)));
    assert!(refused(s.store.start_bootstrap(&webauthn(), &second, PEER)));
}

#[test]
fn host_recovery_audit_failure_rolls_back_revocation() {
    let mut s = setup();
    let token = s.store.create_bootstrap_link().unwrap();
    let started = s.store.start_bootstrap(&webauthn(), &token, PEER).unwrap();
    let session = finish(&mut s.store, &started, 1).unwrap();
    rusqlite::Connection::open(s.data.join("auth.db")).unwrap().execute_batch(
        "CREATE TRIGGER reject_host_recovery BEFORE INSERT ON audit_events WHEN NEW.event = 'host_recovery_link_created' BEGIN SELECT RAISE(ABORT, 'audit unavailable'); END;",
    ).unwrap();
    assert!(s.store.create_host_recovery_link().is_err());
    assert!(s.store.active_session(&session.token).unwrap().is_some());
    assert_eq!(count(&s.data, "SELECT COUNT(*) FROM passkeys WHERE revoked = 0"), 1);
}

#[test]
fn host_recovery_command_works_on_an_existing_signed_in_store() {
    let root = temp_root();
    let path = config(root.path(), true);
    let mut store = Store::open(&root.path().join("data"), Arc::new(linchpin_auth_server::clock::SystemClock)).unwrap();
    store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let first = store.create_bootstrap_link().unwrap();
    let started = store.start_bootstrap(&webauthn(), &first, PEER).unwrap();
    let old_session = finish(&mut store, &started, 1).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_auth-server")).args(["recover-admin", "--config"]).arg(path).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let link = String::from_utf8(output.stdout).unwrap();
    let token = link.trim().strip_prefix("https://auth.example.invalid/bootstrap#").unwrap();
    assert!(!String::from_utf8_lossy(&output.stderr).contains(token));
    assert!(store.active_session(&old_session.token).unwrap().is_none());
    let started = store.start_bootstrap(&webauthn(), token, PEER).unwrap();
    assert!(finish(&mut store, &started, 2).is_ok());
}
