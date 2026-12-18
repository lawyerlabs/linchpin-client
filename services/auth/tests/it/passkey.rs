//! #185 passkey and strict new-device policy integration tests. They guard the
//! application state machine, not WebAuthn cryptography: real positive ceremonies
//! need a live authenticator (proven separately with a browser virtual
//! authenticator), so any row that only needs public metadata is inserted by a
//! raw fixture and explicitly is not a credential. Synthetic identities,
//! temporary storage, injected time and no live delivery.
//!
//! Covered: registration session binding and RP/origin context rejection before
//! any ceremony is spent; sign-in start rate limits sharing the email budgets;
//! finish binding/expiry/replay/unknown rejection without a session; removal
//! permission and marker persistence; strict-policy readiness; the same-second
//! grant-before-login recovery flow; grant misuse; audit-failure rollback; and
//! disablement/re-enablement that keeps passkeys but resurrects no ceremony,
//! grant or session.

use super::*;
use linchpin_auth_server::store::UserRecord;
use std::net::IpAddr;
use webauthn_rs::prelude::{Url, Webauthn, WebauthnBuilder};

const ORIGIN: &str = "https://auth.example.invalid";
const RP_ID: &str = "example.invalid";
/// The retired RP a hostname rename leaves behind; a live key under it must not
/// satisfy recovery readiness for the current RP.
const OLD_RP_ID: &str = "old.example.invalid";

struct PasskeyHarness {
    _dir: tempfile::TempDir,
    data: PathBuf,
    store: Store,
    clock: Arc<ManualClock>,
}

fn passkey_harness() -> PasskeyHarness {
    let dir = temp_root();
    let data = dir.path().join("data");
    let clock = Arc::new(ManualClock::new(T0));
    let store = Store::open(&data, clock.clone()).unwrap();
    PasskeyHarness { _dir: dir, data, store, clock }
}

fn webauthn() -> Webauthn {
    WebauthnBuilder::new(RP_ID, &Url::parse(ORIGIN).unwrap()).unwrap().build().unwrap()
}

/// Same RP, different configured origin: a ceremony issued by the real instance
/// must not be finishable under this context.
fn other_origin_webauthn() -> Webauthn {
    WebauthnBuilder::new(RP_ID, &Url::parse("https://other.example.invalid").unwrap()).unwrap().build().unwrap()
}

fn raw(data: &Path) -> rusqlite::Connection {
    let conn = rusqlite::Connection::open(data.join("auth.db")).unwrap();
    conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
    conn
}

fn count(conn: &rusqlite::Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |row| row.get(0)).unwrap()
}

fn count_for(conn: &rusqlite::Connection, sql: &str, id: &str) -> i64 {
    conn.query_row(sql, [id], |row| row.get(0)).unwrap()
}

fn peer(host: u8) -> IpAddr {
    IpAddr::from([10, 9, 0, host])
}

/// A real browser session through the email-code core; strict policy must be
/// off or the member never-registered for this to return.
fn signed_in(store: &mut Store, email: &str, host: u8) -> (String, String) {
    let started = store.start_login(email, peer(host)).unwrap();
    let code = started.code.clone().expect("an active member receives a code");
    let session = store.verify_code(&started.transaction_id, &started.csrf_token, &code).unwrap();
    (session.token, session.csrf_token)
}

fn staff(store: &Store, email: &str) -> UserRecord {
    store.list_users().unwrap().into_iter().find(|user| user.email == email).unwrap()
}

/// A public-metadata row only: `{}` is not library credential state, so this can
/// never authenticate. It is for removal, retention and readiness SQL.
fn fake_passkey(conn: &rusqlite::Connection, id: &str, user_id: &str, rp_id: &str, credential: u8) {
    conn.execute(
        "INSERT INTO passkeys (id, firm_id, user_id, credential_id, rp_id, passkey, created_at, revoked) \
         VALUES (?1, 'firm', ?2, ?3, ?4, '{}', ?5, 0)",
        rusqlite::params![id, user_id, vec![credential], rp_id, T0],
    )
    .unwrap();
}

/// Records the durable "has ever registered" marker registration would set.
fn mark_registered(conn: &rusqlite::Connection, user_id: &str) {
    conn.execute("UPDATE users SET ever_registered_passkey = 1 WHERE id = ?1", [user_id]).unwrap();
}

fn ceremony_count(conn: &rusqlite::Connection, consumed: i64) -> i64 {
    conn.query_row("SELECT COUNT(*) FROM passkey_ceremonies WHERE consumed = ?1", [consumed], |row| row.get(0)).unwrap()
}

