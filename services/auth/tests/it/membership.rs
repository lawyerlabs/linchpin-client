//! #184 membership administration: create, disable and re-enable. Store-level
//! tests prove in-transaction authorization, atomic session/challenge
//! revocation, the last-active-administrator invariant including a race, and
//! whole-mutation rollback on audit failure. The HTTP test proves the same
//! mutations are reachable only through a live administrator session, the exact
//! origin and the session CSRF token. All identities are synthetic and time is
//! injected.

use super::*;
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use linchpin_auth_server::{mail::FakeSink, router};
use std::{
    net::{IpAddr, SocketAddr},
    sync::Barrier,
    time::Duration,
};
use tower::ServiceExt;

const ORIGIN: &str = "https://auth.example.invalid";

/// A store, its data directory and the movable clock the lifetimes need.
struct MemberHarness {
    _dir: tempfile::TempDir,
    data: PathBuf,
    store: Store,
    clock: Arc<ManualClock>,
}

fn member_harness() -> MemberHarness {
    let dir = temp_root();
    let data = dir.path().join("data");
    let clock = Arc::new(ManualClock::new(T0));
    let store = Store::open(&data, clock.clone()).unwrap();
    MemberHarness { _dir: dir, data, store, clock }
}

fn raw(data: &Path) -> rusqlite::Connection {
    rusqlite::Connection::open(data.join("auth.db")).unwrap()
}

fn count(conn: &rusqlite::Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |row| row.get(0)).unwrap()
}

fn count_for(conn: &rusqlite::Connection, sql: &str, id: &str) -> i64 {
    conn.query_row(sql, [id], |row| row.get(0)).unwrap()
}

/// Creates a real browser session for `email` through the challenge core and
/// returns its bearer and CSRF values.
fn store_session(store: &mut Store, email: &str, host: u8) -> (String, String) {
    let started = store.start_login(email, IpAddr::from([10, 0, 0, host])).unwrap();
    let code = started.code.clone().expect("an active member receives a code");
    let session = store.verify_code(&started.transaction_id, &started.csrf_token, &code).unwrap();
    (session.token, session.csrf_token)
}

#[test]
fn create_disable_reenable_round_trip_records_fixed_audit() {
    let mut h = member_harness();
    let admin = h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let (token, csrf) = store_session(&mut h.store, "ada@example.invalid", 1);

    let staff = h.store.create_user(ActorProof::Browser { token: &token, csrf: &csrf }, "  Grace@Example.INVALID ", " Grace Hopper ", false).unwrap();
    assert_eq!(staff.email, "grace@example.invalid");
    assert_eq!(staff.display_name, "Grace Hopper");
    assert!(staff.active && !staff.is_admin);
    let second = h.store.create_user(ActorProof::Browser { token: &token, csrf: &csrf }, "bob@example.invalid", "Bob Admin", true).unwrap();
    assert!(second.active && second.is_admin);
    assert_eq!(h.store.counts().unwrap().users, 3);
    // The unique index, not a pre-check outside the transaction, decides a
    // duplicate after normalization.
    assert!(matches!(
        h.store.create_user(ActorProof::Browser { token: &token, csrf: &csrf }, "GRACE@example.invalid", "Other Grace", false),
        Err(AuthError::EmailInUse)
    ));
    assert_eq!(h.store.counts().unwrap().users, 3);

    h.store.set_user_active(ActorProof::Browser { token: &token, csrf: &csrf }, &staff.id, false).unwrap();
    let disabled = h.store.list_users().unwrap().into_iter().find(|user| user.id == staff.id).unwrap();
    assert!(!disabled.active);
    h.store.set_user_active(ActorProof::Browser { token: &token, csrf: &csrf }, &staff.id, true).unwrap();
    let enabled = h.store.list_users().unwrap().into_iter().find(|user| user.id == staff.id).unwrap();
    assert!(enabled.active);

    let conn = raw(&h.data);
    let rows: Vec<(String, String, Option<String>, Option<String>)> = conn
        .prepare(
            "SELECT event, outcome, actor_id, subject_id FROM audit_events \
             WHERE event IN ('user_created', 'user_disabled', 'user_reenabled') ORDER BY id",
        )
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    // Two creations, one disablement and one re-enablement.
    assert_eq!(rows.len(), 4);
    for (event, outcome, actor, subject) in &rows {
        assert_eq!(outcome, "succeeded");
        assert_eq!(actor.as_deref(), Some(admin.id.as_str()));
        assert!(subject.is_some());
        let label = format!("{event}{outcome}");
        assert!(!label.contains("grace") && !label.contains('@'), "audit labels stay fixed and secret-free");
    }
    let disabled_row = rows.iter().find(|row| row.0 == "user_disabled").unwrap();
    assert_eq!(disabled_row.3.as_deref(), Some(staff.id.as_str()));
}

