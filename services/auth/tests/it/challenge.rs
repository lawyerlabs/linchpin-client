//! #183 phase behaviour tests: the email-code challenge core. All identities
//! are synthetic `example.invalid` addresses, all storage lives in temporary
//! directories and time is injected. Delivery is the transport layer's job;
//! the tests read the code the core returns.

use super::*;
use linchpin_auth_server::error::AuthError;
use sha2::{Digest, Sha256};
use std::net::IpAddr;

/// A harness like main.rs's, with the clock handle the lifetimes need.
struct ChallengeHarness {
    _dir: tempfile::TempDir,
    data: std::path::PathBuf,
    store: linchpin_auth_server::store::Store,
    clock: Arc<linchpin_auth_server::clock::ManualClock>,
}

fn challenge_harness() -> ChallengeHarness {
    let dir = temp_root();
    let data = dir.path().join("data");
    let clock = Arc::new(linchpin_auth_server::clock::ManualClock::new(T0));
    let store = Store::open(&data, clock.clone()).unwrap();
    ChallengeHarness { _dir: dir, data, store, clock }
}

fn peer(host: u8) -> IpAddr {
    IpAddr::from([10, 0, 0, host])
}

fn raw(data: &Path) -> rusqlite::Connection {
    let conn = rusqlite::Connection::open(data.join("auth.db")).unwrap();
    conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
    conn
}

/// A guess guaranteed to differ from `code`, derived from the real value so a
/// hardcoded literal can never equal the code the core drew.
fn different_code(code: &str) -> String {
    let value: u32 = code.parse().unwrap();
    format!("{:08}", (value + 1) % 100_000_000)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn count(conn: &rusqlite::Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |row| row.get(0)).unwrap()
}

#[test]
fn start_then_verify_creates_session_notice_and_audit_once() {
    let mut h = challenge_harness();
    let user_id = h.store.bootstrap("ada@example.invalid", "Ada").unwrap().id;
    let started = h.store.start_login("ada@example.invalid", peer(1)).unwrap();
    let code = started.code.clone().unwrap();
    assert_eq!(code.len(), 8);
    assert!(code.chars().all(|c| c.is_ascii_digit()));
    // A wrong pre-auth CSRF token rejects without spending the code.
    assert!(matches!(h.store.verify_code(&started.transaction_id, "wrong-csrf", &code), Err(AuthError::ChallengeRejected)));
    let session = h.store.verify_code(&started.transaction_id, &started.csrf_token, &code).unwrap();
    assert_eq!(session.user_id, user_id);
    // Replay: the same transaction cannot verify twice.
    assert!(matches!(h.store.verify_code(&started.transaction_id, &started.csrf_token, &code), Err(AuthError::ChallengeRejected)));
    // The session works; an unknown token does not.
    assert_eq!(h.store.active_session(&session.token).unwrap().as_deref(), Some(user_id.as_str()));
    assert_eq!(h.store.active_session("not-a-token").unwrap(), None);
    // One session, one audit event, one pending notice, in one transaction.
    let conn = raw(&h.data);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM sessions"), 1);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM audit_events WHERE event = 'sign_in'"), 1);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM notices WHERE delivered = 0"), 1);
    // The bearer token is stored only as its SHA-256, and the session CSRF
    // value likewise; neither plaintext value appears in storage.
    let (stored_id, stored_csrf): (String, Vec<u8>) =
        conn.query_row("SELECT id, csrf_hash FROM sessions", [], |row| Ok((row.get(0)?, row.get(1)?))).unwrap();
    assert_eq!(stored_id, hex(Sha256::digest(session.token.as_bytes()).as_slice()));
    assert_eq!(stored_csrf, Sha256::digest(session.csrf_token.as_bytes()).as_slice());
    // The notice points at the audit event the same transaction produced.
    let (event_id, notice_event): (i64, String) =
        conn.query_row("SELECT event_id, event FROM notices", [], |row| Ok((row.get(0)?, row.get(1)?))).unwrap();
    let audit_id: i64 = conn.query_row("SELECT id FROM audit_events WHERE event = 'sign_in'", [], |row| row.get(0)).unwrap();
    assert_eq!(event_id, audit_id);
    assert_eq!(notice_event, "new_session");
}

#[test]
fn five_wrong_attempts_kill_the_transaction_including_the_right_code() {
    let mut h = challenge_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let started = h.store.start_login("ada@example.invalid", peer(1)).unwrap();
    let code = started.code.unwrap();
    let wrong = different_code(&code);
    for _ in 0..5 {
        assert!(matches!(h.store.verify_code(&started.transaction_id, &started.csrf_token, &wrong), Err(AuthError::ChallengeRejected)));
    }
    assert!(matches!(h.store.verify_code(&started.transaction_id, &started.csrf_token, &code), Err(AuthError::ChallengeRejected)));
    assert!(matches!(h.store.resend_code(&started.transaction_id, &started.csrf_token, peer(1)), Err(AuthError::ChallengeRejected)));
    let conn = raw(&h.data);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM sessions"), 0);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM login_transactions WHERE consumed = 1"), 1);
}