fn rejected<T>(result: Result<T, AuthError>) -> bool {
    matches!(result, Err(AuthError::PasskeyRejected))
}

#[test]
fn registration_start_requires_a_live_session_and_the_ceremony_binds_to_it() {
    let mut h = passkey_harness();
    let admin = h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let (token_a, csrf_a) = signed_in(&mut h.store, "ada@example.invalid", 1);
    // A second live session for the same member: registration still binds to the
    // one that started the ceremony, never merely to the user.
    let (token_b, csrf_b) = signed_in(&mut h.store, "ada@example.invalid", 2);
    let webauthn = webauthn();

    // Unknown bearer, wrong CSRF, empty CSRF: no ceremony row is created.
    assert!(matches!(h.store.start_passkey_registration(&webauthn, "unknown-token", &csrf_a), Err(AuthError::NotAuthorized)));
    assert!(matches!(h.store.start_passkey_registration(&webauthn, &token_a, &"0".repeat(64)), Err(AuthError::NotAuthorized)));
    assert!(matches!(h.store.start_passkey_registration(&webauthn, &token_a, ""), Err(AuthError::NotAuthorized)));
    assert_eq!(count(&raw(&h.data), "SELECT COUNT(*) FROM passkey_ceremonies"), 0);

    let started = h.store.start_passkey_registration(&webauthn, &token_a, &csrf_a).unwrap();
    assert!(started.csrf_token.is_none());
    assert_eq!(started.ceremony_id.len(), 32);
    // The browser options name this deployment's RP, never another relying party.
    let options: serde_json::Value = serde_json::from_str(&started.options).unwrap();
    assert!(options.to_string().contains(RP_ID));
    let conn = raw(&h.data);
    let (user_id, kind, rp_id, origin, expires_at): (String, String, String, String, i64) = conn
        .query_row("SELECT user_id, kind, rp_id, origin, expires_at FROM passkey_ceremonies WHERE id = ?1", [&started.ceremony_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?))
        })
        .unwrap();
    assert_eq!((user_id.as_str(), kind.as_str(), rp_id.as_str(), origin.as_str()), (admin.id.as_str(), "registration", RP_ID, ORIGIN));
    assert_eq!(expires_at, T0 + 300);
    drop(conn);

    // A different live session for the same user has the wrong binding: reject
    // without spending the legitimate browser's ceremony.
    assert!(rejected(h.store.finish_passkey_registration(&webauthn, RP_ID, &token_b, &csrf_b, &started.ceremony_id, "{}")));
    // Wrong configured origin and wrong current RP are rejected by the stored
    // context before the ceremony is consumed.
    assert!(rejected(h.store.finish_passkey_registration(&other_origin_webauthn(), RP_ID, &token_a, &csrf_a, &started.ceremony_id, "{}")));
    assert!(rejected(h.store.finish_passkey_registration(&webauthn, "other.invalid", &token_a, &csrf_a, &started.ceremony_id, "{}")));
    let conn = raw(&h.data);
    assert_eq!(ceremony_count(&conn, 0), 1, "context and binding rejects must not spend the ceremony");
    drop(conn);

    // The right context spends the ceremony; malformed credential data fails as
    // the one generic outcome and never creates a passkey or a session.
    assert!(rejected(h.store.finish_passkey_registration(&webauthn, RP_ID, &token_a, &csrf_a, &started.ceremony_id, "not-json")));
    assert!(rejected(h.store.finish_passkey_registration(&webauthn, RP_ID, &token_a, &csrf_a, &started.ceremony_id, "{}")));
    let conn = raw(&h.data);
    assert_eq!(ceremony_count(&conn, 1), 1);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM passkeys"), 0);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM sessions"), 2, "only the two email sessions exist");
}

