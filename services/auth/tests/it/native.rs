//! #186 desktop loopback flow: code bindings and single use, S256, exchange
//! atomicity, refresh rotation/grace/reuse revocation, family cap, disable and
//! revoke races, browser device revocation, notices and the fixed JSON wire.
//! Synthetic identities, temporary storage, injected time.

use super::*;
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use base64::Engine as _;
use linchpin_auth_server::{
    mail::{self, FakeSink, MailTransport},
    router,
    store::native::{self, DeviceTokens},
    store::notice::NoticeWorker,
};
use sha2::{Digest, Sha256};
use std::net::{IpAddr, Ipv4Addr};
use tower::ServiceExt;

const ORIGIN: &str = "https://auth.example.invalid";
const URI: &str = "http://127.0.0.1:49152/callback";
const STATE: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const VERIFIER: &str = "2222222222222222222222222222222222222222222222222222222222222222";

fn challenge(verifier: &str) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

struct H {
    store: Store,
    clock: Arc<ManualClock>,
    _dir: tempfile::TempDir,
    data: PathBuf,
}

fn harness() -> H {
    let dir = temp_root();
    let data = dir.path().join("data");
    let clock = Arc::new(ManualClock::new(T0));
    let mut store = Store::open(&data, clock.clone()).unwrap();
    store.bootstrap("ada@example.invalid", "Ada").unwrap();
    H { store, clock, _dir: dir, data }
}

fn session(store: &mut Store, email: &str) -> (String, String) {
    let started = store.start_login(email, IpAddr::V4(Ipv4Addr::new(10, 9, 0, 1))).unwrap();
    let s = store.verify_code(&started.transaction_id, &started.csrf_token, &started.code.unwrap()).unwrap();
    (s.token, s.csrf_token)
}

fn authorize(h: &mut H) -> (String, String, String) {
    let (token, csrf) = session(&mut h.store, "ada@example.invalid");
    let code = h.store.native_authorize(&token, &csrf, URI, STATE, &challenge(VERIFIER)).unwrap();
    (code, token, csrf)
}

fn exchange(h: &mut H) -> DeviceTokens {
    let (code, ..) = authorize(h);
    h.store.native_exchange(&code, STATE, URI, VERIFIER, "Ada laptop").unwrap()
}

fn raw(data: &Path) -> rusqlite::Connection {
    rusqlite::Connection::open(data.join("auth.db")).unwrap()
}

fn count(data: &Path, sql: &str) -> i64 {
    raw(data).query_row(sql, [], |r| r.get(0)).unwrap()
}

#[test]
fn loopback_uri_validation_is_exact() {
    for good in ["http://127.0.0.1:1/callback", "http://[::1]:65535/callback", URI] {
        assert!(native::is_loopback_redirect(good), "{good}");
    }
    for bad in [
        "http://localhost:49152/callback",
        "https://127.0.0.1:49152/callback",
        "http://127.0.0.1/callback",
        "http://127.0.0.1:0/callback",
        "http://127.0.0.1:065/callback",
        "http://127.0.0.1:65536/callback",
        "http://127.0.0.1:49152/callback?x=1",
        "http://127.0.0.1:49152/callback#f",
        "http://127.0.0.1:49152/other",
        "http://u@127.0.0.1:49152/callback",
        "http://127.0.0.2:49152/callback",
        "http://127.1:49152/callback",
        "http://%31%32%37.0.0.1:49152/callback",
        "http://[::ffff:127.0.0.1]:49152/callback",
        "http://evil.example/callback",
    ] {
        assert!(!native::is_loopback_redirect(bad), "{bad}");
    }
}