#[test]
fn attempts_aggregate_across_resends() {
    let mut h = challenge_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let started = h.store.start_login("ada@example.invalid", peer(1)).unwrap();
    let first_wrong = different_code(&started.code.clone().unwrap());
    for _ in 0..3 {
        assert!(matches!(h.store.verify_code(&started.transaction_id, &started.csrf_token, &first_wrong), Err(AuthError::ChallengeRejected)));
    }
    h.clock.advance(60);
    let second = h.store.resend_code(&started.transaction_id, &started.csrf_token, peer(1)).unwrap().unwrap();
    let second_wrong = different_code(&second);
    for _ in 0..2 {
        assert!(matches!(h.store.verify_code(&started.transaction_id, &started.csrf_token, &second_wrong), Err(AuthError::ChallengeRejected)));
    }
    // Five aggregate failures: even the fresh second code is dead.
    assert!(matches!(h.store.verify_code(&started.transaction_id, &started.csrf_token, &second), Err(AuthError::ChallengeRejected)));
    let conn = raw(&h.data);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM sessions"), 0);
}

#[test]
fn resend_observes_cooldown_and_rotates_the_code() {
    let mut h = challenge_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let started = h.store.start_login("ada@example.invalid", peer(1)).unwrap();
    let first = started.code.unwrap();
    // Inside the 60-second cooldown the resend is refused without exception detail.
    assert!(matches!(h.store.resend_code(&started.transaction_id, &started.csrf_token, peer(1)), Err(AuthError::ChallengeRejected)));
    h.clock.advance(59);
    assert!(matches!(h.store.resend_code(&started.transaction_id, &started.csrf_token, peer(1)), Err(AuthError::ChallengeRejected)));
    h.clock.advance(1);
    let second = h.store.resend_code(&started.transaction_id, &started.csrf_token, peer(1)).unwrap().unwrap();
    // Resending deterministically invalidates the earlier code, whatever the
    // fresh draw turned out to be; the fresh code verifies.
    assert!(matches!(h.store.verify_code(&started.transaction_id, &started.csrf_token, &first), Err(AuthError::ChallengeRejected)));
    assert!(h.store.verify_code(&started.transaction_id, &started.csrf_token, &second).is_ok());
}

#[test]
fn at_most_three_codes_per_transaction() {
    let mut h = challenge_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let started = h.store.start_login("ada@example.invalid", peer(1)).unwrap();
    h.clock.advance(60);
    assert!(h.store.resend_code(&started.transaction_id, &started.csrf_token, peer(1)).unwrap().is_some());
    h.clock.advance(60);
    assert!(h.store.resend_code(&started.transaction_id, &started.csrf_token, peer(1)).unwrap().is_some());
    h.clock.advance(60);
    assert!(matches!(h.store.resend_code(&started.transaction_id, &started.csrf_token, peer(1)), Err(AuthError::ChallengeRejected)));
}

#[test]
fn email_limit_is_six_codes_per_hour() {
    let mut h = challenge_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    for _ in 0..6 {
        h.store.start_login("ada@example.invalid", peer(1)).unwrap();
    }
    assert!(matches!(h.store.start_login("ada@example.invalid", peer(1)), Err(AuthError::RateLimited)));
    // A different address still fits the same peer's budget.
    assert!(h.store.start_login("grace@example.invalid", peer(1)).is_ok());
}

#[test]
fn email_limit_is_ten_codes_per_day() {
    let mut h = challenge_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    // Four transactions of three codes each, spread over hours so the hourly
    // window never binds before the daily one.
    for _ in 0..3 {
        h.clock.advance(3601);
        let started = h.store.start_login("ada@example.invalid", peer(1)).unwrap();
        h.clock.advance(60);
        assert!(h.store.resend_code(&started.transaction_id, &started.csrf_token, peer(1)).unwrap().is_some());
        h.clock.advance(60);
        assert!(h.store.resend_code(&started.transaction_id, &started.csrf_token, peer(1)).unwrap().is_some());
    }
    // The tenth issuance of the day (the fourth transaction's start) still fits.
    h.clock.advance(3601);
    let started = h.store.start_login("ada@example.invalid", peer(1)).unwrap();
    // The eleventh is refused by the daily window.
    h.clock.advance(60);
    assert!(matches!(h.store.resend_code(&started.transaction_id, &started.csrf_token, peer(1)), Err(AuthError::RateLimited)));
}