#[test]
fn passkey_login_start_shares_the_peer_and_subnet_issuance_budgets() {
    let mut h = passkey_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let webauthn = webauthn();
    let shared = peer(1);

    // Four emailed-code starts spend the shared socket-peer budget first (each
    // spends its own address windows plus the peer/subnet windows).
    for i in 0..4 {
        h.store.start_login(&format!("ghost{i}@example.invalid"), shared).unwrap();
    }
    // Six passkey starts fit the remaining peer budget; changing method must not
    // grant a fresh one.
    for _ in 0..6 {
        h.store.start_passkey_login(&webauthn, shared).unwrap();
    }
    let conn = raw(&h.data);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM passkey_ceremonies"), 6);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM issuance_events"), 28);
    drop(conn);

    // The eleventh socket-peer issuance is refused: no ceremony row and no extra
    // issuance event, only the fixed rate-limit audit.
    assert!(matches!(h.store.start_passkey_login(&webauthn, shared), Err(AuthError::RateLimited)));
    let conn = raw(&h.data);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM passkey_ceremonies"), 6);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM issuance_events"), 28, "a refusal must not spend another event");
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM audit_events WHERE event = 'passkey_rate_limited' AND outcome = 'rejected'"), 1);
    drop(conn);

    // The subnet budget (160/hour) is shared across peers in the same /24:
    // sixteen fresh peers may each spend ten, and the seventeenth peer's first
    // start is already over the subnet limit even though its peer window is empty.
    for host in 1..=16u8 {
        for _ in 0..10 {
            h.store.start_passkey_login(&webauthn, IpAddr::from([10, 9, 1, host])).unwrap();
        }
    }
    assert!(matches!(h.store.start_passkey_login(&webauthn, IpAddr::from([10, 9, 1, 17])), Err(AuthError::RateLimited)));
    let conn = raw(&h.data);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM passkey_ceremonies"), 6 + 160);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM issuance_events"), 28 + 320);
}

#[test]
fn passkey_login_finish_rejects_wrong_binding_expiry_replay_and_unknown_without_a_session() {
    let mut h = passkey_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let webauthn = webauthn();

    let first = h.store.start_passkey_login(&webauthn, peer(1)).unwrap();
    let csrf = first.csrf_token.clone().expect("sign-in carries its pre-auth token");
    let options: serde_json::Value = serde_json::from_str(&first.options).unwrap();
    assert!(options.to_string().contains(RP_ID));
    // Wrong browser binding is a reject, not a guess: the ceremony stays live.
    assert!(matches!(h.store.finish_passkey_login(&webauthn, RP_ID, &first.ceremony_id, &"0".repeat(64), "{}"), Err(AuthError::PasskeyRejected)));
    // Unknown ceremony identifier is the same generic outcome.
    assert!(matches!(h.store.finish_passkey_login(&webauthn, RP_ID, "unknown-ceremony", &csrf, "{}"), Err(AuthError::PasskeyRejected)));
    let conn = raw(&h.data);
    assert_eq!(ceremony_count(&conn, 0), 1);
    drop(conn);

    // Expired ceremony: rejected before consumption, never creates a session.
    h.clock.advance(301);
    assert!(matches!(h.store.finish_passkey_login(&webauthn, RP_ID, &first.ceremony_id, &csrf, "{}"), Err(AuthError::PasskeyRejected)));
    let conn = raw(&h.data);
    assert_eq!(ceremony_count(&conn, 0), 1, "an expired ceremony is left for purge, not spent by a race");
    drop(conn);

    // A fresh ceremony with the right binding is spent by malformed credential
    // data; replay cannot try again and no session is created.
    let second = h.store.start_passkey_login(&webauthn, peer(2)).unwrap();
    let second_csrf = second.csrf_token.unwrap();
    assert!(matches!(h.store.finish_passkey_login(&webauthn, RP_ID, &second.ceremony_id, &second_csrf, "not-json"), Err(AuthError::PasskeyRejected)));
    assert!(matches!(h.store.finish_passkey_login(&webauthn, RP_ID, &second.ceremony_id, &second_csrf, "{}"), Err(AuthError::PasskeyRejected)));
    let conn = raw(&h.data);
    assert_eq!(ceremony_count(&conn, 1), 1);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM sessions"), 0);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM notices"), 0);
}