#[test]
fn authorize_requires_live_session_csrf_and_valid_bindings() {
    let mut h = harness();
    let (token, csrf) = session(&mut h.store, "ada@example.invalid");
    let c = challenge(VERIFIER);
    assert!(matches!(h.store.native_authorize(&token, "wrong", URI, STATE, &c), Err(AuthError::NotAuthorized)));
    assert!(matches!(h.store.native_authorize(&token, &csrf, "http://localhost:1/callback", STATE, &c), Err(AuthError::InvalidRequest)));
    assert!(matches!(h.store.native_authorize(&token, &csrf, URI, "short", &c), Err(AuthError::InvalidRequest)));
    assert!(matches!(h.store.native_authorize(&token, &csrf, URI, STATE, "plain"), Err(AuthError::InvalidRequest)));
    assert_eq!(count(&h.data, "SELECT COUNT(*) FROM native_codes"), 0);
    assert!(h.store.native_authorize(&token, &csrf, URI, STATE, &c).is_ok());
}

#[test]
fn bad_bindings_do_not_consume_the_code_and_it_is_single_use() {
    let mut h = harness();
    let (code, ..) = authorize(&mut h);
    let other = "3333333333333333333333333333333333333333333333333333333333333333";
    assert!(matches!(h.store.native_exchange(&code, other, URI, VERIFIER, "x"), Err(AuthError::ChallengeRejected)));
    assert!(matches!(h.store.native_exchange(&code, STATE, "http://127.0.0.1:49153/callback", VERIFIER, "x"), Err(AuthError::ChallengeRejected)));
    assert!(matches!(h.store.native_exchange(&code, STATE, URI, other, "x"), Err(AuthError::ChallengeRejected)));
    assert!(matches!(h.store.native_exchange(&code, STATE, URI, VERIFIER, "\u{7}"), Err(AuthError::InvalidRequest)));
    assert_eq!(count(&h.data, "SELECT COUNT(*) FROM devices"), 0);
    let pair = h.store.native_exchange(&code, STATE, URI, VERIFIER, "Ada laptop").unwrap();
    assert_eq!(pair.access_expires_at, T0 + 600);
    assert!(matches!(h.store.native_exchange(&code, STATE, URI, VERIFIER, "again"), Err(AuthError::ChallengeRejected)));
    assert_eq!(count(&h.data, "SELECT COUNT(*) FROM devices"), 1);
}

#[test]
fn code_expires_after_120_seconds() {
    let mut h = harness();
    let (code, ..) = authorize(&mut h);
    h.clock.advance(120);
    assert!(matches!(h.store.native_exchange(&code, STATE, URI, VERIFIER, "x"), Err(AuthError::Expired)));
}

#[test]
fn concurrent_exchanges_create_exactly_one_device() {
    let mut h = harness();
    let (code, ..) = authorize(&mut h);
    let handles: Vec<_> = (0..6)
        .map(|_| {
            let (data, clock, code) = (h.data.clone(), h.clock.clone(), code.clone());
            std::thread::spawn(move || Store::open(&data, clock).unwrap().native_exchange(&code, STATE, URI, VERIFIER, "race").is_ok())
        })
        .collect();
    let wins = handles.into_iter().map(|h| h.join().unwrap()).filter(|won| *won).count();
    assert_eq!(wins, 1);
    assert_eq!(count(&h.data, "SELECT COUNT(*) FROM devices"), 1);
}

#[test]
fn exchange_stores_only_hashes_and_queues_a_labelled_notice() {
    let mut h = harness();
    let pair = exchange(&mut h);
    let conn = raw(&h.data);
    for token in [&pair.access_token, &pair.refresh_token] {
        let found: i64 = conn.query_row("SELECT COUNT(*) FROM device_tokens WHERE hash = ?1", [token], |r| r.get(0)).unwrap();
        assert_eq!(found, 0, "plaintext token must not be stored");
    }
    assert!(!format!("{pair:?}").contains(&pair.refresh_token));
    let label: String = conn.query_row("SELECT device_label FROM notices WHERE event = 'new_device'", [], |r| r.get(0)).unwrap();
    assert_eq!(label, "Ada laptop");
    let sink = Arc::new(FakeSink::new());
    let mut worker = NoticeWorker::new(Store::open(&h.data, h.clock.clone()).unwrap(), sink.clone());
    worker.run_due().unwrap();
    assert!(sink.deliveries().iter().any(|(_, m)| m.contains("\"Ada laptop\"") && !m.contains(&pair.access_token)));
    assert!(mail::new_device_message("ada@example.invalid", "a\nBcc: x", T0).is_err());
}