#[test]
fn peer_limit_is_ten_codes_per_hour() {
    let mut h = challenge_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    for i in 0..10 {
        let email = format!("user{i}@example.invalid");
        h.store.start_login(&email, peer(1)).unwrap();
    }
    assert!(matches!(h.store.start_login("user10@example.invalid", peer(1)), Err(AuthError::RateLimited)));
    // Outside the /24 the budget is untouched.
    let other = IpAddr::from([10, 0, 1, 1]);
    assert!(h.store.start_login("user10@example.invalid", other).is_ok());
}

#[test]
fn subnet_limit_is_160_codes_per_hour() {
    let mut h = challenge_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    // Sixteen peers spending their full 10/hour budget inside one /24.
    for host in 1..=16u8 {
        for i in 0..10 {
            let email = format!("u{host}-{i}@example.invalid");
            h.store.start_login(&email, peer(host)).unwrap();
        }
    }
    // A seventeenth peer in the same /24 finds the subnet window full.
    assert!(matches!(h.store.start_login("overflow@example.invalid", peer(17)), Err(AuthError::RateLimited)));
    // A peer outside the /24 is unaffected.
    let outside = IpAddr::from([10, 0, 1, 1]);
    assert!(h.store.start_login("overflow@example.invalid", outside).is_ok());
}

#[test]
fn unknown_and_disabled_addresses_get_no_code_and_the_same_limits() {
    let mut h = challenge_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let conn = raw(&h.data);
    conn.execute("UPDATE users SET active = 0 WHERE email = 'ada@example.invalid'", []).unwrap();
    drop(conn);
    // Six starts each, no code ever returned, identical budgets drawn down.
    // Each address has its own peer, so the peer limit of ten does not bind first.
    for (email, client) in [("ada@example.invalid", peer(1)), ("ghost@example.invalid", peer(2))] {
        for _ in 0..6 {
            let started = h.store.start_login(email, client).unwrap();
            assert_eq!(started.code, None);
            assert!(!started.transaction_id.is_empty());
            assert!(!started.csrf_token.is_empty());
        }
        assert!(matches!(h.store.start_login(email, client), Err(AuthError::RateLimited)));
    }
}

#[test]
fn verification_requires_current_active_membership() {
    let mut h = challenge_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let started = h.store.start_login("ada@example.invalid", peer(1)).unwrap();
    let code = started.code.unwrap();
    let conn = raw(&h.data);
    conn.execute("UPDATE users SET active = 0 WHERE email = 'ada@example.invalid'", []).unwrap();
    drop(conn);
    assert!(matches!(h.store.verify_code(&started.transaction_id, &started.csrf_token, &code), Err(AuthError::ChallengeRejected)));
    let conn = raw(&h.data);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM sessions"), 0);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM login_transactions WHERE consumed = 0"), 1);
}

#[test]
fn verification_binds_to_the_original_member_not_just_the_address() {
    // Identity reassignment: if the member behind the address changes after
    // the challenge started, the code must not hand the new member a session.
    let mut h = challenge_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let started = h.store.start_login("ada@example.invalid", peer(1)).unwrap();
    let code = started.code.unwrap();
    let conn = raw(&h.data);
    conn.execute("UPDATE users SET email = 'ada-previous@example.invalid' WHERE email = 'ada@example.invalid'", []).unwrap();
    conn.execute(
        "INSERT INTO users (id, firm_id, email, display_name, active, is_admin, created_at) \
         VALUES ('replacement', 'firm', 'ada@example.invalid', 'Replacement', 1, 0, 0)",
        [],
    )
    .unwrap();
    drop(conn);
    assert!(matches!(h.store.verify_code(&started.transaction_id, &started.csrf_token, &code), Err(AuthError::ChallengeRejected)));
    let conn = raw(&h.data);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM sessions"), 0);
}

#[test]
fn a_dummy_transaction_never_becomes_real_when_membership_appears() {
    // A challenge started for an address with no active member stores no user,
    // and must stay dummy even after a user appears at the address: even the
    // transaction's own code must not verify. The row here is doctored into
    // that dummy state with a known code, because a natural dummy's code is
    // never delivered to anyone.
    let mut h = challenge_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let started = h.store.start_login("ada@example.invalid", peer(1)).unwrap();
    let code = started.code.unwrap();
    let conn = raw(&h.data);
    conn.execute("UPDATE login_transactions SET user_id = NULL WHERE id = ?1", [started.transaction_id.as_str()]).unwrap();
    drop(conn);
    assert!(matches!(h.store.verify_code(&started.transaction_id, &started.csrf_token, &code), Err(AuthError::ChallengeRejected)));
    let conn = raw(&h.data);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM sessions"), 0);
}