#[test]
fn staff_capacity_counts_administrators_and_frees_a_seat_on_disablement() {
    let mut h = member_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let (token, csrf) = store_session(&mut h.store, "ada@example.invalid", 1);
    let mut members = Vec::new();
    for index in 0..9 {
        members.push(
            h.store
                .create_user(
                    ActorProof::Browser { token: &token, csrf: &csrf },
                    &format!("staff{index}@example.invalid"),
                    "Synthetic staff",
                    index == 0,
                )
                .unwrap(),
        );
    }
    assert!(matches!(
        h.store.create_user(ActorProof::Browser { token: &token, csrf: &csrf }, "extra@example.invalid", "Extra", false),
        Err(AuthError::StaffLimitReached)
    ));
    h.store.set_user_active(ActorProof::Browser { token: &token, csrf: &csrf }, &members[0].id, false).unwrap();
    let replacement = h.store.create_user(ActorProof::Browser { token: &token, csrf: &csrf }, "extra@example.invalid", "Extra", false).unwrap();
    assert!(matches!(
        h.store.set_user_active(ActorProof::Browser { token: &token, csrf: &csrf }, &members[0].id, true),
        Err(AuthError::StaffLimitReached)
    ));
    h.store.set_user_active(ActorProof::Browser { token: &token, csrf: &csrf }, &replacement.id, false).unwrap();
    h.store.set_user_active(ActorProof::Browser { token: &token, csrf: &csrf }, &members[0].id, true).unwrap();
    assert_eq!(h.store.list_users().unwrap().iter().filter(|user| user.active).count(), 10);
}

#[test]
fn concurrent_staff_additions_cannot_exceed_capacity() {
    let dir = temp_root();
    let data = dir.path().join("data");
    let clock = Arc::new(ManualClock::new(T0));
    let mut store = Store::open(&data, clock.clone()).unwrap();
    store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let (token, csrf) = store_session(&mut store, "ada@example.invalid", 1);
    for index in 0..8 {
        store
            .create_user(ActorProof::Browser { token: &token, csrf: &csrf }, &format!("staff{index}@example.invalid"), "Synthetic staff", false)
            .unwrap();
    }
    drop(store);
    let barrier = Arc::new(Barrier::new(2));
    let mut handles = Vec::new();
    for index in 0..2 {
        let (path, clock, barrier, token, csrf) = (data.clone(), clock.clone(), barrier.clone(), token.clone(), csrf.clone());
        handles.push(std::thread::spawn(move || {
            let mut store = Store::open(&path, clock).unwrap();
            barrier.wait();
            store.create_user(ActorProof::Browser { token: &token, csrf: &csrf }, &format!("racing{index}@example.invalid"), "Synthetic staff", false)
        }));
    }
    let outcomes: Vec<_> = handles.into_iter().map(|handle| handle.join().unwrap()).collect();
    assert_eq!(outcomes.iter().filter(|outcome| outcome.is_ok()).count(), 1);
    assert_eq!(outcomes.iter().filter(|outcome| matches!(outcome, Err(AuthError::StaffLimitReached))).count(), 1);
    assert_eq!(count(&raw(&data), "SELECT COUNT(*) FROM users WHERE active = 1"), 10);
}