#[test]
fn session_checks_expiry_revocation_and_membership() {
    let mut h = harness();
    let pair = exchange(&mut h);
    let principal = h.store.native_session(&pair.access_token).unwrap();
    assert_eq!((principal.device_id.as_str(), principal.display_name.as_str()), (pair.device_id.as_str(), "Ada"));
    assert!(matches!(h.store.native_session(&pair.refresh_token), Err(AuthError::ChallengeRejected)));
    h.clock.advance(600);
    assert!(matches!(h.store.native_session(&pair.access_token), Err(AuthError::Expired)));
}

#[test]
fn rotation_grace_and_reuse_revocation() {
    let mut h = harness();
    let first = exchange(&mut h);
    let second = h.store.native_refresh(&first.refresh_token).unwrap();
    assert_ne!(second.refresh_token, first.refresh_token);
    // Lost response: inside 30 s with an unused successor, the same pair returns.
    h.clock.advance(30);
    let retry = h.store.native_refresh(&first.refresh_token).unwrap();
    assert_eq!((retry.access_token.as_str(), retry.refresh_token.as_str()), (second.access_token.as_str(), second.refresh_token.as_str()));
    // Once the successor is used, replay of the old token revokes the device.
    let third = h.store.native_refresh(&second.refresh_token).unwrap();
    assert!(matches!(h.store.native_refresh(&first.refresh_token), Err(AuthError::DeviceRevoked)));
    assert!(matches!(h.store.native_session(&third.access_token), Err(AuthError::DeviceRevoked)));
    assert!(matches!(h.store.native_refresh(&third.refresh_token), Err(AuthError::DeviceRevoked)));
    assert_eq!(count(&h.data, "SELECT COUNT(*) FROM device_tokens WHERE successor_sealed IS NOT NULL"), 0);
}

#[test]
fn reuse_after_grace_revokes_even_with_unused_successor() {
    let mut h = harness();
    let first = exchange(&mut h);
    let second = h.store.native_refresh(&first.refresh_token).unwrap();
    h.clock.advance(31);
    assert!(matches!(h.store.native_refresh(&first.refresh_token), Err(AuthError::DeviceRevoked)));
    assert!(matches!(h.store.native_session(&second.access_token), Err(AuthError::DeviceRevoked)));
}

#[test]
fn refresh_expires_and_family_is_capped_at_90_days() {
    let mut h = harness();
    let mut pair = exchange(&mut h);
    for _ in 0..3 {
        h.clock.advance(29 * 86_400);
        pair = h.store.native_refresh(&pair.refresh_token).unwrap();
    }
    assert!(pair.access_expires_at <= T0 + 90 * 86_400);
    h.clock.advance(3 * 86_400 + 1);
    assert!(matches!(h.store.native_refresh(&pair.refresh_token), Err(AuthError::Expired)));
    let mut h = harness();
    let pair = exchange(&mut h);
    h.clock.advance(30 * 86_400);
    assert!(matches!(h.store.native_refresh(&pair.refresh_token), Err(AuthError::Expired)));
}

#[test]
fn revoke_works_with_expired_access_and_is_idempotent() {
    let mut h = harness();
    let pair = exchange(&mut h);
    h.clock.advance(3600);
    h.store.native_revoke(&pair.refresh_token).unwrap();
    h.store.native_revoke(&pair.refresh_token).unwrap();
    assert!(matches!(h.store.native_refresh(&pair.refresh_token), Err(AuthError::DeviceRevoked)));
    assert!(matches!(h.store.native_revoke(VERIFIER), Err(AuthError::ChallengeRejected)));
}