#[test]
fn resend_does_not_deliver_once_the_membership_no_longer_holds() {
    let mut h = challenge_harness();
    let user_id = h.store.bootstrap("ada@example.invalid", "Ada").unwrap().id;
    // Disabled between start and resend: no code is delivered, like for a
    // dummy address, while the windows are spent either way.
    let started = h.store.start_login("ada@example.invalid", peer(1)).unwrap();
    assert!(started.code.is_some());
    let conn = raw(&h.data);
    conn.execute("UPDATE users SET active = 0 WHERE id = ?1", [user_id.as_str()]).unwrap();
    drop(conn);
    h.clock.advance(60);
    assert_eq!(h.store.resend_code(&started.transaction_id, &started.csrf_token, peer(1)).unwrap(), None);
    // Re-enabled but the address has moved on: still no delivery.
    let conn = raw(&h.data);
    conn.execute("UPDATE users SET active = 1 WHERE id = ?1", [user_id.as_str()]).unwrap();
    drop(conn);
    h.clock.advance(3601);
    let started = h.store.start_login("ada@example.invalid", peer(1)).unwrap();
    assert!(started.code.is_some());
    let conn = raw(&h.data);
    conn.execute("UPDATE users SET email = 'moved@example.invalid' WHERE id = ?1", [user_id.as_str()]).unwrap();
    drop(conn);
    h.clock.advance(60);
    assert_eq!(h.store.resend_code(&started.transaction_id, &started.csrf_token, peer(1)).unwrap(), None);
    let conn = raw(&h.data);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM sessions"), 0);
}

#[test]
fn codes_and_transactions_expire() {
    let mut h = challenge_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    // Ten minutes after issuance the code no longer verifies (and the try counts).
    let started = h.store.start_login("ada@example.invalid", peer(1)).unwrap();
    let code = started.code.unwrap();
    h.clock.advance(601);
    assert!(matches!(h.store.verify_code(&started.transaction_id, &started.csrf_token, &code), Err(AuthError::ChallengeRejected)));
    // Thirty minutes after start the whole transaction is gone.
    let started = h.store.start_login("grace@example.invalid", peer(1)).unwrap();
    h.clock.advance(1800);
    assert!(matches!(h.store.resend_code(&started.transaction_id, &started.csrf_token, peer(1)), Err(AuthError::ChallengeRejected)));
    h.clock.advance(1);
    assert!(matches!(h.store.resend_code(&started.transaction_id, &started.csrf_token, peer(1)), Err(AuthError::ChallengeRejected)));
}

#[test]
fn sessions_die_by_idle_or_absolute_expiry_revocation_or_disablement() {
    let mut h = challenge_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let started = h.store.start_login("ada@example.invalid", peer(1)).unwrap();
    let session = h.store.verify_code(&started.transaction_id, &started.csrf_token, &started.code.unwrap()).unwrap();
    // Idle: 29 minutes of quiet is alive; one more minute without use is not.
    h.clock.advance(1799);
    assert!(h.store.active_session(&session.token).unwrap().is_some());
    h.clock.advance(1801);
    assert!(h.store.active_session(&session.token).unwrap().is_none());
    // Absolute: regular use keeps the idle window open but never passes 12h.
    let started = h.store.start_login("ada@example.invalid", peer(1)).unwrap();
    let session = h.store.verify_code(&started.transaction_id, &started.csrf_token, &started.code.unwrap()).unwrap();
    for _ in 0..28 {
        h.clock.advance(1500);
        assert!(h.store.active_session(&session.token).unwrap().is_some());
    }
    h.clock.advance(1500);
    assert!(h.store.active_session(&session.token).unwrap().is_none());
    // Revocation is immediate.
    let started = h.store.start_login("ada@example.invalid", peer(1)).unwrap();
    let session = h.store.verify_code(&started.transaction_id, &started.csrf_token, &started.code.unwrap()).unwrap();
    let conn = raw(&h.data);
    conn.execute("UPDATE sessions SET revoked = 1", []).unwrap();
    drop(conn);
    assert!(h.store.active_session(&session.token).unwrap().is_none());
    // So is disablement: the membership is re-checked on every request.
    let started = h.store.start_login("ada@example.invalid", peer(1)).unwrap();
    let session = h.store.verify_code(&started.transaction_id, &started.csrf_token, &started.code.unwrap()).unwrap();
    h.clock.advance(10);
    let conn = raw(&h.data);
    conn.execute("UPDATE users SET active = 0", []).unwrap();
    drop(conn);
    assert!(h.store.active_session(&session.token).unwrap().is_none());
}

#[test]
fn failed_notice_insert_rolls_back_the_whole_verification() {
    let mut h = challenge_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let started = h.store.start_login("ada@example.invalid", peer(1)).unwrap();
    let code = started.code.unwrap();
    let conn = raw(&h.data);
    conn.execute("DROP TABLE notices", []).unwrap();
    drop(conn);
    // The session, audit event and consume are one transaction with the notice.
    assert!(matches!(h.store.verify_code(&started.transaction_id, &started.csrf_token, &code), Err(AuthError::Database(_))));
    let conn = raw(&h.data);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM sessions"), 0);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM audit_events WHERE event = 'sign_in'"), 0);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM login_transactions WHERE consumed = 1"), 0);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM login_transactions WHERE failed_attempts = 0"), 1);
}