#[test]
fn only_a_live_active_administrator_with_correct_csrf_can_mutate() {
    let mut h = member_harness();
    let admin = h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let (admin_token, admin_csrf) = store_session(&mut h.store, "ada@example.invalid", 1);
    let staff = h.store.create_user(ActorProof::Browser { token: &admin_token, csrf: &admin_csrf }, "grace@example.invalid", "Grace", false).unwrap();
    let (staff_token, staff_csrf) = store_session(&mut h.store, "grace@example.invalid", 2);

    // A live staff session is not an administrator.
    assert!(matches!(
        h.store.create_user(ActorProof::Browser { token: &staff_token, csrf: &staff_csrf }, "x@example.invalid", "X", false),
        Err(AuthError::NotAuthorized)
    ));
    assert!(matches!(
        h.store.set_user_active(ActorProof::Browser { token: &staff_token, csrf: &staff_csrf }, &staff.id, false),
        Err(AuthError::NotAuthorized)
    ));
    // Wrong CSRF, unknown bearer and empty bearer all fail closed.
    let wrong_csrf = "0".repeat(64);
    assert!(matches!(
        h.store.create_user(ActorProof::Browser { token: &admin_token, csrf: &wrong_csrf }, "x@example.invalid", "X", false),
        Err(AuthError::NotAuthorized)
    ));
    assert!(matches!(
        h.store.set_user_active(ActorProof::Browser { token: &admin_token, csrf: &wrong_csrf }, &staff.id, false),
        Err(AuthError::NotAuthorized)
    ));
    assert!(matches!(
        h.store.create_user(ActorProof::Browser { token: "unknown-token", csrf: &admin_csrf }, "x@example.invalid", "X", false),
        Err(AuthError::NotAuthorized)
    ));
    assert!(matches!(
        h.store.create_user(ActorProof::Browser { token: "", csrf: &admin_csrf }, "x@example.invalid", "X", false),
        Err(AuthError::NotAuthorized)
    ));
    assert_eq!(h.store.counts().unwrap().users, 2);

    // An administrator whose active flag was cleared loses authority even
    // while the session row itself is still live.
    let _second = h.store.create_user(ActorProof::Browser { token: &admin_token, csrf: &admin_csrf }, "bob@example.invalid", "Bob", true).unwrap();
    let conn = raw(&h.data);
    conn.execute("UPDATE users SET active = 0 WHERE id = ?1", [&admin.id]).unwrap();
    drop(conn);
    assert!(matches!(
        h.store.create_user(ActorProof::Browser { token: &admin_token, csrf: &admin_csrf }, "y@example.invalid", "Y", false),
        Err(AuthError::NotAuthorized)
    ));
    assert_eq!(h.store.counts().unwrap().users, 3);
}

#[test]
fn disabling_revokes_all_sessions_and_pending_challenges_and_reenable_restores_none() {
    let mut h = member_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let (admin_token, admin_csrf) = store_session(&mut h.store, "ada@example.invalid", 1);
    let staff = h.store.create_user(ActorProof::Browser { token: &admin_token, csrf: &admin_csrf }, "grace@example.invalid", "Grace", false).unwrap();
    let (token_a, _) = store_session(&mut h.store, "grace@example.invalid", 2);
    let (token_b, _) = store_session(&mut h.store, "grace@example.invalid", 3);
    let pending = h.store.start_login("grace@example.invalid", IpAddr::from([10, 0, 0, 4])).unwrap();
    let pending_code = pending.code.clone().unwrap();

    h.store.set_user_active(ActorProof::Browser { token: &admin_token, csrf: &admin_csrf }, &staff.id, false).unwrap();

    {
        let conn = raw(&h.data);
        assert_eq!(count_for(&conn, "SELECT active FROM users WHERE id = ?1", &staff.id), 0);
        assert_eq!(count_for(&conn, "SELECT COUNT(*) FROM sessions WHERE user_id = ?1 AND revoked = 1", &staff.id), 2);
        assert_eq!(count_for(&conn, "SELECT COUNT(*) FROM login_transactions WHERE user_id = ?1 AND consumed = 1", &staff.id), 3);
        assert_eq!(count_for(&conn, "SELECT COUNT(*) FROM login_transactions WHERE user_id = ?1 AND consumed = 0", &staff.id), 0);
    }
    // The retained sessions and challenge are dead at the store boundary.
    assert!(h.store.authorize_session(&token_a).unwrap().is_none());
    assert!(h.store.authorize_session(&token_b).unwrap().is_none());
    assert!(matches!(h.store.verify_code(&pending.transaction_id, &pending.csrf_token, &pending_code), Err(AuthError::ChallengeRejected)));

    h.store.set_user_active(ActorProof::Browser { token: &admin_token, csrf: &admin_csrf }, &staff.id, true).unwrap();
    // Re-enablement restores neither the revoked sessions nor the consumed challenge.
    assert!(h.store.authorize_session(&token_a).unwrap().is_none());
    assert!(h.store.authorize_session(&token_b).unwrap().is_none());
    assert!(matches!(h.store.verify_code(&pending.transaction_id, &pending.csrf_token, &pending_code), Err(AuthError::ChallengeRejected)));
    {
        let conn = raw(&h.data);
        assert_eq!(count_for(&conn, "SELECT active FROM users WHERE id = ?1", &staff.id), 1);
        assert_eq!(count_for(&conn, "SELECT COUNT(*) FROM sessions WHERE user_id = ?1 AND revoked = 1", &staff.id), 2);
        assert_eq!(count_for(&conn, "SELECT COUNT(*) FROM login_transactions WHERE user_id = ?1 AND consumed = 1", &staff.id), 3);
    }
    // A fresh sign-in after re-enablement works; the old credentials never do.
    h.clock.advance(3600);
    let (fresh, _) = store_session(&mut h.store, "grace@example.invalid", 5);
    assert_eq!(h.store.authorize_session(&fresh).unwrap().map(|session| session.user_id), Some(staff.id.clone()));
}