#[test]
fn disable_revokes_codes_and_devices_and_reenable_restores_none() {
    let mut h = harness();
    let (admin, admin_csrf) = session(&mut h.store, "ada@example.invalid");
    let bob = h.store.create_user(ActorProof::Browser { token: &admin, csrf: &admin_csrf }, "bob@example.invalid", "Bob", false).unwrap();
    let (bt, bc) = session(&mut h.store, "bob@example.invalid");
    let code = h.store.native_authorize(&bt, &bc, URI, STATE, &challenge(VERIFIER)).unwrap();
    let other = h.store.native_authorize(&bt, &bc, URI, VERIFIER, &challenge(STATE)).unwrap();
    let pair = h.store.native_exchange(&code, STATE, URI, VERIFIER, "Bob desktop").unwrap();
    h.store.set_user_active(ActorProof::Browser { token: &admin, csrf: &admin_csrf }, &bob.id, false).unwrap();
    assert!(matches!(h.store.native_session(&pair.access_token), Err(AuthError::AccountDisabled)));
    assert!(matches!(h.store.native_refresh(&pair.refresh_token), Err(AuthError::AccountDisabled)));
    assert!(matches!(h.store.native_exchange(&other, VERIFIER, URI, VERIFIER, "wrong proof"), Err(AuthError::ChallengeRejected)));
    assert!(matches!(h.store.native_exchange(&other, VERIFIER, URI, STATE, "late"), Err(AuthError::AccountDisabled)));
    h.store.set_user_active(ActorProof::Browser { token: &admin, csrf: &admin_csrf }, &bob.id, true).unwrap();
    assert!(matches!(h.store.native_exchange(&other, VERIFIER, URI, STATE, "late"), Err(AuthError::ChallengeRejected)));
    assert!(matches!(h.store.native_refresh(&pair.refresh_token), Err(AuthError::DeviceRevoked)));
    assert_eq!(count(&h.data, "SELECT COUNT(*) FROM devices WHERE revoked = 0"), 0);
}

#[test]
fn native_staff_directory_requires_active_admin_and_pages_without_duplicates() {
    let mut h = harness();
    let (admin, csrf) = session(&mut h.store, "ada@example.invalid");
    // A pre-limit installation may already have more than ten members; its directory
    // remains readable and paginated without deactivating existing users.
    let conn = raw(&h.data);
    for i in 0..35 {
        conn.execute(
            "INSERT INTO users (id, firm_id, email, display_name, active, is_admin, created_at) VALUES (?1, 'firm', ?2, 'Synthetic person', 1, 0, ?3)",
            rusqlite::params![linchpin_auth_server::ids::random_id().unwrap(), format!("person{i}@example.invalid"), T0],
        ).unwrap();
    }
    drop(conn);
    let admin_device = exchange(&mut h);
    let mut after = String::new();
    let mut seen = Vec::new();
    loop {
        let (page, next) = h.store.native_staff_directory(&admin_device.access_token, &after).unwrap();
        assert!(page.iter().all(|(id, _, _)| id > &after));
        seen.extend(page.into_iter().map(|(id, _, _)| id));
        match next {
            Some(cursor) => after = cursor,
            None => break,
        }
    }
    assert_eq!(seen.len(), h.store.list_users().unwrap().len());
    assert!(seen.windows(2).all(|pair| pair[0] < pair[1]));
    let (member, member_csrf) = session(&mut h.store, "person0@example.invalid");
    let code = h.store.native_authorize(&member, &member_csrf, URI, STATE, &challenge(VERIFIER)).unwrap();
    let member_device = h.store.native_exchange(&code, STATE, URI, VERIFIER, "Synthetic device").unwrap();
    assert!(matches!(h.store.native_staff_directory(&member_device.access_token, ""), Err(AuthError::NotAuthorized)));
    let member_id = h.store.native_session(&member_device.access_token).unwrap().user_id;
    h.store.set_user_active(ActorProof::Browser { token: &admin, csrf: &csrf }, &member_id, false).unwrap();
    let mut after = String::new();
    loop {
        let (page, next) = h.store.native_staff_directory(&admin_device.access_token, &after).unwrap();
        assert!(page.iter().all(|(id, _, _)| id != &member_id));
        match next {
            Some(cursor) => after = cursor,
            None => break,
        }
    }
    assert!(matches!(
        h.store.set_user_active(ActorProof::Browser { token: &admin, csrf: &csrf }, &member_id, true),
        Err(AuthError::StaffLimitReached)
    ));
    assert_eq!(h.store.list_users().unwrap().iter().filter(|user| user.active).count(), seen.len() - 1);
    h.store.native_revoke(&admin_device.refresh_token).unwrap();
    assert!(matches!(h.store.native_staff_directory(&admin_device.access_token, ""), Err(AuthError::DeviceRevoked)));
}