#[test]
fn passkey_removal_requires_self_or_admin_and_keeps_the_registration_marker() {
    let mut h = passkey_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let ada = staff(&h.store, "ada@example.invalid");
    let (admin_token, admin_csrf) = signed_in(&mut h.store, "ada@example.invalid", 1);
    let grace = h.store.create_user(ActorProof::Browser { token: &admin_token, csrf: &admin_csrf }, "grace@example.invalid", "Grace", false).unwrap();
    let (grace_token, grace_csrf) = signed_in(&mut h.store, "grace@example.invalid", 2);
    let conn = raw(&h.data);
    fake_passkey(&conn, "passkey-grace-a", &grace.id, RP_ID, 1);
    fake_passkey(&conn, "passkey-grace-b", &grace.id, RP_ID, 2);
    fake_passkey(&conn, "passkey-admin", &ada.id, RP_ID, 3);
    mark_registered(&conn, &grace.id);
    drop(conn);

    // A live member removes their own key; an active administrator removes
    // another member's key.
    h.store.remove_passkey(ActorProof::Browser { token: &grace_token, csrf: &grace_csrf }, "passkey-grace-a").unwrap();
    h.store.remove_passkey(ActorProof::Browser { token: &admin_token, csrf: &admin_csrf }, "passkey-grace-b").unwrap();
    // Removing someone else's key as a non-administrator is refused, and an
    // unknown or already removed key is not found.
    assert!(matches!(
        h.store.remove_passkey(ActorProof::Browser { token: &grace_token, csrf: &grace_csrf }, "passkey-admin"),
        Err(AuthError::NotAuthorized)
    ));
    assert!(matches!(
        h.store.remove_passkey(ActorProof::Browser { token: &grace_token, csrf: &grace_csrf }, "passkey-grace-a"),
        Err(AuthError::PasskeyNotFound)
    ));
    assert!(matches!(
        h.store.remove_passkey(ActorProof::Browser { token: &grace_token, csrf: &grace_csrf }, "missing"),
        Err(AuthError::PasskeyNotFound)
    ));

    // Removal never clears the ever-registered marker, so enabling the policy
    // later still applies, and removing the last key succeeds.
    assert!(h.store.list_passkeys_for(&grace.id).unwrap().is_empty());
    let conn = raw(&h.data);
    assert_eq!(count_for(&conn, "SELECT ever_registered_passkey FROM users WHERE id = ?1", &grace.id), 1);
    assert_eq!(count_for(&conn, "SELECT COUNT(*) FROM passkeys WHERE user_id = ?1 AND revoked = 1", &grace.id), 2);
}

/// A ready-to-enable firm: one administrator signed in and a second active admin.
struct StrictHarness {
    h: PasskeyHarness,
    admin_token: String,
    admin_csrf: String,
}

fn strict_harness() -> StrictHarness {
    let mut h = passkey_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let (admin_token, admin_csrf) = signed_in(&mut h.store, "ada@example.invalid", 1);
    h.store.create_user(ActorProof::Browser { token: &admin_token, csrf: &admin_csrf }, "bea@example.invalid", "Bea", true).unwrap();
    let _ = signed_in(&mut h.store, "bea@example.invalid", 2);
    StrictHarness { h, admin_token, admin_csrf }
}

fn enable_strict(s: &mut StrictHarness) -> Result<(), AuthError> {
    s.h.store.set_strict_new_device(ActorProof::Browser { token: &s.admin_token, csrf: &s.admin_csrf }, true, RP_ID)
}