#[test]
fn last_active_administrator_cannot_be_disabled() {
    let mut h = member_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let (a_token, a_csrf) = store_session(&mut h.store, "ada@example.invalid", 1);
    let a = h.store.first_user().unwrap().unwrap();
    let b = h.store.create_user(ActorProof::Browser { token: &a_token, csrf: &a_csrf }, "bob@example.invalid", "Bob", true).unwrap();
    let (b_token, b_csrf) = store_session(&mut h.store, "bob@example.invalid", 2);

    // With two active administrators either may be disabled.
    h.store.set_user_active(ActorProof::Browser { token: &a_token, csrf: &a_csrf }, &a.id, false).unwrap();
    // The remaining one is now the last and must survive.
    assert!(matches!(h.store.set_user_active(ActorProof::Browser { token: &b_token, csrf: &b_csrf }, &b.id, false), Err(AuthError::LastActiveAdmin)));
    let conn = raw(&h.data);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM users WHERE is_admin = 1 AND active = 1"), 1);
    assert_eq!(count_for(&conn, "SELECT active FROM users WHERE id = ?1", &b.id), 1);
}

#[test]
fn racing_administrators_cannot_disable_the_final_active_administrator() {
    let dir = temp_root();
    let data = dir.path().join("data");
    let clock = Arc::new(ManualClock::new(T0));
    let mut store = Store::open(&data, clock.clone()).unwrap();
    store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let (a_token, a_csrf) = store_session(&mut store, "ada@example.invalid", 1);
    let a = store.first_user().unwrap().unwrap();
    let b = store.create_user(ActorProof::Browser { token: &a_token, csrf: &a_csrf }, "bob@example.invalid", "Bob", true).unwrap();
    let (b_token, b_csrf) = store_session(&mut store, "bob@example.invalid", 2);
    drop(store);

    let barrier = Arc::new(Barrier::new(2));
    let mut handles = Vec::new();
    for (token, csrf, target) in [(a_token, a_csrf, a.id), (b_token, b_csrf, b.id)] {
        let path = data.clone();
        let clock = clock.clone();
        let barrier = barrier.clone();
        handles.push(std::thread::spawn(move || {
            let mut store = Store::open(&path, clock).unwrap();
            barrier.wait();
            store.set_user_active(ActorProof::Browser { token: &token, csrf: &csrf }, &target, false)
        }));
    }
    let outcomes: Vec<_> = handles.into_iter().map(|handle| handle.join().unwrap()).collect();
    // Both administrators disable themselves. Serialization lets exactly one
    // commit; the loser re-reads the committed count and refuses.
    assert_eq!(outcomes.iter().filter(|outcome| outcome.is_ok()).count(), 1);
    assert_eq!(outcomes.iter().filter(|outcome| matches!(outcome, Err(AuthError::LastActiveAdmin))).count(), 1);
    let conn = raw(&data);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM users WHERE is_admin = 1 AND active = 1"), 1);
}

#[test]
fn audit_failure_rolls_back_creation_and_disablement_whole() {
    // Creation rolls back: the user insert and its audit row are one transaction.
    let mut creation = member_harness();
    creation.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let (token, csrf) = store_session(&mut creation.store, "ada@example.invalid", 1);
    {
        let conn = raw(&creation.data);
        conn.execute("DELETE FROM notices", []).unwrap();
        conn.execute("DROP TABLE audit_events", []).unwrap();
    }
    assert!(matches!(
        creation.store.create_user(ActorProof::Browser { token: &token, csrf: &csrf }, "new@example.invalid", "New", false),
        Err(AuthError::Database(_))
    ));
    assert_eq!(count(&raw(&creation.data), "SELECT COUNT(*) FROM users"), 1);

    // Disablement rolls back the active flag, the session revocation and the
    // challenge consumption when the audit insert fails.
    let mut disable = member_harness();
    disable.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let (token, csrf) = store_session(&mut disable.store, "ada@example.invalid", 1);
    let staff = disable.store.create_user(ActorProof::Browser { token: &token, csrf: &csrf }, "grace@example.invalid", "Grace", false).unwrap();
    let _staff_session = store_session(&mut disable.store, "grace@example.invalid", 2);
    let pending = disable.store.start_login("grace@example.invalid", IpAddr::from([10, 0, 0, 4])).unwrap();
    assert!(pending.code.is_some());
    {
        let conn = raw(&disable.data);
        conn.execute("DELETE FROM notices", []).unwrap();
        conn.execute("DROP TABLE audit_events", []).unwrap();
    }
    assert!(matches!(
        disable.store.set_user_active(ActorProof::Browser { token: &token, csrf: &csrf }, &staff.id, false),
        Err(AuthError::Database(_))
    ));
    let conn = raw(&disable.data);
    assert_eq!(count_for(&conn, "SELECT active FROM users WHERE id = ?1", &staff.id), 1);
    assert_eq!(count_for(&conn, "SELECT COUNT(*) FROM sessions WHERE user_id = ?1 AND revoked = 1", &staff.id), 0);
    // The session's own challenge was consumed when it signed in; the pending
    // challenge the failed disablement tried to consume is still live.
    assert_eq!(count_for(&conn, "SELECT COUNT(*) FROM login_transactions WHERE user_id = ?1 AND consumed = 1", &staff.id), 1);
    assert_eq!(count_for(&conn, "SELECT consumed FROM login_transactions WHERE id = ?1", pending.transaction_id.as_str()), 0);
}