#[test]
fn hmac_key_survives_restart_and_secures_pending_codes() {
    let dir = temp_root();
    let data = dir.path().join("data");
    let mut store = Store::open(&data, Arc::new(linchpin_auth_server::clock::ManualClock::new(T0))).unwrap();
    store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let started = store.start_login("ada@example.invalid", peer(1)).unwrap();
    let code = started.code.unwrap();
    drop(store);
    // The key file is owner-only, like the database.
    assert_eq!(file_mode(&data.join("code-hmac.key")), 0o600);
    // The same key reloads, so the pre-restart code still verifies.
    let mut reopened = Store::open(&data, Arc::new(linchpin_auth_server::clock::ManualClock::new(T0))).unwrap();
    assert!(reopened.verify_code(&started.transaction_id, &started.csrf_token, &code).is_ok());
    drop(reopened);
    // A replaced key invalidates the pending code instead of accepting it.
    std::fs::write(data.join("code-hmac.key"), [0u8; 32]).unwrap();
    std::fs::set_permissions(data.join("code-hmac.key"), std::fs::Permissions::from_mode(0o600)).unwrap();
    let started = {
        let mut store = Store::open(&data, Arc::new(linchpin_auth_server::clock::ManualClock::new(T0))).unwrap();
        store.start_login("ada@example.invalid", peer(1)).unwrap()
    };
    std::fs::write(data.join("code-hmac.key"), [1u8; 32]).unwrap();
    std::fs::set_permissions(data.join("code-hmac.key"), std::fs::Permissions::from_mode(0o600)).unwrap();
    let mut store = Store::open(&data, Arc::new(linchpin_auth_server::clock::ManualClock::new(T0))).unwrap();
    assert!(matches!(store.verify_code(&started.transaction_id, &started.csrf_token, &started.code.unwrap()), Err(AuthError::ChallengeRejected)));
}

#[test]
fn key_creation_waits_on_the_write_lock_so_no_partial_key_is_visible() {
    // A competing writer holds SQLite's write lock. The opener must not create
    // or read the key file outside that lock: it times out (busy), and no key
    // file appears. Deterministic: the lock is held for the whole call.
    let dir = temp_root();
    let data = dir.path().join("data");
    drop(Store::open(&data, Arc::new(linchpin_auth_server::clock::ManualClock::new(T0))).unwrap());
    std::fs::remove_file(data.join("code-hmac.key")).unwrap();
    let holder = raw(&data);
    holder.execute_batch("BEGIN IMMEDIATE").unwrap();
    let outcome = Store::open(&data, Arc::new(linchpin_auth_server::clock::ManualClock::new(T0)));
    assert!(matches!(outcome, Err(AuthError::Database(_))), "competing open must wait on, then fail against, the held lock");
    assert!(!data.join("code-hmac.key").exists(), "no key may be created outside the write lock");
    holder.execute_batch("COMMIT").unwrap();
    drop(holder);
    // After release the open creates the key, durably, and a later open reads it back.
    let first = Store::open(&data, Arc::new(linchpin_auth_server::clock::ManualClock::new(T0))).unwrap();
    drop(first);
    assert_eq!(std::fs::metadata(data.join("code-hmac.key")).unwrap().len(), 32);
}

#[test]
fn truncated_key_file_fails_closed_and_is_not_regenerated() {
    let dir = temp_root();
    let data = dir.path().join("data");
    drop(Store::open(&data, Arc::new(linchpin_auth_server::clock::ManualClock::new(T0))).unwrap());
    let key = data.join("code-hmac.key");
    // A crash mid-write leaves a short key: the open fails and the bytes stay.
    std::fs::write(&key, [7u8; 12]).unwrap();
    std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert!(matches!(Store::open(&data, Arc::new(linchpin_auth_server::clock::ManualClock::new(T0))), Err(AuthError::DataDirectory(_))));
    assert_eq!(std::fs::read(&key).unwrap(), vec![7u8; 12]);
}

#[test]
fn full_length_key_left_by_interrupted_creator_is_preserved_and_usable() {
    // Simulates a creator that wrote all 32 bytes and died before its sync.
    // A later open must keep those bytes and use them. This does not prove
    // power-loss durability; that needs a crash-injection harness.
    let dir = temp_root();
    let data = dir.path().join("data");
    drop(Store::open(&data, Arc::new(linchpin_auth_server::clock::ManualClock::new(T0))).unwrap());
    let key = data.join("code-hmac.key");
    std::fs::write(&key, [9u8; 32]).unwrap();
    std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
    let mut store = Store::open(&data, Arc::new(linchpin_auth_server::clock::ManualClock::new(T0))).unwrap();
    store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let started = store.start_login("ada@example.invalid", peer(1)).unwrap();
    drop(store);
    assert_eq!(std::fs::read(&key).unwrap(), vec![9u8; 32]);
    let mut reopened = Store::open(&data, Arc::new(linchpin_auth_server::clock::ManualClock::new(T0))).unwrap();
    assert!(reopened.verify_code(&started.transaction_id, &started.csrf_token, &started.code.unwrap()).is_ok());
}