#[test]
fn strict_policy_requires_a_second_admin_with_a_live_independent_recovery_path() {
    let mut h = passkey_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let (admin_token, admin_csrf) = signed_in(&mut h.store, "ada@example.invalid", 1);
    let second = h.store.create_user(ActorProof::Browser { token: &admin_token, csrf: &admin_csrf }, "bea@example.invalid", "Bea", true).unwrap();

    // An active second administrator with no live session is not recovery
    // readiness.
    assert!(matches!(
        h.store.set_strict_new_device(ActorProof::Browser { token: &admin_token, csrf: &admin_csrf }, true, RP_ID),
        Err(AuthError::RecoveryNotReady)
    ));
    let _ = signed_in(&mut h.store, "bea@example.invalid", 2);
    // A revoked session is not live.
    raw(&h.data).execute("UPDATE sessions SET revoked = 1 WHERE user_id = ?1", [&second.id]).unwrap();
    assert!(matches!(
        h.store.set_strict_new_device(ActorProof::Browser { token: &admin_token, csrf: &admin_csrf }, true, RP_ID),
        Err(AuthError::RecoveryNotReady)
    ));
    // An expired session is not live either; re-establish the acting admin
    // session after moving past the idle window.
    h.clock.advance(1801);
    let (admin_token, admin_csrf) = signed_in(&mut h.store, "ada@example.invalid", 3);
    assert!(matches!(
        h.store.set_strict_new_device(ActorProof::Browser { token: &admin_token, csrf: &admin_csrf }, true, RP_ID),
        Err(AuthError::RecoveryNotReady)
    ));

    let (live_token, live_csrf) = signed_in(&mut h.store, "bea@example.invalid", 4);
    let conn = raw(&h.data);
    // A registered second admin is only independent if a live key can complete
    // a ceremony for the CURRENT RP; a key retained under the old RP is not.
    mark_registered(&conn, &second.id);
    fake_passkey(&conn, "old-rp-key", &second.id, OLD_RP_ID, 10);
    drop(conn);
    assert!(matches!(
        h.store.set_strict_new_device(ActorProof::Browser { token: &admin_token, csrf: &admin_csrf }, true, RP_ID),
        Err(AuthError::RecoveryNotReady)
    ));
    let conn = raw(&h.data);
    fake_passkey(&conn, "current-rp-key", &second.id, RP_ID, 11);
    drop(conn);
    // A live key for the current RP plus the live authenticated session is
    // independently usable recovery access.
    h.store.set_strict_new_device(ActorProof::Browser { token: &admin_token, csrf: &admin_csrf }, true, RP_ID).unwrap();
    assert!(h.store.strict_new_device().unwrap());
    let conn = raw(&h.data);
    let (outcome, severity): (String, String) = conn
        .query_row("SELECT outcome, severity FROM audit_events WHERE event = 'strict_new_device' ORDER BY id DESC LIMIT 1", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    assert_eq!((outcome.as_str(), severity.as_str()), ("enabled", "high"));
    drop(conn);
    assert!(h.store.authorize_session(&live_token).unwrap().is_some());
    let _ = live_csrf;
}

#[test]
fn strict_policy_still_lets_a_never_registered_member_use_email() {
    let mut s = strict_harness();
    enable_strict(&mut s).unwrap();
    let nina =
        s.h.store.create_user(ActorProof::Browser { token: &s.admin_token, csrf: &s.admin_csrf }, "nina@example.invalid", "Nina", false).unwrap();
    let rita =
        s.h.store.create_user(ActorProof::Browser { token: &s.admin_token, csrf: &s.admin_csrf }, "rita@example.invalid", "Rita", false).unwrap();
    mark_registered(&raw(&s.h.data), &rita.id);

    // Never registered: emailed code alone creates the session.
    let nina_start = s.h.store.start_login("nina@example.invalid", peer(10)).unwrap();
    let nina_code = nina_start.code.unwrap();
    let nina_session = s.h.store.verify_code(&nina_start.transaction_id, &nina_start.csrf_token, &nina_code).unwrap();
    assert_eq!(nina_session.user_id, nina.id);
    // Registered under strict policy: the inbox proof is consumed and no
    // session is created without a recovery grant.
    let rita_start = s.h.store.start_login("rita@example.invalid", peer(11)).unwrap();
    let rita_code = rita_start.code.unwrap();
    assert!(matches!(s.h.store.verify_code(&rita_start.transaction_id, &rita_start.csrf_token, &rita_code), Err(AuthError::PasskeyRequired)));
    let conn = raw(&s.h.data);
    assert_eq!(count_for(&conn, "SELECT COUNT(*) FROM sessions WHERE user_id = ?1", &rita.id), 0);
    let consumed: i64 =
        conn.query_row("SELECT consumed FROM login_transactions WHERE id = ?1", [&rita_start.transaction_id], |row| row.get(0)).unwrap();
    assert_eq!(consumed, 1, "a blocked strict sign-in still consumes the inbox proof");
}

#[test]
fn strict_recovery_grant_must_predate_a_fresh_login_even_in_the_same_second() {
    let mut s = strict_harness();
    enable_strict(&mut s).unwrap();
    let rita =
        s.h.store.create_user(ActorProof::Browser { token: &s.admin_token, csrf: &s.admin_csrf }, "rita@example.invalid", "Rita", false).unwrap();
    mark_registered(&raw(&s.h.data), &rita.id);

    // A login pending before the grant is invalidated by the grant itself, so
    // its code cannot ride the authorization.
    let before = s.h.store.start_login("rita@example.invalid", peer(10)).unwrap();
    let before_code = before.code.unwrap();
    let grant = s.h.store.grant_recovery(ActorProof::Browser { token: &s.admin_token, csrf: &s.admin_csrf }, &rita.id).unwrap();
    assert!(matches!(
        s.h.store.verify_code_with_recovery(&before.transaction_id, &before.csrf_token, &before_code, Some(&grant)),
        Err(AuthError::ChallengeRejected)
    ));

    // No clock movement: a fresh login started after the grant, in the same
    // injected second, succeeds and creates exactly one session.
    let fresh = s.h.store.start_login("rita@example.invalid", peer(11)).unwrap();
    let fresh_code = fresh.code.unwrap();
    let session = s.h.store.verify_code_with_recovery(&fresh.transaction_id, &fresh.csrf_token, &fresh_code, Some(&grant)).unwrap();
    assert_eq!(session.user_id, rita.id);
    let conn = raw(&s.h.data);
    assert_eq!(count_for(&conn, "SELECT consumed FROM recovery_grants WHERE user_id = ?1", &rita.id), 1);
    assert_eq!(count_for(&conn, "SELECT COUNT(*) FROM sessions WHERE user_id = ?1", &rita.id), 1);
    drop(conn);

    // Replaying the spent grant against a fresh login fails closed and consumes
    // that login's inbox proof, never creating a second session.
    let replay = s.h.store.start_login("rita@example.invalid", peer(12)).unwrap();
    let replay_code = replay.code.unwrap();
    assert!(matches!(
        s.h.store.verify_code_with_recovery(&replay.transaction_id, &replay.csrf_token, &replay_code, Some(&grant)),
        Err(AuthError::RecoveryRequired)
    ));
    assert_eq!(count_for(&raw(&s.h.data), "SELECT COUNT(*) FROM sessions WHERE user_id = ?1", &rita.id), 1);
}

#[test]
fn recovery_grant_rejects_wrong_member_expiry_and_replacement() {
    let mut s = strict_harness();
    enable_strict(&mut s).unwrap();
    let rita =
        s.h.store.create_user(ActorProof::Browser { token: &s.admin_token, csrf: &s.admin_csrf }, "rita@example.invalid", "Rita", false).unwrap();
    let sam = s.h.store.create_user(ActorProof::Browser { token: &s.admin_token, csrf: &s.admin_csrf }, "sam@example.invalid", "Sam", false).unwrap();
    let conn = raw(&s.h.data);
    mark_registered(&conn, &rita.id);
    mark_registered(&conn, &sam.id);
    drop(conn);

    // A grant for Rita cannot authenticate Sam.
    let rita_grant = s.h.store.grant_recovery(ActorProof::Browser { token: &s.admin_token, csrf: &s.admin_csrf }, &rita.id).unwrap();
    let sam_start = s.h.store.start_login("sam@example.invalid", peer(10)).unwrap();
    let sam_code = sam_start.code.unwrap();
    assert!(matches!(
        s.h.store.verify_code_with_recovery(&sam_start.transaction_id, &sam_start.csrf_token, &sam_code, Some(&rita_grant)),
        Err(AuthError::RecoveryRequired)
    ));
    let conn = raw(&s.h.data);
    assert_eq!(count_for(&conn, "SELECT COUNT(*) FROM sessions WHERE user_id = ?1", &sam.id), 0);
    // A membership mismatch does not spend the grant.
    assert_eq!(count_for(&conn, "SELECT COUNT(*) FROM recovery_grants WHERE user_id = ?1 AND consumed = 0 AND revoked = 0", &rita.id), 1);
    drop(conn);

    // Expiry: a grant older than fifteen minutes cannot be used by a fresh
    // login created after it expired.
    let expiring = s.h.store.grant_recovery(ActorProof::Browser { token: &s.admin_token, csrf: &s.admin_csrf }, &rita.id).unwrap();
    s.h.clock.advance(901);
    let after_expiry = s.h.store.start_login("rita@example.invalid", peer(11)).unwrap();
    let after_code = after_expiry.code.unwrap();
    assert!(matches!(
        s.h.store.verify_code_with_recovery(&after_expiry.transaction_id, &after_expiry.csrf_token, &after_code, Some(&expiring)),
        Err(AuthError::RecoveryRequired)
    ));

    // Replacement: only the newest grant for a member is ever usable.
    let older = s.h.store.grant_recovery(ActorProof::Browser { token: &s.admin_token, csrf: &s.admin_csrf }, &rita.id).unwrap();
    let newer = s.h.store.grant_recovery(ActorProof::Browser { token: &s.admin_token, csrf: &s.admin_csrf }, &rita.id).unwrap();
    let older_start = s.h.store.start_login("rita@example.invalid", peer(12)).unwrap();
    let older_code = older_start.code.unwrap();
    assert!(matches!(
        s.h.store.verify_code_with_recovery(&older_start.transaction_id, &older_start.csrf_token, &older_code, Some(&older)),
        Err(AuthError::RecoveryRequired)
    ));
    let newer_start = s.h.store.start_login("rita@example.invalid", peer(13)).unwrap();
    let newer_code = newer_start.code.unwrap();
    s.h.store.verify_code_with_recovery(&newer_start.transaction_id, &newer_start.csrf_token, &newer_code, Some(&newer)).unwrap();
    let conn = raw(&s.h.data);
    assert_eq!(count_for(&conn, "SELECT COUNT(*) FROM recovery_grants WHERE user_id = ?1 AND consumed = 0 AND revoked = 0", &rita.id), 0);
}

#[test]
fn recovery_grant_rejects_inactive_target_and_inactive_grantor() {
    let mut s = strict_harness();
    enable_strict(&mut s).unwrap();
    let rita =
        s.h.store.create_user(ActorProof::Browser { token: &s.admin_token, csrf: &s.admin_csrf }, "rita@example.invalid", "Rita", false).unwrap();
    s.h.store.set_user_active(ActorProof::Browser { token: &s.admin_token, csrf: &s.admin_csrf }, &rita.id, false).unwrap();
    assert!(matches!(
        s.h.store.grant_recovery(ActorProof::Browser { token: &s.admin_token, csrf: &s.admin_csrf }, &rita.id),
        Err(AuthError::UserNotFound)
    ));
    s.h.store.set_user_active(ActorProof::Browser { token: &s.admin_token, csrf: &s.admin_csrf }, &rita.id, true).unwrap();

    // An inactive grantor cannot authorize anyone: a second admin disables Ada,
    // which revokes Ada's sessions and issued grants in the same transaction.
    let _cleo =
        s.h.store.create_user(ActorProof::Browser { token: &s.admin_token, csrf: &s.admin_csrf }, "cleo@example.invalid", "Cleo", true).unwrap();
    let (cleo_token, cleo_csrf) = signed_in(&mut s.h.store, "cleo@example.invalid", 5);
    let ada = staff(&s.h.store, "ada@example.invalid");
    s.h.store.set_user_active(ActorProof::Browser { token: &cleo_token, csrf: &cleo_csrf }, &ada.id, false).unwrap();
    assert!(matches!(
        s.h.store.grant_recovery(ActorProof::Browser { token: &s.admin_token, csrf: &s.admin_csrf }, &rita.id),
        Err(AuthError::NotAuthorized)
    ));
}

#[test]
fn audit_failure_rolls_back_grant_creation_invalidation_and_consumption() {
    let mut s = strict_harness();
    enable_strict(&mut s).unwrap();
    let rita =
        s.h.store.create_user(ActorProof::Browser { token: &s.admin_token, csrf: &s.admin_csrf }, "rita@example.invalid", "Rita", false).unwrap();
    mark_registered(&raw(&s.h.data), &rita.id);
    let existing = s.h.store.grant_recovery(ActorProof::Browser { token: &s.admin_token, csrf: &s.admin_csrf }, &rita.id).unwrap();
    let pending = s.h.store.start_login("rita@example.invalid", peer(10)).unwrap();
    let pending_code = pending.code.unwrap();
    // Fail the audit write while preserving its existing foreign-key references.
    raw(&s.h.data)
        .execute_batch(
            "CREATE TRIGGER fail_recovery_audit BEFORE INSERT ON audit_events \
         WHEN NEW.event = 'recovery_granted' BEGIN SELECT RAISE(ABORT, 'audit failure'); END;",
        )
        .unwrap();
    assert!(matches!(
        s.h.store.grant_recovery(ActorProof::Browser { token: &s.admin_token, csrf: &s.admin_csrf }, &rita.id),
        Err(AuthError::Database(_))
    ));
    let conn = raw(&s.h.data);
    assert_eq!(count_for(&conn, "SELECT COUNT(*) FROM recovery_grants WHERE user_id = ?1", &rita.id), 1);
    assert_eq!(
        count_for(&conn, "SELECT COUNT(*) FROM recovery_grants WHERE user_id = ?1 AND revoked = 0 AND consumed = 0", &rita.id),
        1,
        "the new grant and the old grant's revocation must roll back"
    );
    let consumed: i64 = conn.query_row("SELECT consumed FROM login_transactions WHERE id = ?1", [&pending.transaction_id], |row| row.get(0)).unwrap();
    assert_eq!(consumed, 0, "the grant's login invalidation must roll back");
    drop(conn);

    // Fail after the grant and login are consumed and the session inserted.
    let conn = raw(&s.h.data);
    conn.execute_batch(
        "DROP TRIGGER fail_recovery_audit; \
         CREATE TRIGGER fail_sign_in_audit BEFORE INSERT ON audit_events \
         WHEN NEW.event = 'sign_in' BEGIN SELECT RAISE(ABORT, 'audit failure'); END;",
    )
    .unwrap();
    drop(conn);
    assert!(matches!(
        s.h.store.verify_code_with_recovery(&pending.transaction_id, &pending.csrf_token, &pending_code, Some(&existing)),
        Err(AuthError::Database(_))
    ));
    let conn = raw(&s.h.data);
    assert_eq!(count_for(&conn, "SELECT COUNT(*) FROM sessions WHERE user_id = ?1", &rita.id), 0);
    assert_eq!(count_for(&conn, "SELECT COUNT(*) FROM notices WHERE user_id = ?1", &rita.id), 0);
    assert_eq!(
        count_for(&conn, "SELECT COUNT(*) FROM recovery_grants WHERE user_id = ?1 AND consumed = 0 AND revoked = 0", &rita.id),
        1,
        "the consumed grant must roll back with the session"
    );
    let consumed: i64 = conn.query_row("SELECT consumed FROM login_transactions WHERE id = ?1", [&pending.transaction_id], |row| row.get(0)).unwrap();
    assert_eq!(consumed, 0);
}

#[test]
fn disablement_cancels_ceremonies_and_grants_but_re_enablement_keeps_registered_passkeys() {
    let mut h = passkey_harness();
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let (admin_token, admin_csrf) = signed_in(&mut h.store, "ada@example.invalid", 1);
    let grace = h.store.create_user(ActorProof::Browser { token: &admin_token, csrf: &admin_csrf }, "grace@example.invalid", "Grace", false).unwrap();
    let (grace_token, grace_csrf) = signed_in(&mut h.store, "grace@example.invalid", 2);
    let conn = raw(&h.data);
    fake_passkey(&conn, "grace-live-key", &grace.id, RP_ID, 20);
    mark_registered(&conn, &grace.id);
    drop(conn);
    let webauthn = webauthn();

    // A registration ceremony, a grant, then a pending login and an unbound
    // discoverable ceremony: all must die with the disablement transaction.
    let registration = h.store.start_passkey_registration(&webauthn, &grace_token, &grace_csrf).unwrap();
    let _grant = h.store.grant_recovery(ActorProof::Browser { token: &admin_token, csrf: &admin_csrf }, &grace.id).unwrap();
    let pending = h.store.start_login("grace@example.invalid", peer(3)).unwrap();
    let discoverable = h.store.start_passkey_login(&webauthn, peer(4)).unwrap();
    let discoverable_csrf = discoverable.csrf_token.clone().unwrap();
    h.store.set_user_active(ActorProof::Browser { token: &admin_token, csrf: &admin_csrf }, &grace.id, false).unwrap();

    let conn = raw(&h.data);
    assert_eq!(
        count_for(&conn, "SELECT COUNT(*) FROM passkeys WHERE user_id = ?1 AND revoked = 0", &grace.id),
        1,
        "registered passkeys are retained"
    );
    assert_eq!(ceremony_count(&conn, 1), 2);
    assert_eq!(count_for(&conn, "SELECT COUNT(*) FROM recovery_grants WHERE user_id = ?1 AND revoked = 1", &grace.id), 1);
    assert_eq!(count_for(&conn, "SELECT COUNT(*) FROM sessions WHERE user_id = ?1 AND revoked = 0", &grace.id), 0);
    let login_consumed: i64 =
        conn.query_row("SELECT consumed FROM login_transactions WHERE id = ?1", [&pending.transaction_id], |row| row.get(0)).unwrap();
    assert_eq!(login_consumed, 1);
    drop(conn);

    // Re-enablement restores no session, ceremony or grant.
    h.store.set_user_active(ActorProof::Browser { token: &admin_token, csrf: &admin_csrf }, &grace.id, true).unwrap();
    let conn = raw(&h.data);
    assert_eq!(count_for(&conn, "SELECT COUNT(*) FROM sessions WHERE user_id = ?1 AND revoked = 0", &grace.id), 0);
    assert_eq!(ceremony_count(&conn, 0), 0);
    assert_eq!(count_for(&conn, "SELECT COUNT(*) FROM recovery_grants WHERE user_id = ?1 AND revoked = 0", &grace.id), 0);
    assert_eq!(count_for(&conn, "SELECT COUNT(*) FROM passkeys WHERE user_id = ?1 AND revoked = 0", &grace.id), 1);
    drop(conn);

    // The old ceremonies cannot be finished: the revoked session is refused and
    // the cancelled discoverable ceremony is already spent. Neither adds a
    // passkey or a session.
    assert!(matches!(
        h.store.finish_passkey_registration(&webauthn, RP_ID, &grace_token, &grace_csrf, &registration.ceremony_id, "{}"),
        Err(AuthError::NotAuthorized)
    ));
    assert!(matches!(
        h.store.finish_passkey_login(&webauthn, RP_ID, &discoverable.ceremony_id, &discoverable_csrf, "{}"),
        Err(AuthError::PasskeyRejected)
    ));
    // A freshly signed-in member starts a new ceremony: re-enablement does not
    // permanently block registration.
    let (grace_token, grace_csrf) = signed_in(&mut h.store, "grace@example.invalid", 5);
    let fresh = h.store.start_passkey_registration(&webauthn, &grace_token, &grace_csrf).unwrap();
    let conn = raw(&h.data);
    assert_eq!(count_for(&conn, "SELECT COUNT(*) FROM passkey_ceremonies WHERE id = ?1", &fresh.ceremony_id), 1);
    assert_eq!(count_for(&conn, "SELECT COUNT(*) FROM sessions WHERE user_id = ?1 AND revoked = 0", &grace.id), 1);
}