fn peer(octets: [u8; 4]) -> SocketAddr {
    SocketAddr::from((octets, 41234))
}

async fn send(router: &Router, request: Request<Body>) -> axum::response::Response {
    router.clone().oneshot(request).await.unwrap()
}

fn request(method: &str, path: &str, cookie: Option<&str>, csrf: Option<&str>, origin: Option<&str>, body: &str) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(path).header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    if let Some(csrf) = csrf {
        builder = builder.header("x-csrf-token", csrf);
    }
    if let Some(origin) = origin {
        builder = builder.header(header::ORIGIN, origin);
    }
    builder.body(Body::from(body.to_owned())).unwrap()
}

fn with_peer(mut request: Request<Body>, addr: SocketAddr) -> Request<Body> {
    request.extensions_mut().insert(axum::extract::ConnectInfo(addr));
    request
}

async fn text(response: axum::response::Response) -> String {
    String::from_utf8(to_bytes(response.into_body(), 65536).await.unwrap().to_vec()).unwrap()
}

fn cookie_line(response: &axum::response::Response, name: &str) -> String {
    response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .find_map(|value| {
            let line = value.to_str().ok()?;
            if line.starts_with(name) { line.split(';').next().map(str::to_owned) } else { None }
        })
        .unwrap_or_else(|| panic!("missing {name} cookie"))
}

fn cookie_value(response: &axum::response::Response, name: &str) -> String {
    cookie_line(response, name).split_once('=').unwrap().1.to_owned()
}

fn form_csrf(html: &str) -> String {
    html.split("data-csrf=\"").nth(1).unwrap().split('"').next().unwrap().to_owned()
}