#[test]
fn unsafe_hmac_key_file_fails_the_open() {
    let dir = temp_root();
    let data = dir.path().join("data");
    drop(Store::open(&data, Arc::new(linchpin_auth_server::clock::ManualClock::new(T0))).unwrap());
    let key = data.join("code-hmac.key");
    // Loose permissions.
    std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(matches!(Store::open(&data, Arc::new(linchpin_auth_server::clock::ManualClock::new(T0))), Err(AuthError::DataDirectory(_))));
    // A symlink.
    std::fs::remove_file(&key).unwrap();
    std::os::unix::fs::symlink(dir.path().join("elsewhere.key"), &key).unwrap();
    assert!(matches!(Store::open(&data, Arc::new(linchpin_auth_server::clock::ManualClock::new(T0))), Err(AuthError::DataDirectory(_))));
    // A wrong length.
    std::fs::remove_file(&key).unwrap();
    std::fs::write(&key, [0u8; 31]).unwrap();
    std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert!(matches!(Store::open(&data, Arc::new(linchpin_auth_server::clock::ManualClock::new(T0))), Err(AuthError::DataDirectory(_))));
}

#[test]
fn preauth_proof_is_stateless_bound_and_expires() {
    let h = challenge_harness();
    let proof = h.store.mint_preauth_proof("nonce-a").unwrap();
    h.store.validate_preauth_proof("nonce-a", &proof).unwrap();
    // Bound to its nonce, rejected when tampered, malformed or empty.
    assert!(matches!(h.store.validate_preauth_proof("nonce-b", &proof), Err(AuthError::ChallengeRejected)));
    let (issued, tag) = proof.split_once('.').unwrap();
    let flipped = format!("{}{}", if tag.starts_with('0') { '1' } else { '0' }, &tag[1..]);
    assert!(matches!(h.store.validate_preauth_proof("nonce-a", &format!("{issued}.{flipped}")), Err(AuthError::ChallengeRejected)));
    for bad in ["", "x", ".", "abc.def", &format!("{issued}.")] {
        assert!(matches!(h.store.validate_preauth_proof("nonce-a", bad), Err(AuthError::ChallengeRejected)));
    }
    // A proof issued in the future is refused; an old one expires at 30 minutes.
    let later = {
        h.clock.advance(100);
        h.store.mint_preauth_proof("nonce-a").unwrap()
    };
    h.clock.advance(1799);
    h.store.validate_preauth_proof("nonce-a", &later).unwrap();
    h.clock.advance(1);
    assert!(matches!(h.store.validate_preauth_proof("nonce-a", &later), Err(AuthError::ChallengeRejected)));
    // Minting and validating never write: no table gained a row.
    let conn = raw(&h.data);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM login_transactions"), 0);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM sessions"), 0);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM audit_events"), 0);
}

#[test]
fn preauth_proof_rejects_a_future_issue_time() {
    let h = challenge_harness();
    h.clock.advance(100);
    let proof = h.store.mint_preauth_proof("n").unwrap();
    // A store whose clock is behind the issue time must refuse the proof.
    let dir = temp_root();
    let data = dir.path().join("data");
    let clock = Arc::new(linchpin_auth_server::clock::ManualClock::new(T0));
    let other = Store::open(&data, clock).unwrap();
    assert!(matches!(other.validate_preauth_proof("n", &proof), Err(AuthError::ChallengeRejected)));
}

fn signed_in(h: &mut ChallengeHarness, email: &str, _name: &str, host: u8) -> linchpin_auth_server::store::challenge::Session {
    let started = h.store.start_login(email, peer(host)).unwrap();
    let code = started.code.clone().unwrap();
    h.store.verify_code(&started.transaction_id, &started.csrf_token, &code).unwrap()
}

#[test]
fn session_csrf_is_stable_per_session_and_survives_reopen() {
    let mut h = challenge_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let a = signed_in(&mut h, "ada@example.invalid", "Ada", 1);
    let first = h.store.authorize_session(&a.token).unwrap().unwrap();
    assert_eq!(first.csrf_token, a.csrf_token);
    assert_eq!(first.display_name, "Ada");
    assert!(first.is_admin);
    // Stable across repeated reads and a fresh store instance on the same data.
    h.clock.advance(5);
    assert_eq!(h.store.authorize_session(&a.token).unwrap().unwrap().csrf_token, a.csrf_token);
    let mut reopened = Store::open(&h.data, h.clock.clone()).unwrap();
    assert_eq!(reopened.authorize_session(&a.token).unwrap().unwrap().csrf_token, a.csrf_token);
    // A different session gets a different CSRF, and one's CSRF cannot sign out the other.
    h.clock.advance(61);
    let b = signed_in(&mut h, "ada@example.invalid", "Ada", 2);
    assert_ne!(a.csrf_token, b.csrf_token);
    assert!(matches!(h.store.sign_out(&b.token, &a.csrf_token), Err(AuthError::ChallengeRejected)));
    assert!(h.store.authorize_session(&b.token).unwrap().is_some());
}