#[test]
fn browser_device_revocation_is_owner_or_admin_only() {
    let mut h = harness();
    let (admin, admin_csrf) = session(&mut h.store, "ada@example.invalid");
    h.store.create_user(ActorProof::Browser { token: &admin, csrf: &admin_csrf }, "bob@example.invalid", "Bob", false).unwrap();
    let pair = exchange(&mut h);
    let (bt, bc) = session(&mut h.store, "bob@example.invalid");
    assert!(matches!(h.store.revoke_device(&bt, &bc, &pair.device_id), Err(AuthError::DeviceNotFound)));
    assert!(matches!(h.store.revoke_device(&admin, "bad", &pair.device_id), Err(AuthError::NotAuthorized)));
    let owner = h.store.native_session(&pair.access_token).unwrap().user_id;
    assert_eq!(h.store.list_devices_for(&owner).unwrap().len(), 1);
    h.store.revoke_device(&admin, &admin_csrf, &pair.device_id).unwrap();
    assert!(matches!(h.store.native_session(&pair.access_token), Err(AuthError::DeviceRevoked)));
    assert!(h.store.list_all_devices().unwrap().is_empty());
}

// ---- HTTP wire ----

fn http() -> (Router, Arc<FakeSink>, tempfile::TempDir, PathBuf, Arc<ManualClock>) {
    let dir = temp_root();
    let data = dir.path().join("data");
    let clock = Arc::new(ManualClock::new(T0));
    let mut store = Store::open(&data, clock.clone()).unwrap();
    store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let sink = Arc::new(FakeSink::new());
    let transport: Arc<dyn MailTransport> = sink.clone();
    (router::routes(router::Browser::new(store, ORIGIN.into(), "example.invalid".into(), transport).unwrap()), sink, dir, data, clock)
}

async fn call(router: &Router, request: Request<Body>) -> (StatusCode, String) {
    let mut request = request;
    request.extensions_mut().insert(axum::extract::ConnectInfo(std::net::SocketAddr::from(([10, 8, 0, 1], 4000))));
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    (status, String::from_utf8(to_bytes(response.into_body(), 1 << 20).await.unwrap().to_vec()).unwrap())
}

fn json(path: &str, body: &str) -> Request<Body> {
    Request::builder().method("POST").uri(path).header(header::CONTENT_TYPE, "application/json").body(Body::from(body.to_owned())).unwrap()
}

fn query() -> String {
    format!("/native/authorize?redirect_uri=http%3A%2F%2F127.0.0.1%3A49152%2Fcallback&state={STATE}&code_challenge={}", challenge(VERIFIER))
}