async fn delivered_code(sink: &FakeSink, index: usize) -> String {
    for _ in 0..200 {
        if let Some((_, message)) = sink.deliveries().get(index) {
            return message.split("code is ").nth(1).unwrap()[..8].to_owned();
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("delivery {index} never reached the fake sink");
}

/// Completes the browser email-code flow for `email` and returns the session
/// bearer value.
async fn sign_in_http(router: &Router, sink: &FakeSink, addr: SocketAddr, email: &str) -> String {
    let index = sink.deliveries().len();
    let form = send(router, with_peer(request("GET", "/login", None, None, None, ""), addr)).await;
    assert_eq!(form.status(), StatusCode::OK);
    let nonce = cookie_line(&form, "__Host-auth-preauth=");
    let proof = form_csrf(&text(form).await);
    let body = format!("email={}", email.replace('@', "%40"));
    let started = send(router, with_peer(request("POST", "/login", Some(&nonce), Some(&proof), Some(ORIGIN), &body), addr)).await;
    assert_eq!(started.status(), StatusCode::OK);
    let binding = cookie_line(&started, "__Host-auth-preauth=");
    let challenge_csrf = started.headers().get("x-csrf-token").unwrap().to_str().unwrap().to_owned();
    let code = delivered_code(sink, index).await;
    let verified =
        send(router, with_peer(request("POST", "/login/verify", Some(&binding), Some(&challenge_csrf), Some(ORIGIN), &format!("code={code}")), addr))
            .await;
    assert_eq!(verified.status(), StatusCode::OK);
    cookie_value(&verified, "__Host-auth-session=")
}

async fn home(router: &Router, addr: SocketAddr, session: &str) -> String {
    let cookie = format!("__Host-auth-session={session}");
    let response = send(router, with_peer(request("GET", "/", Some(&cookie), None, None, ""), addr)).await;
    assert_eq!(response.status(), StatusCode::OK);
    text(response).await
}

#[tokio::test]
async fn admin_http_explains_the_staff_limit_for_add_and_reactivation() {
    let mut h = member_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let (token, csrf) = store_session(&mut h.store, "ada@example.invalid", 1);
    let mut members = Vec::new();
    for index in 0..9 {
        members.push(
            h.store
                .create_user(ActorProof::Browser { token: &token, csrf: &csrf }, &format!("staff{index}@example.invalid"), "Synthetic staff", false)
                .unwrap(),
        );
    }
    h.store.set_user_active(ActorProof::Browser { token: &token, csrf: &csrf }, &members[0].id, false).unwrap();
    h.store.create_user(ActorProof::Browser { token: &token, csrf: &csrf }, "replacement@example.invalid", "Replacement", false).unwrap();
    let sink = Arc::new(FakeSink::new());
    let browser = router::routes(router::Browser::new(h.store, ORIGIN.into(), "example.invalid".into(), sink).unwrap());
    let cookie = format!("__Host-auth-session={token}");
    let addr = peer([127, 0, 0, 1]);
    let create = send(
        &browser,
        with_peer(
            request("POST", "/admin/users", Some(&cookie), Some(&csrf), Some(ORIGIN), "email=extra%40example.invalid&display_name=Extra&is_admin=0"),
            addr,
        ),
    )
    .await;
    assert_eq!(create.status(), StatusCode::CONFLICT);
    assert!(text(create).await.contains("ten active staff"));
    let enable = send(
        &browser,
        with_peer(request("POST", "/admin/users/enable", Some(&cookie), Some(&csrf), Some(ORIGIN), &format!("user={}", members[0].id)), addr),
    )
    .await;
    assert_eq!(enable.status(), StatusCode::CONFLICT);
    assert!(text(enable).await.contains("ten active staff"));
}

#[tokio::test]
async fn admin_http_mutations_require_live_admin_session_origin_and_csrf() {
    let dir = temp_root();
    let data = dir.path().join("data");
    let clock = Arc::new(ManualClock::new(T0));
    let mut store = Store::open(&data, clock).unwrap();
    let admin = store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let (admin_token, admin_csrf) = store_session(&mut store, "ada@example.invalid", 1);
    let _bob = store.create_user(ActorProof::Browser { token: &admin_token, csrf: &admin_csrf }, "bob@example.invalid", "Bob", true).unwrap();
    let staff = store.create_user(ActorProof::Browser { token: &admin_token, csrf: &admin_csrf }, "grace@example.invalid", "Grace", false).unwrap();
    let (staff_token, _) = store_session(&mut store, "grace@example.invalid", 2);
    let sink = Arc::new(FakeSink::new());
    let browser = router::routes(router::Browser::new(store, ORIGIN.into(), "example.invalid".into(), sink.clone()).unwrap());
    let addr = peer([127, 0, 0, 1]);
    let admin_cookie = format!("__Host-auth-session={admin_token}");
    let staff_cookie = format!("__Host-auth-session={staff_token}");
    let wrong_csrf = "0".repeat(64);

    // Reads: no session, non-administrator, administrator.
    assert_eq!(send(&browser, with_peer(request("GET", "/admin", None, None, None, ""), addr)).await.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        send(&browser, with_peer(request("GET", "/admin", Some(staff_cookie.as_str()), None, None, ""), addr)).await.status(),
        StatusCode::FORBIDDEN
    );
    let page = send(&browser, with_peer(request("GET", "/admin", Some(admin_cookie.as_str()), None, None, ""), addr)).await;
    assert_eq!(page.status(), StatusCode::OK);
    let page = text(page).await;
    assert!(page.contains("Manage staff") && page.contains("Create member") && page.contains("Grace"));
    assert!(page.contains("Active staff: 3 of 10") && page.contains("Administrators are included"));
    let csrf = form_csrf(&page);
    assert_eq!(csrf.len(), 64);

    // Every refused mutation leaves the member count unchanged.
    let create_body = "email=new%40example.invalid&display_name=New&is_admin=0";
    let cases: [(Option<&str>, &str, Option<&str>); 5] = [
        (None, csrf.as_str(), Some(ORIGIN)),
        (Some(staff_cookie.as_str()), csrf.as_str(), Some(ORIGIN)),
        (Some(admin_cookie.as_str()), wrong_csrf.as_str(), Some(ORIGIN)),
        (Some(admin_cookie.as_str()), csrf.as_str(), None),
        (Some(admin_cookie.as_str()), csrf.as_str(), Some("https://evil.example.invalid")),
    ];
    for (cookie, token, origin) in cases {
        let response = send(&browser, with_peer(request("POST", "/admin/users", cookie, Some(token), origin, create_body), addr)).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }
    assert_eq!(count(&raw(&data), "SELECT COUNT(*) FROM users"), 3);

    let created =
        send(&browser, with_peer(request("POST", "/admin/users", Some(admin_cookie.as_str()), Some(csrf.as_str()), Some(ORIGIN), create_body), addr))
            .await;
    assert_eq!(created.status(), StatusCode::OK);
    assert_eq!(text(created).await, "Member created.");
    assert_eq!(count(&raw(&data), "SELECT COUNT(*) FROM users"), 4);

    // Disable through the protected action; the old session is dead at once.
    let disable_body = format!("user={}", staff.id);
    let disabled = send(
        &browser,
        with_peer(request("POST", "/admin/users/disable", Some(admin_cookie.as_str()), Some(csrf.as_str()), Some(ORIGIN), &disable_body), addr),
    )
    .await;
    assert_eq!(disabled.status(), StatusCode::OK);
    assert_eq!(text(disabled).await, "Member disabled.");
    assert_eq!(count_for(&raw(&data), "SELECT COUNT(*) FROM sessions WHERE user_id = ?1 AND revoked = 1", &staff.id), 1);
    assert!(home(&browser, addr, staff_token.as_str()).await.contains("Staff sign-in"));

    // Re-enable; the old session never comes back, but a fresh sign-in works.
    let enabled = send(
        &browser,
        with_peer(request("POST", "/admin/users/enable", Some(admin_cookie.as_str()), Some(csrf.as_str()), Some(ORIGIN), &disable_body), addr),
    )
    .await;
    assert_eq!(enabled.status(), StatusCode::OK);
    assert_eq!(text(enabled).await, "Member re-enabled.");
    assert!(home(&browser, addr, staff_token.as_str()).await.contains("Staff sign-in"));
    let fresh = sign_in_http(&browser, &sink, addr, "grace@example.invalid").await;
    assert!(home(&browser, addr, fresh.as_str()).await.contains("Welcome, Grace"));

    // A disabled administrator's live session cannot mutate: sign in the second
    // administrator, disable the first, then reuse the first administrator's
    // old cookie and CSRF token.
    let bob_token = sign_in_http(&browser, &sink, addr, "bob@example.invalid").await;
    let bob_page = home(&browser, addr, bob_token.as_str()).await;
    let bob_csrf = form_csrf(&bob_page);
    let bob_cookie = format!("__Host-auth-session={bob_token}");
    let disable_admin = send(
        &browser,
        with_peer(
            request("POST", "/admin/users/disable", Some(bob_cookie.as_str()), Some(bob_csrf.as_str()), Some(ORIGIN), &format!("user={}", admin.id)),
            addr,
        ),
    )
    .await;
    assert_eq!(disable_admin.status(), StatusCode::OK);
    let refused =
        send(&browser, with_peer(request("POST", "/admin/users", Some(admin_cookie.as_str()), Some(csrf.as_str()), Some(ORIGIN), create_body), addr))
            .await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    assert_eq!(count(&raw(&data), "SELECT COUNT(*) FROM users"), 4);
}

#[test]
fn successful_admin_mutations_renew_idle_session_including_noops() {
    let mut h = member_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let (token, csrf) = store_session(&mut h.store, "ada@example.invalid", 1);
    h.clock.advance(1700);
    let staff = h.store.create_user(ActorProof::Browser { token: &token, csrf: &csrf }, "grace@example.invalid", "Grace", false).unwrap();
    h.clock.advance(1700);
    h.store.set_user_active(ActorProof::Browser { token: &token, csrf: &csrf }, &staff.id, false).unwrap();
    h.clock.advance(1700);
    h.store.set_user_active(ActorProof::Browser { token: &token, csrf: &csrf }, &staff.id, false).unwrap();
    h.clock.advance(1700);
    h.store.set_user_active(ActorProof::Browser { token: &token, csrf: &csrf }, &staff.id, true).unwrap();
    h.clock.advance(1800);
    assert!(matches!(
        h.store.create_user(ActorProof::Browser { token: &token, csrf: &csrf }, "new@example.invalid", "New", false),
        Err(AuthError::NotAuthorized)
    ));
}

#[test]
fn disablement_wins_against_racing_code_verification() {
    let mut h = member_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let (token, csrf) = store_session(&mut h.store, "ada@example.invalid", 1);
    let staff = h.store.create_user(ActorProof::Browser { token: &token, csrf: &csrf }, "grace@example.invalid", "Grace", false).unwrap();
    let challenge = h.store.start_login("grace@example.invalid", IpAddr::from([10, 0, 0, 2])).unwrap();
    let mut verifier = Store::open(&h.data, h.clock.clone()).unwrap();
    let mut administrator = Store::open(&h.data, h.clock.clone()).unwrap();
    let barrier = Arc::new(Barrier::new(2));
    let verify_barrier = barrier.clone();
    let target = staff.id.clone();
    let verified = std::thread::scope(|scope| {
        let verification = scope.spawn(move || {
            verify_barrier.wait();
            verifier.verify_code(&challenge.transaction_id, &challenge.csrf_token, &challenge.code.unwrap())
        });
        let disablement = scope.spawn(move || {
            barrier.wait();
            administrator.set_user_active(ActorProof::Browser { token: &token, csrf: &csrf }, &target, false)
        });
        disablement.join().unwrap().unwrap();
        verification.join().unwrap()
    });
    match verified {
        Ok(session) => assert!(h.store.active_session(&session.token).unwrap().is_none()),
        Err(error) => assert!(matches!(error, AuthError::ChallengeRejected)),
    }
    let conn = raw(&h.data);
    assert_eq!(count_for(&conn, "SELECT active FROM users WHERE id = ?1", &staff.id), 0);
    assert_eq!(count_for(&conn, "SELECT COUNT(*) FROM sessions WHERE user_id = ?1 AND revoked = 0", &staff.id), 0);
    assert_eq!(count_for(&conn, "SELECT COUNT(*) FROM login_transactions WHERE user_id = ?1 AND consumed = 0", &staff.id), 0);
}

#[tokio::test]
async fn admin_role_input_is_explicit_and_rejects_ambiguous_values() {
    let mut h = member_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let sink = Arc::new(FakeSink::new());
    let browser = router::routes(router::Browser::new(h.store, ORIGIN.into(), "example.invalid".into(), sink.clone()).unwrap());
    let addr = peer([127, 0, 0, 1]);
    let token = sign_in_http(&browser, &sink, addr, "ada@example.invalid").await;
    let page = home(&browser, addr, &token).await;
    let csrf = form_csrf(&page);
    let cookie = format!("__Host-auth-session={token}");
    for (email, role, expected) in [
        ("staff@example.invalid", "is_admin=0", StatusCode::OK),
        ("malformed@example.invalid", "is_admin=invalid", StatusCode::BAD_REQUEST),
        ("ambiguous@example.invalid", "is_admin=1&is_admin=0", StatusCode::BAD_REQUEST),
        ("second@example.invalid", "is_admin=1", StatusCode::OK),
    ] {
        let body = format!("email={}&display_name=Synthetic&{role}", email.replace('@', "%40"));
        let response = send(&browser, with_peer(request("POST", "/admin/users", Some(&cookie), Some(&csrf), Some(ORIGIN), &body), addr)).await;
        assert_eq!(response.status(), expected);
    }
    let conn = raw(&h.data);
    let role: i64 = conn.query_row("SELECT is_admin FROM users WHERE email = 'staff@example.invalid'", [], |row| row.get(0)).unwrap();
    assert_eq!(role, 0);
    let role: i64 = conn.query_row("SELECT is_admin FROM users WHERE email = 'second@example.invalid'", [], |row| row.get(0)).unwrap();
    assert_eq!(role, 1);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM users"), 3);
}

#[test]
fn service_proof_promotes_and_demotes_but_keeps_the_last_administrator() {
    let mut h = member_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let (a_token, a_csrf) = store_session(&mut h.store, "ada@example.invalid", 1);
    let a = h.store.first_user().unwrap().unwrap();
    let bob = h.store.create_user(ActorProof::Browser { token: &a_token, csrf: &a_csrf }, "bob@example.invalid", "Bob", false).unwrap();
    let (b_token, _) = store_session(&mut h.store, "bob@example.invalid", 2);
    let admin = || ActorProof::Service { session_token: &a_token };
    let before = count(&raw(&h.data), "SELECT COUNT(*) FROM audit_events");

    // Staff cannot change roles, even with a valid session.
    assert!(matches!(h.store.set_user_admin(ActorProof::Service { session_token: &b_token }, &bob.id, true), Err(AuthError::NotAuthorized)));
    // Promote, repeat (no change), then demote.
    h.store.set_user_admin(admin(), &bob.id, true).unwrap();
    h.store.set_user_admin(admin(), &bob.id, true).unwrap();
    h.store.set_user_admin(admin(), &bob.id, false).unwrap();
    // Ada is now the last active administrator.
    assert!(matches!(h.store.set_user_admin(admin(), &a.id, false), Err(AuthError::LastActiveAdmin)));

    let conn = raw(&h.data);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM users WHERE is_admin = 1 AND active = 1"), 1);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM audit_events") - before, 2, "one row per real change");
    let leaked = count(
        &conn,
        "SELECT COUNT(*) FROM audit_events WHERE event LIKE 'user_%admin%' AND (actor_id LIKE '%@%' OR subject_id LIKE '%@%' OR subject_id = 'Bob')",
    );
    assert_eq!(leaked, 0);
}