#[test]
fn sign_out_revokes_retains_the_row_and_audits_once() {
    let mut h = challenge_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let s = signed_in(&mut h, "ada@example.invalid", "Ada", 1);
    // Wrong or empty CSRF changes nothing.
    for bad in ["", "wrong", &s.token] {
        assert!(matches!(h.store.sign_out(&s.token, bad), Err(AuthError::ChallengeRejected)));
    }
    let conn = raw(&h.data);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM sessions WHERE revoked = 1"), 0);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM audit_events WHERE event = 'sign_out'"), 0);
    h.store.sign_out(&s.token, &s.csrf_token).unwrap();
    assert_eq!(h.store.authorize_session(&s.token).unwrap().map(|a| a.user_id), None);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM sessions"), 1);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM sessions WHERE revoked = 1"), 1);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM audit_events WHERE event = 'sign_out' AND outcome = 'succeeded'"), 1);
    // A second sign-out is rejected and adds no audit row.
    assert!(matches!(h.store.sign_out(&s.token, &s.csrf_token), Err(AuthError::ChallengeRejected)));
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM audit_events WHERE event = 'sign_out'"), 1);
}

#[test]
fn sign_out_rolls_back_when_the_audit_insert_fails() {
    let mut h = challenge_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let s = signed_in(&mut h, "ada@example.invalid", "Ada", 1);
    let conn = raw(&h.data);
    conn.execute_batch("CREATE TRIGGER fail_sign_out BEFORE INSERT ON audit_events WHEN NEW.event = 'sign_out' BEGIN SELECT RAISE(ABORT, 'x'); END;")
        .unwrap();
    assert!(h.store.sign_out(&s.token, &s.csrf_token).is_err());
    // The revoke rolled back with the failed audit: the session still works.
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM sessions WHERE revoked = 1"), 0);
    assert!(h.store.authorize_session(&s.token).unwrap().is_some());
}

#[test]
fn strict_policy_allows_email_for_never_registered_member() {
    let mut h = challenge_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    raw(&h.data).execute("UPDATE firm SET strict_new_device = 1", []).unwrap();
    let started = h.store.start_login("ada@example.invalid", peer(1)).unwrap();
    let session = h.store.verify_code(&started.transaction_id, &started.csrf_token, &started.code.unwrap()).unwrap();
    assert!(h.store.authorize_session(&session.token).unwrap().is_some());
}

#[test]
fn strict_policy_consumes_the_proof_and_creates_no_session() {
    let mut h = challenge_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    raw(&h.data).execute_batch("UPDATE firm SET strict_new_device = 1; UPDATE users SET ever_registered_passkey = 1;").unwrap();
    let started = h.store.start_login("ada@example.invalid", peer(1)).unwrap();
    let code = started.code.clone().unwrap();
    assert!(matches!(h.store.verify_code(&started.transaction_id, &started.csrf_token, &code), Err(AuthError::PasskeyRequired)));
    // Replay is a generic rejection, so the same code is single use.
    assert!(matches!(h.store.verify_code(&started.transaction_id, &started.csrf_token, &code), Err(AuthError::ChallengeRejected)));
    let conn = raw(&h.data);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM sessions"), 0);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM notices"), 0);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM audit_events WHERE event = 'sign_in' AND outcome = 'passkey_required'"), 1);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM login_transactions WHERE consumed = 1"), 1);
}