#[tokio::test]
async fn get_never_issues_and_signed_out_get_continues_to_sign_in() {
    let (router, _, _dir, data, _) = http();
    let (status, body) = call(&router, Request::get(query()).body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("data-redirect=\"/native/authorize?redirect_uri="), "sign-in forms must continue to the request");
    let (status, _) =
        call(&router, Request::get("/native/authorize?redirect_uri=http%3A%2F%2Flocalhost%3A1%2Fcallback").body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(count(&data, "SELECT COUNT(*) FROM native_codes"), 0);
}

#[tokio::test]
async fn authorize_post_requires_origin_and_csrf() {
    let (router, _, _dir, data, clock) = http();
    let mut store = Store::open(&data, clock).unwrap();
    let (token, csrf) = session(&mut store, "ada@example.invalid");
    let body = format!("redirect_uri=http%3A%2F%2F127.0.0.1%3A49152%2Fcallback&state={STATE}&code_challenge={}", challenge(VERIFIER));
    let post = |origin: &str, csrf: &str| {
        Request::post("/native/authorize")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::COOKIE, format!("__Host-auth-session={token}"))
            .header("origin", origin)
            .header("x-csrf-token", csrf)
            .body(Body::from(body.clone()))
            .unwrap()
    };
    assert_eq!(call(&router, post("https://evil.example", &csrf)).await.0, StatusCode::FORBIDDEN);
    assert_eq!(call(&router, post(ORIGIN, "wrong")).await.0, StatusCode::FORBIDDEN);
    assert_eq!(count(&data, "SELECT COUNT(*) FROM native_codes"), 0);
    let (status, target) = call(&router, post(ORIGIN, &csrf)).await;
    assert_eq!(status, StatusCode::OK);
    let code = target.strip_prefix(&format!("{URI}?code=")).unwrap()[..64].to_owned();
    assert!(target.ends_with(&format!("&state={STATE}")));

    let exchange =
        format!(r#"{{"code":"{code}","state":"{STATE}","redirect_uri":"{URI}","code_verifier":"{VERIFIER}","device_name":"Ada laptop","extra":1}}"#);
    assert_eq!(call(&router, json("/native/exchange", &exchange)).await, (StatusCode::BAD_REQUEST, r#"{"error":"invalid_request"}"#.into()));
    let exchange = exchange.replace(r#","extra":1"#, "");
    let (status, reply) = call(&router, json("/native/exchange", &exchange)).await;
    assert_eq!(status, StatusCode::OK);
    let pair: serde_json::Value = serde_json::from_str(&reply).unwrap();
    let keys: Vec<_> = pair.as_object().unwrap().keys().cloned().collect();
    assert_eq!(keys.len(), 4);
    let access = pair["access_token"].as_str().unwrap();
    let refresh = pair["refresh_token"].as_str().unwrap();
    let (status, who) =
        call(&router, Request::get("/native/session").header("authorization", format!("Bearer {access}")).body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert!(who.contains("\"display_name\":\"Ada\""));
    let (status, rotated) = call(&router, json("/native/refresh", &format!(r#"{{"refresh_token":"{refresh}"}}"#))).await;
    assert_eq!(status, StatusCode::OK);
    let rotated: serde_json::Value = serde_json::from_str(&rotated).unwrap();
    let next = rotated["refresh_token"].as_str().unwrap();
    assert_eq!(call(&router, json("/native/revoke", &format!(r#"{{"refresh_token":"{next}"}}"#))).await, (StatusCode::NO_CONTENT, String::new()));
    assert_eq!(call(&router, json("/native/refresh", &format!(r#"{{"refresh_token":"{next}"}}"#))).await.1, r#"{"error":"device_revoked"}"#);
    assert_eq!(call(&router, json("/native/refresh", &format!(r#"{{"refresh_token":"{VERIFIER}"}}"#))).await.1, r#"{"error":"rejected"}"#);
}

#[test]
fn refresh_retry_grace_never_extends_the_family_lifetime() {
    let mut h = harness();
    let mut pair = exchange(&mut h);
    for _ in 0..3 {
        h.clock.advance(29 * 86_400);
        pair = h.store.native_refresh(&pair.refresh_token).unwrap();
    }
    h.clock.advance(3 * 86_400 - 10);
    let successor = h.store.native_refresh(&pair.refresh_token).unwrap();
    h.clock.advance(15);
    assert!(matches!(h.store.native_refresh(&pair.refresh_token), Err(AuthError::Expired)));
    assert!(matches!(h.store.native_session(&successor.access_token), Err(AuthError::Expired)));
}

#[tokio::test]
async fn starting_again_keeps_the_native_request_and_resets_stale_email_state() {
    let (router, _, _dir, data, _) = http();
    let stale = format!("__Host-auth-preauth={}.{}", "a".repeat(32), STATE);
    let request = Request::get(query()).header(header::COOKIE, &stale).body(Body::empty()).unwrap();
    let (status, body) = call(&router, request).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("id=\"code\""));
    let restart = body
        .split("<a ")
        .find(|part| part.contains("Start again"))
        .unwrap()
        .split("href=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .replace("&amp;", "&");
    assert!(restart.starts_with("/native/authorize?"));
    assert!(restart.contains("restart=1"));
    let request = Request::get(restart).header(header::COOKIE, &stale).body(Body::empty()).unwrap();
    let (status, body) = call(&router, request).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("id=\"email\""));
    assert!(!body.contains("id=\"code\""));
    assert!(body.contains("data-redirect=\"/native/authorize?redirect_uri="));
    assert_eq!(count(&data, "SELECT COUNT(*) FROM native_codes"), 0);
}

#[test]
fn disable_racing_refresh_leaves_no_usable_successor() {
    let mut h = harness();
    let (admin, csrf) = session(&mut h.store, "ada@example.invalid");
    let bob = h.store.create_user(ActorProof::Browser { token: &admin, csrf: &csrf }, "bob@example.invalid", "Bob", false).unwrap();
    let (token, proof) = session(&mut h.store, "bob@example.invalid");
    let code = h.store.native_authorize(&token, &proof, URI, STATE, &challenge(VERIFIER)).unwrap();
    let pair = h.store.native_exchange(&code, STATE, URI, VERIFIER, "Bob desktop").unwrap();
    let mut disabling = Store::open(&h.data, h.clock.clone()).unwrap();
    let mut rotating = Store::open(&h.data, h.clock.clone()).unwrap();
    let gate = Arc::new(std::sync::Barrier::new(2));
    let g = gate.clone();
    let disabled = std::thread::spawn(move || {
        g.wait();
        disabling.set_user_active(ActorProof::Browser { token: &admin, csrf: &csrf }, &bob.id, false)
    });
    let g = gate.clone();
    let refreshed = std::thread::spawn(move || {
        g.wait();
        rotating.native_refresh(&pair.refresh_token)
    });
    disabled.join().unwrap().unwrap();
    match refreshed.join().unwrap() {
        Ok(pair) => {
            assert!(matches!(h.store.native_session(&pair.access_token), Err(AuthError::AccountDisabled)));
            assert!(matches!(h.store.native_refresh(&pair.refresh_token), Err(AuthError::AccountDisabled)));
        }
        Err(error) => assert!(matches!(error, AuthError::AccountDisabled)),
    }
    assert_eq!(count(&h.data, "SELECT COUNT(*) FROM devices WHERE revoked = 0"), 0);
    assert_eq!(count(&h.data, "SELECT COUNT(*) FROM device_tokens WHERE successor_sealed IS NOT NULL"), 0);
}

#[test]
fn device_revocation_racing_refresh_leaves_no_usable_successor() {
    let mut h = harness();
    let pair = exchange(&mut h);
    let refresh = pair.refresh_token.clone();
    let mut revoking = Store::open(&h.data, h.clock.clone()).unwrap();
    let mut rotating = Store::open(&h.data, h.clock.clone()).unwrap();
    let gate = Arc::new(std::sync::Barrier::new(2));
    let g = gate.clone();
    let revoked = std::thread::spawn(move || {
        g.wait();
        revoking.native_revoke(&refresh)
    });
    let g = gate.clone();
    let refreshed = std::thread::spawn(move || {
        g.wait();
        rotating.native_refresh(&pair.refresh_token)
    });
    revoked.join().unwrap().unwrap();
    match refreshed.join().unwrap() {
        Ok(pair) => {
            assert!(matches!(h.store.native_session(&pair.access_token), Err(AuthError::DeviceRevoked)));
            assert!(matches!(h.store.native_refresh(&pair.refresh_token), Err(AuthError::DeviceRevoked)));
        }
        Err(error) => assert!(matches!(error, AuthError::DeviceRevoked)),
    }
    assert_eq!(count(&h.data, "SELECT COUNT(*) FROM devices WHERE revoked = 0"), 0);
    assert_eq!(count(&h.data, "SELECT COUNT(*) FROM device_tokens WHERE successor_sealed IS NOT NULL"), 0);
}