#[test]
fn challenge_outcomes_are_audited_without_credentials() {
    let mut h = challenge_harness();
    let user = h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let started = h.store.start_login("ada@example.invalid", peer(1)).unwrap();
    let original = started.code.as_ref().unwrap();
    assert!(h.store.verify_code(&started.transaction_id, &started.csrf_token, &different_code(original)).is_err());
    h.clock.advance(60);
    let latest = h.store.resend_code(&started.transaction_id, &started.csrf_token, peer(1)).unwrap().unwrap();
    let session = h.store.verify_code(&started.transaction_id, &started.csrf_token, &latest).unwrap();
    // Two codes are used above. Four more reach the hourly limit of the address.
    for _ in 0..4 {
        h.store.start_login("ada@example.invalid", peer(1)).unwrap();
    }
    let conn = raw(&h.data);
    let before = count(&conn, "SELECT COUNT(*) FROM issuance_events");
    assert!(matches!(h.store.start_login("ada@example.invalid", peer(1)), Err(AuthError::RateLimited)));
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM issuance_events"), before);
    let events: Vec<(String, String, Option<String>)> = conn
        .prepare("SELECT event, outcome, subject_id FROM audit_events WHERE event LIKE 'code_%' ORDER BY id")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(events.iter().any(|(e, o, u)| e == "code_issued" && o == "succeeded" && u.as_deref() == Some(user.id.as_str())));
    assert!(events.iter().any(|(e, o, _)| e == "code_verified" && o == "rejected"));
    assert!(events.iter().any(|(e, o, _)| e == "code_verified" && o == "succeeded"));
    assert!(events.iter().any(|(e, o, _)| e == "code_rate_limited" && o == "rejected"));
    let serialized = serde_json::to_string(&events).unwrap();
    for secret in [original, &latest, &started.transaction_id, &started.csrf_token, &session.token, &session.csrf_token] {
        assert!(!serialized.contains(secret));
    }
    assert!(!serialized.contains("ada@example.invalid"));
}

#[test]
fn challenge_audit_failure_rolls_back_issuance_and_failed_guess() {
    let mut h = challenge_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let conn = raw(&h.data);
    conn.execute_batch(
        "CREATE TRIGGER refuse_code_audit BEFORE INSERT ON audit_events WHEN NEW.event LIKE 'code_%' BEGIN SELECT RAISE(ABORT, 'blocked'); END;",
    )
    .unwrap();
    assert!(h.store.start_login("ada@example.invalid", peer(1)).is_err());
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM login_transactions"), 0);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM issuance_events"), 0);
    conn.execute_batch("DROP TRIGGER refuse_code_audit").unwrap();
    let started = h.store.start_login("ada@example.invalid", peer(1)).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER refuse_code_audit BEFORE INSERT ON audit_events WHEN NEW.event = 'code_verified' BEGIN SELECT RAISE(ABORT, 'blocked'); END;",
    )
    .unwrap();
    let code = started.code.unwrap();
    assert!(matches!(h.store.verify_code(&started.transaction_id, &started.csrf_token, &different_code(&code)), Err(AuthError::Database(_))));
    assert_eq!(count(&conn, "SELECT SUM(failed_attempts) FROM login_transactions"), 0);
    assert!(h.store.verify_code(&started.transaction_id, &started.csrf_token, &code).is_err());
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM sessions"), 0);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM login_transactions WHERE consumed = 1"), 0);
}

#[test]
fn a_verify_that_spends_no_attempt_leaves_no_audit_row() {
    let mut h = challenge_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let started = h.store.start_login("ada@example.invalid", peer(1)).unwrap();
    let code = started.code.clone().unwrap();
    let conn = raw(&h.data);
    let audits = || count(&conn, "SELECT COUNT(*) FROM audit_events");
    let before = audits();
    for _ in 0..20 {
        assert!(matches!(h.store.verify_code("unknown", "0", &code), Err(AuthError::ChallengeRejected)));
        assert!(matches!(h.store.verify_code(&started.transaction_id, "0", &code), Err(AuthError::ChallengeRejected)));
    }
    assert_eq!(audits(), before);
    h.store.verify_code(&started.transaction_id, &started.csrf_token, &code).unwrap();
    let before = audits();
    for _ in 0..20 {
        assert!(matches!(h.store.verify_code(&started.transaction_id, &started.csrf_token, &code), Err(AuthError::ChallengeRejected)));
    }
    assert_eq!(audits(), before);
    // Every guess against an open sign-in is still recorded, up to the limit.
    let second = h.store.start_login("ada@example.invalid", peer(1)).unwrap();
    let wrong = different_code(second.code.as_ref().unwrap());
    let before = count(&conn, "SELECT COUNT(*) FROM audit_events WHERE event = 'code_verified' AND outcome = 'rejected'");
    for _ in 0..20 {
        assert!(h.store.verify_code(&second.transaction_id, &second.csrf_token, &wrong).is_err());
    }
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM audit_events WHERE event = 'code_verified' AND outcome = 'rejected'"), before + 5);
}

#[test]
fn repeated_rate_limits_add_one_audit_row_for_each_window() {
    let mut h = challenge_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let conn = raw(&h.data);
    let limited = || count(&conn, "SELECT COUNT(*) FROM audit_events WHERE event = 'code_rate_limited' AND outcome = 'rejected'");
    let refuse = |h: &mut ChallengeHarness| {
        let refused = (0..40).filter(|_| matches!(h.store.start_login("ada@example.invalid", peer(1)), Err(AuthError::RateLimited))).count();
        assert!(refused >= 20, "{refused}");
    };
    refuse(&mut h);
    assert_eq!(limited(), 1);
    // A later window is recorded again.
    h.clock.advance(24 * 60 * 60 + 1);
    refuse(&mut h);
    assert_eq!(limited(), 2);
}
