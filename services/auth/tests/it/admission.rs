//! Online admission (ADR 0013): installation identity, audience-bound
//! delegation, service-credential binding and the check API's phases, denials
//! and wire shape. Synthetic identities, temporary storage, injected time.

use super::*;
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use linchpin_auth_server::{
    clock::Clock,
    mail::{FakeSink, MailTransport},
    router,
    store::admission::{
        AI_AUDIENCE, CheckOutcome, CheckRequest, DRAFT_STAFF_AUDIENCE, Decision, DenyReason, FINANCE_STAFF_AUDIENCE, LINCHPIN_APP_SESSION_AUDIENCE,
        PLUGINS_AUDIENCE, PLUGINS_STAFF_AUDIENCE, Phase, REGISTER_STAFF_AUDIENCE, Registry, SHARE_AUDIENCE, SHARE_STAFF_AUDIENCE, SIGN_AUDIENCE,
        SIGN_STAFF_AUDIENCE, TIME_STAFF_AUDIENCE, Target,
    },
};
use sha2::{Digest, Sha256};
use std::net::{IpAddr, Ipv4Addr};
use tower::ServiceExt;

const PRODUCT: &str = "lps_00000000000000000000000000000001";
fn registry() -> Registry {
    Registry::builtin()
}

struct W {
    store: Store,
    clock: Arc<ManualClock>,
    _dir: tempfile::TempDir,
    data: PathBuf,
}

fn world() -> W {
    let dir = temp_root();
    let data = dir.path().join("data");
    let clock = Arc::new(ManualClock::new(T0));
    let mut store = Store::open(&data, clock.clone()).unwrap().with_registry(registry());
    store.bootstrap("ada@example.invalid", "Ada").unwrap();
    store.init_installation().unwrap();
    W { store, clock, _dir: dir, data }
}

/// A live browser session for `email`; returns the session token.
fn signed_in(store: &mut Store, email: &str) -> String {
    let started = store.start_login(email, IpAddr::V4(Ipv4Addr::new(10, 9, 0, 1))).unwrap();
    store.verify_code(&started.transaction_id, &started.csrf_token, &started.code.unwrap()).unwrap().token
}

/// A member created by Ada; returns the user id.
fn add_member(store: &mut Store, email: &str, admin: bool) -> String {
    let started = store.start_login("ada@example.invalid", IpAddr::V4(Ipv4Addr::new(10, 9, 0, 2))).unwrap();
    let s = store.verify_code(&started.transaction_id, &started.csrf_token, &started.code.unwrap()).unwrap();
    store.create_user(ActorProof::Browser { token: &s.token, csrf: &s.csrf_token }, email, "Member", admin).unwrap().id
}

fn raw(data: &Path) -> rusqlite::Connection {
    rusqlite::Connection::open(data.join("auth.db")).unwrap()
}

fn user_id(w: &W, email: &str) -> String {
    raw(&w.data).query_row("SELECT id FROM users WHERE email = ?1", [email], |r| r.get(0)).unwrap()
}

fn service(w: &mut W, audience: &str) -> String {
    w.store.mint_service_credential(audience, PRODUCT).unwrap().1.to_string()
}

/// A delegated token for one audience. Auth refuses a management audience to
/// staff, so staff can hold such a token only when they lost the administrator
/// role after its issue. This helper makes that case.
fn delegated(w: &mut W, session: &str, audience: &str) -> String {
    match w.store.session_delegate(session, audience) {
        Ok(issued) => issued.delegated.token.to_string(),
        Err(AuthError::AdminRequired) => {
            let role = |admin: i64| {
                raw(&w.data)
                    .execute(
                        "UPDATE users SET is_admin = ?1 WHERE id = (SELECT user_id FROM sessions WHERE id = ?2)",
                        rusqlite::params![admin, hex_sha(session)],
                    )
                    .unwrap();
            };
            role(1);
            let token = w.store.session_delegate(session, audience).unwrap().delegated.token.to_string();
            role(0);
            token
        }
        Err(error) => panic!("{error:?}"),
    }
}

fn req(token: &str, operation: &str, phase: Phase, kind: &str, id: &str, user: Option<&str>) -> CheckRequest {
    CheckRequest {
        version: 1,
        request_id: "a".repeat(32),
        audience: SHARE_AUDIENCE.into(),
        product_installation_id: PRODUCT.into(),
        operation: operation.into(),
        phase,
        target: Target { kind: kind.into(), id: id.into(), auth_user_id: user.map(str::to_owned) },
        subject_token: token.into(),
    }
}

fn decide(w: &mut W, svc: &str, request: &CheckRequest) -> Decision {
    match w.store.admission_check(svc, request).unwrap() {
        CheckOutcome::Decided(d) => *d,
        other => panic!("expected a decision, got {other:?}"),
    }
}

fn denied(d: &Decision, reason: DenyReason) {
    assert_eq!(d.decision, "deny");
    assert_eq!(d.deny_reason, Some(reason));
    assert!(d.user_id.is_none() && d.device_id.is_none() && d.firm_id.is_none(), "a deny discloses no identity");
}

fn install_check(w: &mut W, token: &str, svc: &str, phase: Phase) -> Decision {
    decide(w, svc, &req(token, "share.readiness.read", phase, "share_installation", PRODUCT, None))
}

const AI_OPERATIONS: &[&str] =
    &["ai.activity.read", "ai.provider.read", "ai.provider.connect", "ai.provider.disconnect", "ai.model.read", "ai.model.update", "ai.model.test"];

fn ai_check(w: &mut W, token: &str, svc: &str, operation: &str) -> Decision {
    let mut r = req(token, operation, Phase::Admission, "ai_installation", PRODUCT, None);
    r.audience = AI_AUDIENCE.into();
    decide(w, svc, &r)
}

#[test]
fn ai_management_admits_administrators_for_all_registered_operations() {
    let mut w = world();
    let pair = signed_in(&mut w.store, "ada@example.invalid");
    let token = delegated(&mut w, &pair, AI_AUDIENCE);
    let svc = service(&mut w, AI_AUDIENCE);
    for operation in AI_OPERATIONS {
        assert_eq!(ai_check(&mut w, &token, &svc, operation).decision, "allow", "{operation}");
    }
}

#[test]
fn ai_management_denies_staff_for_all_registered_operations() {
    let mut w = world();
    add_member(&mut w.store, "bo@example.invalid", false);
    let pair = signed_in(&mut w.store, "bo@example.invalid");
    let token = delegated(&mut w, &pair, AI_AUDIENCE);
    let svc = service(&mut w, AI_AUDIENCE);
    for operation in AI_OPERATIONS {
        denied(&ai_check(&mut w, &token, &svc, operation), DenyReason::NotPermitted);
    }
}

#[test]
fn ai_management_denies_unknown_operations() {
    let mut w = world();
    let pair = signed_in(&mut w.store, "ada@example.invalid");
    let token = delegated(&mut w, &pair, AI_AUDIENCE);
    let svc = service(&mut w, AI_AUDIENCE);
    denied(&ai_check(&mut w, &token, &svc, "ai.provider.delete"), DenyReason::UnknownOperation);
}

#[test]
fn installation_is_minted_once_with_a_stable_random_format() {
    let dir = temp_root();
    let mut store = Store::open(&dir.path().join("data"), Arc::new(ManualClock::new(T0))).unwrap();
    assert_eq!(store.installation_id().unwrap(), None);
    let id = store.init_installation().unwrap();
    assert!(id.starts_with("lpa_") && id.len() == 36 && id[4..].bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
    assert!(matches!(store.init_installation(), Err(AuthError::AlreadyInstalled)));
    assert_eq!(store.installation_id().unwrap(), Some(id));
}

#[test]
fn two_installations_with_the_same_firm_key_do_not_accept_each_others_credentials() {
    let mut a = world();
    let mut b = world();
    assert_ne!(a.store.installation_id().unwrap(), b.store.installation_id().unwrap());
    let pair_b = signed_in(&mut b.store, "ada@example.invalid");
    let token_b = delegated(&mut b, &pair_b, SHARE_AUDIENCE);
    let svc_a = service(&mut a, SHARE_AUDIENCE);
    let d = install_check(&mut a, &token_b, &svc_a, Phase::Admission);
    denied(&d, DenyReason::NotAuthenticated);
    assert_eq!(d.auth_installation_id, a.store.installation_id().unwrap().unwrap());
    // A service credential from B is unknown to A.
    let svc_b = service(&mut b, SHARE_AUDIENCE);
    let pair_a = signed_in(&mut a.store, "ada@example.invalid");
    let token_a = delegated(&mut a, &pair_a, SHARE_AUDIENCE);
    let request = req(&token_a, "share.readiness.read", Phase::Admission, "share_installation", PRODUCT, None);
    assert!(matches!(a.store.admission_check(&svc_b, &request).unwrap(), CheckOutcome::Unauthenticated));
}

#[test]
fn delegation_needs_installation_registered_audience_and_a_live_session() {
    let dir = temp_root();
    let clock = Arc::new(ManualClock::new(T0));
    let mut store = Store::open(&dir.path().join("data"), clock.clone()).unwrap();
    store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let session = signed_in(&mut store, "ada@example.invalid");
    assert!(matches!(store.session_delegate(&session, SHARE_AUDIENCE), Err(AuthError::AdmissionUnavailable)));
    store.init_installation().unwrap();
    assert!(matches!(store.session_delegate(&session, "linchpin:unknown"), Err(AuthError::InvalidRequest)));
    assert!(matches!(store.session_delegate(&"0".repeat(64), SHARE_AUDIENCE), Err(AuthError::ChallengeRejected)));
    let d = store.session_delegate(&session, SHARE_AUDIENCE).unwrap().delegated;
    assert_eq!(d.expires_at, T0 + 300);
    assert_eq!(d.audience, SHARE_AUDIENCE);
    assert_eq!(d.auth_installation_id, store.installation_id().unwrap().unwrap());
    assert_eq!(d.token.len(), 64);
    let c = raw(&dir.path().join("data"));
    let stored: i64 = c.query_row("SELECT COUNT(*) FROM delegated_tokens WHERE hash = ?1", [hex_sha(&d.token)], |r| r.get(0)).unwrap();
    assert_eq!(stored, 1);
    let plain: i64 = c.query_row("SELECT COUNT(*) FROM delegated_tokens WHERE hash = ?1", [d.token.as_str()], |r| r.get(0)).unwrap();
    assert_eq!(plain, 0, "only the hash is stored");
}

/// Puts a current database back at version 11, with the tables that version 12 drops.
fn downgrade_to_v11(data: &Path) {
    let conn = raw(data);
    conn.execute_batch("ALTER TABLE bootstrap_links DROP COLUMN host_recovery; DROP TABLE delegated_tokens;").unwrap();
    conn.execute_batch(include_str!("../../src/store/schema_v5.sql")).unwrap();
    conn.execute_batch(
        "CREATE TABLE delegated_tokens (hash TEXT, device_id TEXT, user_id TEXT, audience TEXT, expires_at INTEGER, created_at INTEGER);",
    )
    .unwrap();
    conn.execute_batch(include_str!("../../src/store/schema_v7.sql")).unwrap();
    conn.execute_batch("PRAGMA user_version = 11;").unwrap();
}

#[test]
fn upgrade_ends_every_desktop_sign_in_and_keeps_browser_sessions() {
    let mut w = world();
    let session = signed_in(&mut w.store, "ada@example.invalid");
    let svc = service(&mut w, SHARE_AUDIENCE);
    let ada = user_id(&w, "ada@example.invalid");
    downgrade_to_v11(&w.data);
    let (from_device, from_session) = ("d".repeat(64), "e".repeat(64));
    let c = raw(&w.data);
    c.execute_batch(&format!(
        "INSERT INTO devices VALUES ('live', 'firm', '{ada}', 'laptop', {T0}, {T0} + 9999, 0, NULL), \
                                    ('gone', 'firm', '{ada}', 'old', {T0}, {T0} + 9999, 1, {T0});
         INSERT INTO device_tokens VALUES ('h', 'live', 'refresh', {T0} + 9999, NULL, NULL, NULL, {T0});
         INSERT INTO native_codes VALUES ('c', 'firm', '{ada}', 's', 's', 'u', 'c', {T0} + 120, 0, {T0});
         INSERT INTO delegated_tokens VALUES ('{}', 'live', NULL, '{ada}', '{SHARE_AUDIENCE}', {T0} + 300, {T0}), \
                                             ('{}', NULL, '{}', '{ada}', '{SHARE_AUDIENCE}', {T0} + 300, {T0});
         DELETE FROM notices;
         INSERT INTO notices (id, firm_id, user_id, event_id, event, created_at, delivered, attempts, deliver_after, device_label) \
             SELECT 'n', 'firm', '{ada}', MAX(id), 'new_device', {T0}, 0, 0, {T0}, 'laptop' FROM audit_events;",
        hex_sha(&from_device),
        hex_sha(&from_session),
        hex_sha(&session),
    ))
    .unwrap();
    drop(c);

    w.store = Store::open(&w.data, w.clock.clone()).unwrap().with_registry(registry());

    denied(&install_check(&mut w, &from_device, &svc, Phase::Admission), DenyReason::NotAuthenticated);
    assert_eq!(install_check(&mut w, &from_session, &svc, Phase::Admission).decision, "allow");
    assert!(w.store.authorize_session(&session).unwrap().is_some(), "the browser stays signed in");
    let c = raw(&w.data);
    let left: i64 =
        c.query_row("SELECT COUNT(*) FROM sqlite_master WHERE name IN ('native_codes', 'devices', 'device_tokens')", [], |r| r.get(0)).unwrap();
    assert_eq!(left, 0, "no desktop credential stays on disk");
    let ended: Vec<String> = c
        .prepare("SELECT subject_id FROM audit_events WHERE event = 'device_revoked'")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(ended, ["live"], "each live device leaves one audit row");
    let notices = w.store.due_notices(10).unwrap();
    assert_eq!(notices.iter().map(|n| n.event.as_str()).collect::<Vec<_>>(), ["new_session"], "a waiting notice still reaches the member");
}

fn hex_sha(value: &str) -> String {
    Sha256::digest(value.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn an_administrator_is_allowed_every_registered_share_operation_in_its_phases() {
    let mut w = world();
    let bob = add_member(&mut w.store, "bob@example.invalid", false);
    let pair = signed_in(&mut w.store, "ada@example.invalid");
    let token = delegated(&mut w, &pair, SHARE_AUDIENCE);
    let svc = service(&mut w, SHARE_AUDIENCE);
    let ada = user_id(&w, "ada@example.invalid");
    let cases: Vec<(&str, &str, &str, bool)> = vec![
        ("share.readiness.read", "share_installation", PRODUCT, false),
        ("share.sender.list", "share_installation", PRODUCT, false),
        ("share.sender.add", "auth_user", &bob, true),
        ("share.sender.disable", "share_sender", "snd_1", false),
        ("share.sender.enable", "share_sender", "snd_1", false),
        ("share.enrolment_code.issue", "share_sender", "snd_1", true),
        ("share.device.list", "share_sender", "snd_1", false),
        ("share.device.revoke", "share_device", "dev_1", false),
        ("share.verification.synthetic", "share_installation", PRODUCT, false),
    ];
    for (op, kind, id, user) in cases {
        let mutation = !op.contains(".read") && !op.contains(".list");
        let phases: &[Phase] = if mutation { &[Phase::Admission, Phase::Effect, Phase::Disclosure] } else { &[Phase::Admission, Phase::Disclosure] };
        for &phase in phases {
            let with_user = user && phase != Phase::Admission;
            let target_user = if with_user { Some(if kind == "auth_user" { id } else { bob.as_str() }) } else { None };
            let d = decide(&mut w, &svc, &req(&token, op, phase, kind, id, target_user));
            assert_eq!(d.decision, "allow", "{op} {phase:?}: {:?}", d.deny_reason);
            assert_eq!((d.user_id.as_deref(), d.firm_id.as_deref()), (Some(ada.as_str()), Some("firm")));
            assert_eq!(d.device_id.as_deref(), Some(hex_sha(&pair).as_str()));
            assert_eq!((d.operation.as_str(), d.phase, d.policy_version), (op, phase, 5));
        }
        // A phase the operation does not have is refused, not widened.
        if !mutation {
            denied(&decide(&mut w, &svc, &req(&token, op, Phase::Effect, kind, id, None)), DenyReason::InvalidTarget);
        }
    }
}

#[test]
fn a_member_who_is_not_an_administrator_is_denied_in_every_phase_including_error_disclosure() {
    let mut w = world();
    add_member(&mut w.store, "bob@example.invalid", false);
    let pair = signed_in(&mut w.store, "bob@example.invalid");
    let token = delegated(&mut w, &pair, SHARE_AUDIENCE);
    let svc = service(&mut w, SHARE_AUDIENCE);
    for phase in [Phase::Admission, Phase::Disclosure] {
        denied(&install_check(&mut w, &token, &svc, phase), DenyReason::NotPermitted);
    }
    denied(
        &decide(&mut w, &svc, &req(&token, "share.sender.disable", Phase::Disclosure, "operation_error", PRODUCT, None)),
        DenyReason::NotPermitted,
    );
}

#[test]
fn audience_isolation_in_both_directions() {
    let mut w = world();
    let pair = signed_in(&mut w.store, "ada@example.invalid");
    let ai_token = delegated(&mut w, &pair, AI_AUDIENCE);
    let share_token = delegated(&mut w, &pair, SHARE_AUDIENCE);
    let share_svc = service(&mut w, SHARE_AUDIENCE);
    let ai_svc = w.store.mint_service_credential(AI_AUDIENCE, PRODUCT).unwrap().1.to_string();
    // An AI token presented to Share is denied; a Share token presented as AI too.
    denied(&install_check(&mut w, &ai_token, &share_svc, Phase::Admission), DenyReason::WrongAudience);
    let mut ai_req = req(&share_token, "ai.activity.read", Phase::Admission, "ai_installation", PRODUCT, None);
    ai_req.audience = AI_AUDIENCE.into();
    denied(&decide(&mut w, &ai_svc, &ai_req), DenyReason::WrongAudience);
    // The same model admits the AI audience with its own operation.
    ai_req.subject_token = ai_token.clone();
    assert_eq!(decide(&mut w, &ai_svc, &ai_req).decision, "allow");
    // A Share service credential that names the AI audience gets no decision.
    let mut forged = req(&ai_token, "ai.activity.read", Phase::Admission, "ai_installation", PRODUCT, None);
    forged.audience = AI_AUDIENCE.into();
    assert!(matches!(w.store.admission_check(&share_svc, &forged).unwrap(), CheckOutcome::Forbidden));
    // Nor may a Share operation run under the AI audience.
    let mut cross = req(&ai_token, "share.readiness.read", Phase::Admission, "share_installation", PRODUCT, None);
    cross.audience = AI_AUDIENCE.into();
    denied(&decide(&mut w, &ai_svc, &cross), DenyReason::UnknownOperation);
}

#[test]
fn staff_audiences_allow_their_own_operations_and_deny_the_other_audiences_operations() {
    let mut w = world();
    let pair = signed_in(&mut w.store, "ada@example.invalid");

    // Sign staff audience: sign.submission.send + sign.submission.read.
    let sign_token = delegated(&mut w, &pair, SIGN_STAFF_AUDIENCE);
    let sign_svc = service(&mut w, SIGN_STAFF_AUDIENCE);
    let sub_id = "sub_00000000000000000000000000000001";
    let ada = user_id(&w, "ada@example.invalid");
    let mut r = req(&sign_token, "sign.submission.send", Phase::Admission, "sign_submission", sub_id, Some(&ada));
    r.audience = SIGN_STAFF_AUDIENCE.into();
    let d = decide(&mut w, &sign_svc, &r);
    assert_eq!(d.decision, "allow", "sign.submission.send admission: {:?}", d.deny_reason);
    r.operation = "sign.submission.read".into();
    let d = decide(&mut w, &sign_svc, &r);
    assert_eq!(d.decision, "allow", "sign.submission.read admission: {:?}", d.deny_reason);
    // A sign-staff credential presented with a share-management audience gets Forbidden (wrong binding).
    let cross = req(&sign_token, "share.readiness.read", Phase::Admission, "share_installation", PRODUCT, None);
    // audience stays SHARE_AUDIENCE (default from req()), but svc is bound to SIGN_STAFF_AUDIENCE.
    assert!(matches!(w.store.admission_check(&sign_svc, &cross).unwrap(), CheckOutcome::Forbidden));

    // Share staff audience: share.own.publish / list / delete.
    let share_token = delegated(&mut w, &pair, SHARE_STAFF_AUDIENCE);
    let share_svc = service(&mut w, SHARE_STAFF_AUDIENCE);
    let share_id = "shr_00000000000000000000000000000001";
    let mut r2 = req(&share_token, "share.own.publish", Phase::Admission, "share", share_id, None);
    r2.audience = SHARE_STAFF_AUDIENCE.into();
    let d = decide(&mut w, &share_svc, &r2);
    assert_eq!(d.decision, "allow", "share.own.publish admission: {:?}", d.deny_reason);
    r2.operation = "share.own.list".into();
    r2.target = Target { kind: "share_installation".into(), id: PRODUCT.into(), auth_user_id: None };
    let d = decide(&mut w, &share_svc, &r2);
    assert_eq!(d.decision, "allow", "share.own.list admission: {:?}", d.deny_reason);
    r2.operation = "share.own.delete".into();
    r2.target = Target { kind: "share".into(), id: share_id.into(), auth_user_id: None };
    let d = decide(&mut w, &share_svc, &r2);
    assert_eq!(d.decision, "allow", "share.own.delete admission: {:?}", d.deny_reason);
    // A share-staff token cannot name a sign-management operation: UnknownOperation.
    r2.operation = "sign.plan.read".into();
    r2.target = Target { kind: "plan_installation".into(), id: PRODUCT.into(), auth_user_id: None };
    denied(&decide(&mut w, &share_svc, &r2), DenyReason::UnknownOperation);
    // A share-staff credential presented with a sign-staff audience gets Forbidden.
    r2.audience = SIGN_STAFF_AUDIENCE.into();
    assert!(matches!(w.store.admission_check(&share_svc, &r2).unwrap(), CheckOutcome::Forbidden));

    // Token-audience isolation: a sign-staff token presented to a correctly bound sign-staff
    // service but naming a share-staff audience is WrongAudience.
    let mut wrong = req(&share_token, "sign.submission.send", Phase::Admission, "sign_submission", sub_id, None);
    wrong.audience = SIGN_STAFF_AUDIENCE.into();
    denied(&decide(&mut w, &sign_svc, &wrong), DenyReason::WrongAudience);

    // Policy v2: non-admin is admitted for staff audiences.
    let bob = add_member(&mut w.store, "bob@example.invalid", false);
    let bob_pair = signed_in(&mut w.store, "bob@example.invalid");
    let bob_sign = delegated(&mut w, &bob_pair, SIGN_STAFF_AUDIENCE);
    let mut bob_r = req(&bob_sign, "sign.submission.send", Phase::Admission, "sign_submission", sub_id, Some(&bob));
    bob_r.audience = SIGN_STAFF_AUDIENCE.into();
    assert_eq!(decide(&mut w, &sign_svc, &bob_r).decision, "allow", "policy v2: non-admin admitted on staff audience");

    // Effect and Disclosure phases are admitted for mutations.
    r.operation = "sign.submission.send".into();
    for phase in [Phase::Effect, Phase::Disclosure] {
        r.phase = phase;
        let d = decide(&mut w, &sign_svc, &r);
        assert_eq!(d.decision, "allow", "sign.submission.send {phase:?}: {:?}", d.deny_reason);
    }
    r2.audience = SHARE_STAFF_AUDIENCE.into();
    r2.operation = "share.own.publish".into();
    r2.target = Target { kind: "share".into(), id: share_id.into(), auth_user_id: None };
    for phase in [Phase::Effect, Phase::Disclosure] {
        r2.phase = phase;
        let d = decide(&mut w, &share_svc, &r2);
        assert_eq!(d.decision, "allow", "share.own.publish {phase:?}: {:?}", d.deny_reason);
    }
    // Reads have no Effect phase: InvalidTarget.
    r.operation = "sign.submission.read".into();
    r.phase = Phase::Effect;
    denied(&decide(&mut w, &sign_svc, &r), DenyReason::InvalidTarget);
}

#[test]
fn sign_submissions_are_admitted_only_for_the_owner_who_is_a_live_member() {
    let mut w = world();
    let bob = add_member(&mut w.store, "bob@example.invalid", false);
    let ada = user_id(&w, "ada@example.invalid");
    let ada_pair = signed_in(&mut w.store, "ada@example.invalid");
    let ada_token = delegated(&mut w, &ada_pair, SIGN_STAFF_AUDIENCE);
    let bob_pair = signed_in(&mut w.store, "bob@example.invalid");
    let bob_token = delegated(&mut w, &bob_pair, SIGN_STAFF_AUDIENCE);
    let svc = service(&mut w, SIGN_STAFF_AUDIENCE);
    let sub = "sub_00000000000000000000000000000002";
    let check = |w: &mut W, token: &str, op: &str, phase, owner: Option<&str>| {
        let mut r = req(token, op, phase, "sign_submission", sub, owner);
        r.audience = SIGN_STAFF_AUDIENCE.into();
        decide(w, &svc, &r)
    };
    for (op, phases) in [
        ("sign.submission.send", &[Phase::Admission, Phase::Effect, Phase::Disclosure][..]),
        ("sign.submission.read", &[Phase::Admission, Phase::Disclosure][..]),
    ] {
        for &phase in phases {
            let d = check(&mut w, &ada_token, op, phase, Some(&ada));
            assert_eq!(d.decision, "allow", "{op} {phase:?} owner: {:?}", d.deny_reason);
            assert_eq!(d.user_id.as_deref(), Some(ada.as_str()));
            let d = check(&mut w, &bob_token, op, phase, Some(&bob));
            assert_eq!(d.decision, "allow", "{op} {phase:?} linked member: {:?}", d.deny_reason);
            assert_eq!(d.user_id.as_deref(), Some(bob.as_str()));
            denied(&check(&mut w, &bob_token, op, phase, Some(&ada)), DenyReason::NotPermitted);
            denied(&check(&mut w, &bob_token, op, phase, None), DenyReason::InvalidTarget);
        }
    }
    // A disabled member is refused for the own submission too.
    raw(&w.data).execute("UPDATE users SET active = 0 WHERE id = ?1", [&bob]).unwrap();
    denied(&check(&mut w, &bob_token, "sign.submission.read", Phase::Admission, Some(&bob)), DenyReason::AccountDisabled);
}

#[test]
fn service_credentials_bind_to_one_product_installation_and_are_limited_and_revocable() {
    let mut w = world();
    let pair = signed_in(&mut w.store, "ada@example.invalid");
    let token = delegated(&mut w, &pair, SHARE_AUDIENCE);
    let (id1, s1) = w.store.mint_service_credential(SHARE_AUDIENCE, PRODUCT).unwrap();
    let (_, s2) = w.store.mint_service_credential(SHARE_AUDIENCE, PRODUCT).unwrap();
    assert!(matches!(w.store.mint_service_credential(SHARE_AUDIENCE, PRODUCT), Err(AuthError::CredentialLimit)));
    assert!(matches!(w.store.mint_service_credential("linchpin:unknown", PRODUCT), Err(AuthError::InvalidRequest)));
    let mut other = req(&token, "share.readiness.read", Phase::Admission, "share_installation", PRODUCT, None);
    other.product_installation_id = "lps_00000000000000000000000000000002".into();
    assert!(matches!(w.store.admission_check(&s1, &other).unwrap(), CheckOutcome::Forbidden));
    assert_eq!(install_check(&mut w, &token, &s1, Phase::Admission).decision, "allow");
    w.store.revoke_service_credential(&id1).unwrap();
    let request = req(&token, "share.readiness.read", Phase::Admission, "share_installation", PRODUCT, None);
    assert!(matches!(w.store.admission_check(&s1, &request).unwrap(), CheckOutcome::Unauthenticated));
    assert!(matches!(w.store.revoke_service_credential(&id1), Err(AuthError::CredentialNotFound)));
    assert_eq!(install_check(&mut w, &token, &s2, Phase::Admission).decision, "allow");
    assert!(w.store.mint_service_credential(SHARE_AUDIENCE, PRODUCT).is_ok(), "revoking frees a rotation slot");
    let c = raw(&w.data);
    let plain: i64 = c.query_row("SELECT COUNT(*) FROM service_credentials WHERE hash = ?1", [s2.as_str()], |r| r.get(0)).unwrap();
    assert_eq!(plain, 0, "only the hash is stored");
}

#[test]
fn every_revocation_denies_in_every_phase_and_leaves_other_sessions() {
    for case in ["disabled", "session", "role", "expired"] {
        let mut w = world();
        let bob = add_member(&mut w.store, "bob@example.invalid", true);
        let pair = signed_in(&mut w.store, "bob@example.invalid");
        let second = signed_in(&mut w.store, "bob@example.invalid");
        let token = delegated(&mut w, &pair, SHARE_AUDIENCE);
        let other_token = delegated(&mut w, &second, SHARE_AUDIENCE);
        let svc = service(&mut w, SHARE_AUDIENCE);
        for phase in [Phase::Admission, Phase::Disclosure] {
            assert_eq!(install_check(&mut w, &token, &svc, phase).decision, "allow", "{case} before");
        }
        let c = raw(&w.data);
        let expect = match case {
            "disabled" => {
                c.execute("UPDATE users SET active = 0 WHERE id = ?1", [&bob]).unwrap();
                DenyReason::AccountDisabled
            }
            "session" => {
                c.execute("UPDATE sessions SET revoked = 1 WHERE id = ?1", [hex_sha(&pair)]).unwrap();
                DenyReason::DeviceRevoked
            }
            "role" => {
                c.execute("UPDATE users SET is_admin = 0 WHERE id = ?1", [&bob]).unwrap();
                DenyReason::NotPermitted
            }
            _ => {
                w.clock.advance(301);
                DenyReason::Expired
            }
        };
        for phase in [Phase::Admission, Phase::Disclosure] {
            denied(&install_check(&mut w, &token, &svc, phase), expect);
        }
        // Mutation phases deny the same way.
        denied(&decide(&mut w, &svc, &req(&token, "share.sender.disable", Phase::Effect, "share_sender", "snd_1", None)), expect);
        let other = install_check(&mut w, &other_token, &svc, Phase::Admission);
        match case {
            "session" => assert_eq!(other.decision, "allow", "another session of the user is unaffected"),
            "expired" => denied(&other, DenyReason::Expired),
            _ => denied(&other, expect),
        }
    }
}

#[test]
fn disabling_through_the_store_reports_account_disabled_not_a_revoked_session() {
    let mut w = world();
    let bob = add_member(&mut w.store, "bob@example.invalid", true);
    let pair = signed_in(&mut w.store, "bob@example.invalid");
    let token = delegated(&mut w, &pair, SHARE_AUDIENCE);
    let svc = service(&mut w, SHARE_AUDIENCE);
    let started = w.store.start_login("ada@example.invalid", IpAddr::V4(Ipv4Addr::new(10, 9, 0, 3))).unwrap();
    let s = w.store.verify_code(&started.transaction_id, &started.csrf_token, &started.code.unwrap()).unwrap();
    w.store.set_user_active(ActorProof::Browser { token: &s.token, csrf: &s.csrf_token }, &bob, false).unwrap();
    denied(&install_check(&mut w, &token, &svc, Phase::Admission), DenyReason::AccountDisabled);
}

#[test]
fn target_rules_for_users_and_the_error_disclosure_target() {
    let mut w = world();
    let bob = add_member(&mut w.store, "bob@example.invalid", false);
    let pair = signed_in(&mut w.store, "ada@example.invalid");
    let token = delegated(&mut w, &pair, SHARE_AUDIENCE);
    let svc = service(&mut w, SHARE_AUDIENCE);
    let check = |w: &mut W, op: &str, phase, kind: &str, id: &str, user: Option<&str>| decide(w, &svc, &req(&token, op, phase, kind, id, user));
    // 6: an unknown or inactive target user is denied at effect and disclosure.
    denied(&check(&mut w, "share.sender.add", Phase::Effect, "auth_user", "ghost", Some("ghost")), DenyReason::TargetUserInactive);
    raw(&w.data).execute("UPDATE users SET active = 0 WHERE id = ?1", [&bob]).unwrap();
    for phase in [Phase::Effect, Phase::Disclosure] {
        denied(&check(&mut w, "share.sender.add", phase, "auth_user", &bob, Some(&bob)), DenyReason::TargetUserInactive);
        denied(&check(&mut w, "share.enrolment_code.issue", phase, "share_sender", "snd_1", Some(&bob)), DenyReason::TargetUserInactive);
    }
    // The admission phase never looks at the target user.
    assert_eq!(check(&mut w, "share.sender.add", Phase::Admission, "auth_user", &bob, None).decision, "allow");
    // 7: a missing user at effect is never a principal-only check; a user at admission is refused.
    denied(&check(&mut w, "share.enrolment_code.issue", Phase::Effect, "share_sender", "snd_1", None), DenyReason::InvalidTarget);
    denied(&check(&mut w, "share.enrolment_code.issue", Phase::Disclosure, "share_sender", "snd_1", None), DenyReason::InvalidTarget);
    denied(&check(&mut w, "share.enrolment_code.issue", Phase::Admission, "share_sender", "snd_1", Some(&bob)), DenyReason::InvalidTarget);
    // A user ID on an operation without a target user, and a mismatched auth_user ID, are refused.
    denied(&check(&mut w, "share.sender.disable", Phase::Effect, "share_sender", "snd_1", Some(&bob)), DenyReason::InvalidTarget);
    denied(&check(&mut w, "share.sender.enable", Phase::Effect, "share_sender", "snd_1", Some(&bob)), DenyReason::InvalidTarget);
    let ada = user_id(&w, "ada@example.invalid");
    denied(&check(&mut w, "share.sender.add", Phase::Effect, "auth_user", &ada, Some(&bob)), DenyReason::InvalidTarget);
    // Wrong type for the operation, and an unknown operation.
    denied(&check(&mut w, "share.sender.disable", Phase::Effect, "share_device", "snd_1", None), DenyReason::InvalidTarget);
    denied(&check(&mut w, "share.sender.enable", Phase::Effect, "share_device", "snd_1", None), DenyReason::InvalidTarget);
    denied(&check(&mut w, "share.nothing", Phase::Admission, "share_installation", PRODUCT, None), DenyReason::UnknownOperation);
    denied(&check(&mut w, "share.sender.disable", Phase::Admission, "share_sender", "bad id!", None), DenyReason::InvalidTarget);
    denied(&check(&mut w, "share.sender.enable", Phase::Admission, "share_sender", "bad id!", None), DenyReason::InvalidTarget);
    // 20: the error-disclosure target works for every operation, only in disclosure,
    // only for the bound product installation, and carries no user.
    for op in ["share.readiness.read", "share.sender.add", "share.enrolment_code.issue", "share.device.revoke"] {
        assert_eq!(check(&mut w, op, Phase::Disclosure, "operation_error", PRODUCT, None).decision, "allow", "{op}");
        for phase in [Phase::Admission, Phase::Effect] {
            denied(&check(&mut w, op, phase, "operation_error", PRODUCT, None), DenyReason::InvalidTarget);
        }
        denied(&check(&mut w, op, Phase::Disclosure, "operation_error", "lps_00000000000000000000000000000009", None), DenyReason::InvalidTarget);
        denied(&check(&mut w, op, Phase::Disclosure, "operation_error", PRODUCT, Some(&ada)), DenyReason::InvalidTarget);
    }
}

#[test]
fn malformed_requests_are_errors_and_garbage_subjects_are_unauthenticated() {
    let mut w = world();
    let pair = signed_in(&mut w.store, "ada@example.invalid");
    let token = delegated(&mut w, &pair, SHARE_AUDIENCE);
    let svc = service(&mut w, SHARE_AUDIENCE);
    let good = || req(&token, "share.readiness.read", Phase::Admission, "share_installation", PRODUCT, None);
    for bad in [
        CheckRequest { version: 2, ..good() },
        CheckRequest { request_id: "A".repeat(32), ..good() },
        CheckRequest { request_id: "a".repeat(31), ..good() },
        CheckRequest { product_installation_id: "lps_short".into(), ..good() },
    ] {
        assert!(matches!(w.store.admission_check(&svc, &bad), Err(AuthError::InvalidRequest)));
    }
    assert!(matches!(w.store.admission_check("not-a-token", &good()), Err(AuthError::InvalidRequest)));
    for subject in ["junk", &"0".repeat(64), &pair] {
        denied(&decide(&mut w, &svc, &CheckRequest { subject_token: subject.to_string(), ..good() }), DenyReason::NotAuthenticated);
    }
}

#[test]
fn without_an_installation_the_check_is_unavailable() {
    let dir = temp_root();
    let mut store = Store::open(&dir.path().join("data"), Arc::new(ManualClock::new(T0))).unwrap();
    let request = req(&"0".repeat(64), "share.readiness.read", Phase::Admission, "share_installation", PRODUCT, None);
    assert!(matches!(store.admission_check(&"1".repeat(64), &request), Err(AuthError::AdmissionUnavailable)));
    assert!(matches!(store.mint_service_credential(SHARE_AUDIENCE, PRODUCT), Err(AuthError::AdmissionUnavailable)));
}

// ---- HTTP wire ----

fn http(admission: bool) -> (Router, W, String, String) {
    http_with_tls(admission, false)
}

fn http_with_tls(admission: bool, private_tls: bool) -> (Router, W, String, String) {
    let mut w = world();
    let pair = signed_in(&mut w.store, "ada@example.invalid");
    let svc = service(&mut w, SHARE_AUDIENCE);
    let store = Store::open(&w.data, w.clock.clone()).unwrap();
    let sink = Arc::new(FakeSink::new());
    let transport: Arc<dyn MailTransport> = sink;
    let browser = router::Browser::new(store, "https://auth.example.invalid".into(), "example.invalid".into(), transport)
        .unwrap()
        .with_admission(admission)
        .with_private_tls(private_tls);
    (router::routes(browser), w, pair, svc)
}

async fn call(router: &Router, mut request: Request<Body>) -> (StatusCode, header::HeaderMap, String) {
    request.extensions_mut().insert(axum::extract::ConnectInfo(std::net::SocketAddr::from(([10, 8, 0, 1], 4000))));
    let response = router.clone().oneshot(request).await.unwrap();
    let (status, headers) = (response.status(), response.headers().clone());
    (status, headers, String::from_utf8(to_bytes(response.into_body(), 1 << 20).await.unwrap().to_vec()).unwrap())
}

fn post(path: &str, bearer: Option<&str>, content_type: &str, body: String) -> Request<Body> {
    let mut b = Request::builder().method("POST").uri(path).header(header::CONTENT_TYPE, content_type);
    if let Some(token) = bearer {
        b = b.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    b.body(Body::from(body)).unwrap()
}

fn check_body(token: &str) -> serde_json::Value {
    serde_json::json!({
        "version": 1, "request_id": "b".repeat(32), "audience": SHARE_AUDIENCE, "product_installation_id": PRODUCT,
        "operation": "share.readiness.read", "phase": "admission",
        "target": {"type": "share_installation", "id": PRODUCT}, "subject_token": token
    })
}

#[tokio::test]
async fn the_admission_endpoints_are_off_unless_the_operator_enables_them() {
    let (app, _w, _session, svc) = http(false);
    let (status, ..) =
        call(&app, post("/internal/v1/admission/check", Some(&svc), "application/json", check_body(&"0".repeat(64)).to_string())).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn delegate_then_check_over_http_has_the_contract_shape() {
    let (app, mut w, session, svc) = http(true);
    let token = delegated(&mut w, &session, SHARE_AUDIENCE);
    // Setup's credential-reuse probe gets a denial, never an operation allow.
    let audits = |w: &W| -> i64 { raw(&w.data).query_row("SELECT COUNT(*) FROM audit_events", [], |row| row.get(0)).unwrap() };
    let before = audits(&w);
    let probe = check_body(&"0".repeat(64));
    let (status, _, body) = call(&app, post("/internal/v1/admission/check", Some(&svc), "application/json", probe.to_string())).await;
    let r: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(status, StatusCode::OK);
    assert_eq!((r["decision"].as_str(), r["deny_reason"].as_str()), (Some("deny"), Some("not_authenticated")));
    assert_eq!(r["auth_installation_id"].as_str(), Some(w.store.installation_id().unwrap().unwrap().as_str()));
    assert!(r["user_id"].is_null() && r["device_id"].is_null() && r["firm_id"].is_null());
    assert_eq!(audits(&w), before, "the credential-reuse probe must not mutate audit state");
    let (status, headers, body) =
        call(&app, post("/internal/v1/admission/check", Some(&svc), "application/json", check_body(&token).to_string())).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    assert!(body.len() <= 4096);
    let r: serde_json::Value = serde_json::from_str(&body).unwrap();
    let mut keys: Vec<_> = r.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    let mut want = vec![
        "version",
        "request_id",
        "decision",
        "deny_reason",
        "auth_installation_id",
        "firm_id",
        "user_id",
        "device_id",
        "audience",
        "product_installation_id",
        "operation",
        "phase",
        "target",
        "policy_version",
        "decided_at",
    ];
    want.sort();
    assert_eq!(keys, want);
    assert_eq!(
        (r["decision"].as_str(), r["request_id"].as_str(), r["phase"].as_str()),
        (Some("allow"), Some("b".repeat(32).as_str()), Some("admission"))
    );
    assert!(r["deny_reason"].is_null() && r["decided_at"].as_i64().unwrap() > 0);
}

#[tokio::test]
async fn the_check_endpoint_rejects_bad_callers_and_bad_bodies_without_a_decision() {
    let (app, _w, access, svc) = http(true);
    let ok = check_body(&"0".repeat(64));
    let url = "/internal/v1/admission/check";
    // A browser session token or an unknown secret is not a service credential.
    for bearer in [Some(access.as_str()), Some(&"9".repeat(64)[..]), None] {
        let (status, ..) = call(&app, post(url, bearer, "application/json", ok.to_string())).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    let mut other = ok.clone();
    other["audience"] = AI_AUDIENCE.into();
    assert_eq!(call(&app, post(url, Some(&svc), "application/json", other.to_string())).await.0, StatusCode::FORBIDDEN);
    let mut wrong_product = ok.clone();
    wrong_product["product_installation_id"] = "lps_00000000000000000000000000000009".into();
    assert_eq!(call(&app, post(url, Some(&svc), "application/json", wrong_product.to_string())).await.0, StatusCode::FORBIDDEN);
    let mut unknown = ok.clone();
    unknown["extra"] = 1.into();
    assert_eq!(call(&app, post(url, Some(&svc), "application/json", unknown.to_string())).await.0, StatusCode::BAD_REQUEST);
    let mut phase = ok.clone();
    phase["phase"] = "later".into();
    assert_eq!(call(&app, post(url, Some(&svc), "application/json", phase.to_string())).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(call(&app, post(url, Some(&svc), "text/plain", ok.to_string())).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(call(&app, post(url, Some(&svc), "application/json", "{".into())).await.0, StatusCode::BAD_REQUEST);
    let mut big = ok.clone();
    big["subject_token"] = "x".repeat(5000).into();
    assert_eq!(call(&app, post(url, Some(&svc), "application/json", big.to_string())).await.0, StatusCode::BAD_REQUEST);
    let get = Request::builder().method("GET").uri(url).body(Body::empty()).unwrap();
    assert_eq!(call(&app, get).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn delegation_over_http_rejects_bad_callers_and_audiences() {
    let (app, _w, session, svc) = http(true);
    let url = "/internal/v1/session/delegate";
    let body = |audience: &str| format!(r#"{{"session_token":"{session}","audience":"{audience}"}}"#);
    // A browser session token is not a service credential.
    assert_eq!(call(&app, post(url, Some(&session), "application/json", body(SHARE_AUDIENCE))).await.0, StatusCode::UNAUTHORIZED);
    // The service credential is bound to one audience.
    assert_eq!(call(&app, post(url, Some(&svc), "application/json", body("nope"))).await.0, StatusCode::UNAUTHORIZED);
    let extra = format!(r#"{{"session_token":"{session}","audience":"{SHARE_AUDIENCE}","extra":1}}"#);
    assert_eq!(call(&app, post(url, Some(&svc), "application/json", extra)).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(call(&app, post(url, Some(&svc), "text/plain", body(SHARE_AUDIENCE))).await.0, StatusCode::BAD_REQUEST);
}

#[test]
fn plan_management_requires_the_bound_installation_audience_and_admin() {
    use linchpin_auth_server::store::admission::SIGN_AUDIENCE;
    let mut world = world();
    add_member(&mut world.store, "pat@example.invalid", false);
    let admin = signed_in(&mut world.store, "ada@example.invalid");
    let staff = signed_in(&mut world.store, "pat@example.invalid");
    for (audience, read, activate) in
        [(SHARE_AUDIENCE, "share.plan.read", "share.plan.activate"), (SIGN_AUDIENCE, "sign.plan.read", "sign.plan.activate")]
    {
        let product_secret = service(&mut world, audience);
        let subject = delegated(&mut world, &admin, audience);
        let non_admin = delegated(&mut world, &staff, audience);
        let operation = |token, name, phase, installation| {
            let mut request = req(token, name, phase, "plan_installation", installation, None);
            request.audience = audience.to_owned();
            request
        };
        for phase in [Phase::Admission, Phase::Effect, Phase::Disclosure] {
            assert_eq!(decide(&mut world, &product_secret, &operation(&subject, activate, phase, PRODUCT)).decision, "allow");
        }
        assert_eq!(decide(&mut world, &product_secret, &operation(&subject, read, Phase::Disclosure, PRODUCT)).decision, "allow");
        denied(&decide(&mut world, &product_secret, &operation(&subject, read, Phase::Effect, PRODUCT)), DenyReason::InvalidTarget);
        denied(
            &decide(&mut world, &product_secret, &operation(&subject, activate, Phase::Effect, "lps_00000000000000000000000000000009")),
            DenyReason::InvalidTarget,
        );
        denied(&decide(&mut world, &product_secret, &operation(&non_admin, read, Phase::Admission, PRODUCT)), DenyReason::NotPermitted);
    }
}

/// A live browser session for `email`; returns the session cookie token.
fn browser_session(store: &mut Store, email: &str) -> String {
    let started = store.start_login(email, IpAddr::V4(Ipv4Addr::new(10, 9, 0, 3))).unwrap();
    store.verify_code(&started.transaction_id, &started.csrf_token, &started.code.unwrap()).unwrap().token
}

mod session_bridge {
    use super::*;

    #[test]
    fn plugins_keep_management_and_staff_admission_separate() {
        let mut w = world();
        add_member(&mut w.store, "bo@example.invalid", false);
        let admin_session = browser_session(&mut w.store, "ada@example.invalid");
        let staff_session = browser_session(&mut w.store, "bo@example.invalid");
        assert!(matches!(w.store.session_delegate(&staff_session, PLUGINS_AUDIENCE), Err(linchpin_auth_server::error::AuthError::AdminRequired)));
        let admin = w.store.session_delegate(&admin_session, PLUGINS_AUDIENCE).unwrap().delegated;
        let staff = w.store.session_delegate(&staff_session, PLUGINS_STAFF_AUDIENCE).unwrap().delegated;
        let management_credential = service(&mut w, PLUGINS_AUDIENCE);
        let staff_credential = service(&mut w, PLUGINS_STAFF_AUDIENCE);
        let mut run = req(&staff.token, "plugins.run", Phase::Effect, "plan_installation", PRODUCT, None);
        run.audience = PLUGINS_STAFF_AUDIENCE.into();
        assert_eq!(decide(&mut w, &staff_credential, &run).decision, "allow");
        assert!(matches!(w.store.admission_check(&management_credential, &run).unwrap(), CheckOutcome::Forbidden));

        run.subject_token = staff.token.to_string();
        run.operation = "plugins.manage".into();
        denied(&decide(&mut w, &staff_credential, &run), DenyReason::UnknownOperation);
        run.audience = PLUGINS_AUDIENCE.into();
        denied(&decide(&mut w, &management_credential, &run), DenyReason::WrongAudience);
        run.subject_token = admin.token.to_string();
        assert_eq!(decide(&mut w, &management_credential, &run).decision, "allow");
    }

    #[test]
    fn live_session_yields_delegated_token_accepted_by_admission_check() {
        let mut w = world();
        let session = browser_session(&mut w.store, "ada@example.invalid");
        let svc = service(&mut w, SHARE_AUDIENCE);
        let d = w.store.session_delegate(&session, SHARE_AUDIENCE).unwrap().delegated;
        assert!(d.expires_at <= T0 + 300);
        let request = req(&d.token, "share.readiness.read", Phase::Admission, "share_installation", PRODUCT, None);
        assert_eq!(decide(&mut w, &svc, &request).decision, "allow");
    }

    // linchpin-app's gate audience proves a live session but admits no operation.
    #[test]
    fn linchpin_app_session_audience_delegates_but_admits_nothing() {
        let mut w = world();
        let session = browser_session(&mut w.store, "ada@example.invalid");
        let svc = service(&mut w, LINCHPIN_APP_SESSION_AUDIENCE);
        assert!(w.store.session_delegate(&session, "linchpin:web:session").is_err());
        let d = w.store.session_delegate(&session, LINCHPIN_APP_SESSION_AUDIENCE).unwrap().delegated;
        let mut request = req(&d.token, "share.readiness.read", Phase::Admission, "share_installation", PRODUCT, None);
        request.audience = LINCHPIN_APP_SESSION_AUDIENCE.into();
        denied(&decide(&mut w, &svc, &request), DenyReason::UnknownOperation);
    }

    #[test]
    fn revoked_expired_unknown_malformed_session_is_refused() {
        let mut w = world();
        let session = browser_session(&mut w.store, "ada@example.invalid");
        assert!(w.store.session_delegate(&"0".repeat(64), SHARE_AUDIENCE).is_err());
        assert!(w.store.session_delegate("short", SHARE_AUDIENCE).is_err());
        raw(&w.data).execute("UPDATE sessions SET revoked = 1", []).unwrap();
        assert!(w.store.session_delegate(&session, SHARE_AUDIENCE).is_err());
    }

    #[test]
    fn idle_expired_session_is_refused() {
        let mut w = world();
        let session = browser_session(&mut w.store, "ada@example.invalid");
        w.clock.advance(1801);
        assert!(w.store.session_delegate(&session, SHARE_AUDIENCE).is_err());
    }

    #[test]
    fn exchanges_slide_the_idle_window_but_inactivity_and_absolute_expiry_still_end_it() {
        let mut w = world();
        let session = browser_session(&mut w.store, "ada@example.invalid");
        // Active use every 20 minutes outlasts the 30-minute idle window.
        for _ in 0..3 {
            w.clock.advance(1200);
            w.store.session_delegate(&session, SHARE_AUDIENCE).unwrap();
        }
        // Inactivity past the idle window still ends the session.
        w.clock.advance(1801);
        assert!(w.store.session_delegate(&session, SHARE_AUDIENCE).is_err());
    }

    #[test]
    fn sliding_never_extends_past_the_absolute_lifetime() {
        let mut w = world();
        let session = browser_session(&mut w.store, "ada@example.invalid");
        // Stay active every 20 minutes until the 12-hour absolute limit passes.
        let mut refused = false;
        for _ in 0..40 {
            w.clock.advance(1200);
            if w.store.session_delegate(&session, SHARE_AUDIENCE).is_err() {
                refused = true;
                break;
            }
        }
        assert!(refused);
    }

    #[test]
    fn unregistered_audience_is_refused() {
        let mut w = world();
        let session = browser_session(&mut w.store, "ada@example.invalid");
        assert!(w.store.session_delegate(&session, "linchpin:nope").is_err());
    }

    #[test]
    fn staff_audiences_are_registered_separately_from_management() {
        let mut w = world();
        let session = browser_session(&mut w.store, "ada@example.invalid");
        for audience in [SHARE_STAFF_AUDIENCE, SIGN_STAFF_AUDIENCE] {
            assert_ne!(audience, SHARE_AUDIENCE);
            assert_ne!(audience, SIGN_AUDIENCE);
            w.store.session_delegate(&session, audience).unwrap();
        }
    }

    #[test]
    fn revoked_session_after_issue_causes_device_revoked_denial() {
        let mut w = world();
        let session = browser_session(&mut w.store, "ada@example.invalid");
        let svc = service(&mut w, SHARE_AUDIENCE);
        let d = w.store.session_delegate(&session, SHARE_AUDIENCE).unwrap().delegated;
        raw(&w.data).execute("UPDATE sessions SET revoked = 1", []).unwrap();
        let request = req(&d.token, "share.readiness.read", Phase::Admission, "share_installation", PRODUCT, None);
        denied(&decide(&mut w, &svc, &request), DenyReason::DeviceRevoked);
    }

    #[test]
    fn non_admin_session_denied_by_policy() {
        // Delegation for a management audience is refused at token-issue time for non-admins
        // (#380: admin gate moved to delegation so the token is never issued).
        let mut w = world();
        add_member(&mut w.store, "bo@example.invalid", false);
        let session = browser_session(&mut w.store, "bo@example.invalid");
        assert!(
            matches!(w.store.session_delegate(&session, SHARE_AUDIENCE), Err(linchpin_auth_server::error::AuthError::AdminRequired)),
            "non-admin must not get a management-audience delegated token"
        );
        // Staff-audience delegation succeeds for non-admins.
        let _ = w.store.session_delegate(&session, SHARE_STAFF_AUDIENCE).unwrap();
    }

    #[test]
    fn delegations_per_browser_session_and_audience_are_bounded_at_32() {
        let mut w = world();
        let session = browser_session(&mut w.store, "ada@example.invalid");
        for audience in [SHARE_AUDIENCE, PLUGINS_AUDIENCE] {
            for _ in 0..32 {
                w.store.session_delegate(&session, audience).unwrap();
            }
            assert!(matches!(w.store.session_delegate(&session, audience), Err(linchpin_auth_server::error::AuthError::RateLimited)), "{audience}");
        }
    }

    #[test]
    fn opening_many_pages_never_locks_the_app_session_and_keeps_32_live_tokens() {
        let mut w = world();
        let session = browser_session(&mut w.store, "ada@example.invalid");
        // Another workspace's token must survive the page checks.
        w.store.session_delegate(&session, SHARE_AUDIENCE).unwrap();
        for _ in 0..100 {
            w.store.session_delegate(&session, LINCHPIN_APP_SESSION_AUDIENCE).unwrap();
        }
        let live = |audience: &str| -> i64 {
            raw(&w.data).query_row("SELECT COUNT(*) FROM delegated_tokens WHERE audience = ?1", [audience], |r| r.get(0)).unwrap()
        };
        assert_eq!((live(LINCHPIN_APP_SESSION_AUDIENCE), live(SHARE_AUDIENCE)), (32, 1));
        // The newest token stays, so the page that asked for it can use it.
        let newest: i64 = raw(&w.data).query_row("SELECT MAX(rowid) FROM delegated_tokens", [], |r| r.get(0)).unwrap();
        w.store.session_delegate(&session, LINCHPIN_APP_SESSION_AUDIENCE).unwrap();
        let kept: i64 = raw(&w.data).query_row("SELECT COUNT(*) FROM delegated_tokens WHERE rowid >= ?1", [newest], |r| r.get(0)).unwrap();
        assert_eq!(kept, 2);
        // Finance and Time get one token for each of their pages, so they have the same rule. Others are refused.
        for _ in 0..40 {
            w.store.session_delegate(&session, FINANCE_STAFF_AUDIENCE).unwrap();
            w.store.session_delegate(&session, TIME_STAFF_AUDIENCE).unwrap();
        }
        assert_eq!(live(TIME_STAFF_AUDIENCE), 32);
        assert_eq!((live(FINANCE_STAFF_AUDIENCE), live(LINCHPIN_APP_SESSION_AUDIENCE), live(SHARE_AUDIENCE)), (32, 32, 1));
        // Sign-out still ends the session at once.
        raw(&w.data).execute("UPDATE sessions SET revoked = 1", []).unwrap();
        assert!(w.store.session_delegate(&session, LINCHPIN_APP_SESSION_AUDIENCE).is_err());
    }

    #[test]
    fn quick_staff_requests_end_the_oldest_token_of_that_session_only() {
        for (audience, operation, kind, target) in [
            (SHARE_STAFF_AUDIENCE, "share.own.publish", "share", "synthetic-target"),
            (SIGN_STAFF_AUDIENCE, "sign.submission.send", "sign_submission", "synthetic-target"),
            (PLUGINS_STAFF_AUDIENCE, "plugins.run", "plan_installation", PRODUCT),
        ] {
            let mut w = world();
            let user = user_id(&w, "ada@example.invalid");
            let owner = (audience == SIGN_STAFF_AUDIENCE).then_some(user.as_str());
            let session = browser_session(&mut w.store, "ada@example.invalid");
            let other = browser_session(&mut w.store, "ada@example.invalid");
            let others = w.store.session_delegate(&other, audience).unwrap().delegated.token;
            let first = w.store.session_delegate(&session, audience).unwrap().delegated.token;
            let svc = service(&mut w, audience);
            let check = |w: &mut W, token: &str| {
                let mut request = req(token, operation, Phase::Effect, kind, target, owner);
                request.audience = audience.into();
                decide(w, &svc, &request)
            };
            for _ in 0..31 {
                w.store.session_delegate(&session, audience).unwrap();
            }
            assert_eq!(check(&mut w, &first).decision, "allow", "{audience}");
            w.store.session_delegate(&session, audience).unwrap();
            denied(&check(&mut w, &first), DenyReason::NotAuthenticated);
            assert_eq!(check(&mut w, &others).decision, "allow", "{audience}");
            let live: i64 = raw(&w.data).query_row("SELECT COUNT(*) FROM delegated_tokens", [], |r| r.get(0)).unwrap();
            assert_eq!(live, 33, "32 for the busy session and 1 for the other");
            raw(&w.data).execute("UPDATE sessions SET revoked = 1", []).unwrap();
            assert!(w.store.session_delegate(&session, audience).is_err(), "{audience}: a revoked session gets no token");
        }
    }

    #[tokio::test]
    async fn http_endpoint_needs_bound_service_credential_and_session_token_never_echoed() {
        let (app, mut w, _access, svc) = http(true);
        let session = browser_session(&mut w.store, "ada@example.invalid");
        let body = format!(r#"{{"session_token":"{session}","audience":"{SHARE_AUDIENCE}"}}"#);
        let (status, headers, text) = call(&app, post("/internal/v1/session/delegate", Some(&svc), "application/json", body.clone())).await;
        assert_eq!(status, StatusCode::OK, "{text}");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        // The session token must never appear in the response body.
        assert!(!text.contains(&session), "session token leaked into response");
        let reply: serde_json::Value = serde_json::from_str(&text).unwrap();
        let user_id = reply["user_id"].as_str().unwrap();
        assert_eq!(user_id.len(), 32);
        assert!(user_id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
        // No bearer => 401.
        let (status, ..) = call(&app, post("/internal/v1/session/delegate", None, "application/json", body.clone())).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        // Wrong/unknown service credential => 401.
        let (status, ..) = call(&app, post("/internal/v1/session/delegate", Some(&"1".repeat(64)), "application/json", body.clone())).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn sign_session_profile_is_audience_bound_and_rejects_invalid_mailbox() {
        let (app, mut w, _, share_svc) = http(true);
        let sign_svc = service(&mut w, SIGN_STAFF_AUDIENCE);
        let gate_svc = service(&mut w, LINCHPIN_APP_SESSION_AUDIENCE);
        let session = browser_session(&mut w.store, "ada@example.invalid");
        for (audience, svc) in [(SIGN_STAFF_AUDIENCE, &sign_svc), (SHARE_AUDIENCE, &share_svc), (LINCHPIN_APP_SESSION_AUDIENCE, &gate_svc)] {
            let body = format!(r#"{{"session_token":"{session}","audience":"{audience}"}}"#);
            let (status, _, text) = call(&app, post("/internal/v1/session/delegate", Some(svc), "application/json", body)).await;
            assert_eq!(status, StatusCode::OK);
            let reply: serde_json::Value = serde_json::from_str(&text).unwrap();
            if audience == SIGN_STAFF_AUDIENCE {
                assert_eq!(reply["sign_profile"]["display_name"], "Ada");
                assert_eq!(reply["sign_profile"]["email"], "ada@example.invalid");
                assert_eq!(reply["user_id"], user_id(&w, "ada@example.invalid"));
            } else {
                assert!(reply.get("sign_profile").is_none());
            }
        }
        let body = format!(r#"{{"session_token":"{session}","audience":"{SIGN_STAFF_AUDIENCE}"}}"#);
        let (status, _, _) = call(&app, post("/internal/v1/session/delegate", Some(&share_svc), "application/json", body.clone())).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        raw(&w.data).execute("UPDATE users SET email = 'bad<addr>@example.invalid'", []).unwrap();
        let (status, _, text) = call(&app, post("/internal/v1/session/delegate", Some(&sign_svc), "application/json", body.clone())).await;
        assert_ne!(status, StatusCode::OK);
        assert!(!text.contains("bad<addr>"));
        raw(&w.data).execute("UPDATE users SET email = 'ada@example.invalid', display_name = ?1", ["bad\nname"]).unwrap();
        let (status, _, text) = call(&app, post("/internal/v1/session/delegate", Some(&sign_svc), "application/json", body)).await;
        assert_ne!(status, StatusCode::OK);
        assert!(!text.contains("bad"));
    }

    #[tokio::test]
    async fn delegation_cap_answers_429_rate_limited_not_503() {
        let (app, mut w, _access, svc) = http(true);
        let session = browser_session(&mut w.store, "ada@example.invalid");
        let body = format!(r#"{{"session_token":"{session}","audience":"{SHARE_AUDIENCE}"}}"#);
        for _ in 0..32 {
            let (status, ..) = call(&app, post("/internal/v1/session/delegate", Some(&svc), "application/json", body.clone())).await;
            assert_eq!(status, StatusCode::OK);
        }
        let (status, _, text) = call(&app, post("/internal/v1/session/delegate", Some(&svc), "application/json", body)).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{text}");
        assert!(text.contains("rate_limited"), "{text}");
    }

    #[tokio::test]
    async fn other_staff_audiences_do_not_starve_sign_status_recovery() {
        let (app, mut w, _, management) = http(true);
        let gate = service(&mut w, LINCHPIN_APP_SESSION_AUDIENCE);
        let share = service(&mut w, SHARE_STAFF_AUDIENCE);
        let sign = service(&mut w, SIGN_STAFF_AUDIENCE);
        let session = browser_session(&mut w.store, "ada@example.invalid");
        let target_user = user_id(&w, "ada@example.invalid");
        // One browser session checks the shell and uses several workspaces before recovering Sign.
        for (audience, credential, count) in
            [(LINCHPIN_APP_SESSION_AUDIENCE, &gate, 16), (SHARE_STAFF_AUDIENCE, &share, 8), (SHARE_AUDIENCE, &management, 8)]
        {
            let body = serde_json::json!({"session_token": session, "audience": audience}).to_string();
            for _ in 0..count {
                let (status, ..) = call(&app, post("/internal/v1/session/delegate", Some(credential), "application/json", body.clone())).await;
                assert_eq!(status, StatusCode::OK);
            }
        }
        let body = serde_json::json!({"session_token": session, "audience": SIGN_STAFF_AUDIENCE}).to_string();
        let (status, _, text) = call(&app, post("/internal/v1/session/delegate", Some(&sign), "application/json", body)).await;
        assert_eq!(status, StatusCode::OK, "Sign recovery needs its own live delegation budget");
        let response: serde_json::Value = serde_json::from_str(&text).unwrap();
        let token = response["delegated_token"].as_str().unwrap();
        let mut request = req(token, "sign.submission.read", Phase::Admission, "sign_submission", "synthetic-submission", Some(&target_user));
        request.audience = SIGN_STAFF_AUDIENCE.into();
        assert_eq!(decide(&mut w, &sign, &request).decision, "allow");
    }

    #[tokio::test]
    async fn endpoint_is_off_without_admission_flag() {
        let (app_off, mut w, _access, svc) = http(false);
        let session = browser_session(&mut w.store, "ada@example.invalid");
        let body = format!(r#"{{"session_token":"{session}","audience":"{SHARE_AUDIENCE}"}}"#);
        let (status, ..) = call(&app_off, post("/internal/v1/session/delegate", Some(&svc), "application/json", body)).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn tls_mode_reports_startup_mode_only_to_bound_service() {
        let body = format!(r#"{{"audience":"{SHARE_AUDIENCE}"}}"#);
        for (private_tls, expected) in [(false, "reverse_proxy"), (true, "private_firm")] {
            let (app, mut w, _, svc) = http_with_tls(true, private_tls);
            let (status, headers, text) = call(&app, post("/internal/v1/tls/mode", Some(&svc), "application/json", body.clone())).await;
            assert_eq!(status, StatusCode::OK, "{text}");
            assert_eq!(headers[header::CACHE_CONTROL], "no-store");
            let reply: serde_json::Value = serde_json::from_str(&text).unwrap();
            assert_eq!(reply["tls"], expected);
            assert_eq!(reply["auth_installation_id"], w.store.installation_id().unwrap().unwrap());
            assert_eq!(reply.as_object().unwrap().len(), 2, "no paths, keys or certificates: {text}");
            let unbound = service(&mut w, SIGN_STAFF_AUDIENCE);
            let (status, ..) = call(&app, post("/internal/v1/tls/mode", Some(&unbound), "application/json", body.clone())).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED);
            let (status, ..) = call(&app, post("/internal/v1/tls/mode", None, "application/json", body.clone())).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED);
        }
    }

    #[tokio::test]
    async fn mail_status_requires_a_credential_bound_to_the_audience() {
        let body = format!(r#"{{"audience":"{SHARE_AUDIENCE}"}}"#);
        let (app, mut w, _, svc) = http_with_tls(true, false);
        let (status, _, text) = call(&app, post("/internal/v1/mail/status", Some(&svc), "application/json", body.clone())).await;
        assert_eq!(status, StatusCode::OK, "{text}");
        let reply: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(reply.as_object().unwrap().len(), 5, "only the worker state and four outcome fields: {text}");
        assert_eq!(reply["worker_running"], true);
        assert_eq!(reply["failed"], 0);
        assert!(reply["last_failure_at"].is_null() && reply["last_success_at"].is_null() && reply["last_failure_kind"].is_null());
        let unbound = service(&mut w, SIGN_STAFF_AUDIENCE);
        let (status, ..) = call(&app, post("/internal/v1/mail/status", Some(&unbound), "application/json", body.clone())).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let (status, ..) = call(&app, post("/internal/v1/mail/status", None, "application/json", body.clone())).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let (app_off, _, _, svc_off) = http_with_tls(false, false);
        let (status, ..) = call(&app_off, post("/internal/v1/mail/status", Some(&svc_off), "application/json", body)).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn tls_mode_is_off_without_admission_flag() {
        let (app_off, _, _, svc) = http_with_tls(false, true);
        let (status, ..) =
            call(&app_off, post("/internal/v1/tls/mode", Some(&svc), "application/json", format!(r#"{{"audience":"{SHARE_AUDIENCE}"}}"#))).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    }

    // ── #380: admin gate ────────────────────────────────────────────────────

    #[test]
    fn staff_cannot_get_management_audience_delegated_token() {
        let mut w = world();
        add_member(&mut w.store, "bo@example.invalid", false);
        let session = browser_session(&mut w.store, "bo@example.invalid");
        // All management audiences must refuse for a non-admin.
        for audience in [SHARE_AUDIENCE, SIGN_AUDIENCE, AI_AUDIENCE] {
            assert!(
                matches!(w.store.session_delegate(&session, audience), Err(linchpin_auth_server::error::AuthError::AdminRequired)),
                "non-admin must not get a management token for {audience}"
            );
        }
        // Staff-audience delegation succeeds for non-admins.
        let _ = w.store.session_delegate(&session, SHARE_STAFF_AUDIENCE).unwrap();
    }

    #[test]
    fn admin_can_get_management_audience_delegated_token() {
        let mut w = world();
        // ada@example.invalid is bootstrapped as admin.
        let session = browser_session(&mut w.store, "ada@example.invalid");
        for audience in [SHARE_AUDIENCE, SIGN_AUDIENCE, AI_AUDIENCE] {
            let d = w.store.session_delegate(&session, audience).unwrap();
            assert!(d.is_admin, "admin delegation must report is_admin=true for {audience}");
        }
    }

    #[test]
    fn is_admin_flag_in_reply_is_correct() {
        let mut w = world();
        add_member(&mut w.store, "bo@example.invalid", false);
        // Admin session.
        let admin_session = browser_session(&mut w.store, "ada@example.invalid");
        let d = w.store.session_delegate(&admin_session, LINCHPIN_APP_SESSION_AUDIENCE).unwrap();
        assert!(d.is_admin, "admin must report is_admin=true");
        // Staff session.
        let staff_session = browser_session(&mut w.store, "bo@example.invalid");
        let d = w.store.session_delegate(&staff_session, LINCHPIN_APP_SESSION_AUDIENCE).unwrap();
        assert!(!d.is_admin, "non-admin must report is_admin=false");
    }

    #[tokio::test]
    async fn http_reply_carries_is_admin_field() {
        let (app, mut w, _, svc) = http(true);
        // ada is bootstrapped admin; uses the management audience.
        let session = browser_session(&mut w.store, "ada@example.invalid");
        let body = format!(r#"{{"session_token":"{session}","audience":"{SHARE_AUDIENCE}"}}"#);
        let (status, _, text) = call(&app, post("/internal/v1/session/delegate", Some(&svc), "application/json", body)).await;
        assert_eq!(status, StatusCode::OK, "{text}");
        let reply: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(reply["is_admin"], serde_json::Value::Bool(true), "admin reply must carry is_admin=true");
    }

    #[tokio::test]
    async fn staff_management_audience_returns_403_admin_required() {
        let (app, mut w, _, svc) = http(true);
        add_member(&mut w.store, "bo@example.invalid", false);
        let session = browser_session(&mut w.store, "bo@example.invalid");
        let body = format!(r#"{{"session_token":"{session}","audience":"{SHARE_AUDIENCE}"}}"#);
        let (status, _, text) = call(&app, post("/internal/v1/session/delegate", Some(&svc), "application/json", body)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
        assert!(text.contains("admin_required"), "403 body must contain admin_required: {text}");
    }

    #[test]
    fn demoted_admin_refused_on_next_delegation() {
        let mut w = world();
        add_member(&mut w.store, "bo@example.invalid", true);
        let session = browser_session(&mut w.store, "bo@example.invalid");
        // While still admin, delegation succeeds.
        w.store.session_delegate(&session, SHARE_AUDIENCE).unwrap();
        // Demote (simulate an admin changing the role via the DB as the HTTP
        // admin API would do in production).
        raw(&w.data).execute("UPDATE users SET is_admin = 0 WHERE email = 'bo@example.invalid'", []).unwrap();
        // After demotion, the next delegation is refused.
        assert!(
            matches!(w.store.session_delegate(&session, SHARE_AUDIENCE), Err(linchpin_auth_server::error::AuthError::AdminRequired)),
            "demoted admin must not get a management token"
        );
    }

    #[test]
    fn disabled_admin_refused_on_next_delegation() {
        let mut w = world();
        add_member(&mut w.store, "bo@example.invalid", true);
        let session = browser_session(&mut w.store, "bo@example.invalid");
        w.store.session_delegate(&session, SHARE_AUDIENCE).unwrap();
        raw(&w.data).execute("UPDATE users SET active = 0 WHERE email = 'bo@example.invalid'", []).unwrap();
        assert!(w.store.session_delegate(&session, SHARE_AUDIENCE).is_err(), "disabled admin must be refused");
    }
}

// ---- Member link tests (#278) ----

mod member_links {
    use super::*;

    /// Builds a sign:staff CheckRequest for `operation` on a `sign_draft` target
    /// owned by `owner`, in the `admission` phase (no auth_user_id at admission).
    fn sign_req(token: &str, operation: &str, phase: Phase, owner: Option<&str>) -> CheckRequest {
        let (kind, id) =
            if operation == "sign.draft.list" { ("sign_installation", PRODUCT) } else { ("sign_draft", "dft_00000000000000000000000000000001") };
        CheckRequest {
            version: 1,
            request_id: "c".repeat(32),
            audience: SIGN_STAFF_AUDIENCE.into(),
            product_installation_id: PRODUCT.into(),
            operation: operation.into(),
            phase,
            target: Target { kind: kind.into(), id: id.into(), auth_user_id: owner.map(str::to_owned) },
            subject_token: token.into(),
        }
    }

    fn admin_session(w: &mut W) -> (String, String) {
        let started = w.store.start_login("ada@example.invalid", IpAddr::V4(Ipv4Addr::new(10, 9, 0, 5))).unwrap();
        let s = w.store.verify_code(&started.transaction_id, &started.csrf_token, &started.code.unwrap()).unwrap();
        (s.token, s.csrf_token)
    }

    #[test]
    fn owner_can_act_on_own_draft_without_a_link() {
        let mut w = world();
        let bob_id = add_member(&mut w.store, "bob@example.invalid", false);
        let bob_pair = signed_in(&mut w.store, "bob@example.invalid");
        let bob_token = delegated(&mut w, &bob_pair, SIGN_STAFF_AUDIENCE);
        let svc = service(&mut w, SIGN_STAFF_AUDIENCE);
        // Admission phase has no auth_user_id check; should allow.
        let d = decide(&mut w, &svc, &sign_req(&bob_token, "sign.draft.create", Phase::Admission, None));
        assert_eq!(d.decision, "allow", "owner admission: {:?}", d.deny_reason);
        // Effect phase with owner == caller: allow.
        let d = decide(&mut w, &svc, &sign_req(&bob_token, "sign.draft.create", Phase::Effect, Some(&bob_id)));
        assert_eq!(d.decision, "allow", "owner effect: {:?}", d.deny_reason);
    }

    #[test]
    fn linked_caller_allowed_on_owners_drafts() {
        let mut w = world();
        let bob_id = add_member(&mut w.store, "bob@example.invalid", false);
        let carol_id = add_member(&mut w.store, "carol@example.invalid", false);
        // Delegate sign:staff tokens for both.
        let _bob_pair = signed_in(&mut w.store, "bob@example.invalid");
        let carol_pair = signed_in(&mut w.store, "carol@example.invalid");
        let carol_token = delegated(&mut w, &carol_pair, SIGN_STAFF_AUDIENCE);
        let svc = service(&mut w, SIGN_STAFF_AUDIENCE);
        // No link yet: carol cannot act for bob.
        let d = decide(&mut w, &svc, &sign_req(&carol_token, "sign.draft.create", Phase::Effect, Some(&bob_id)));
        denied(&d, DenyReason::NotPermitted);
        // Grant link: carol → bob.
        let (tok, csrf) = admin_session(&mut w);
        w.store.grant_member_link(ActorProof::Browser { token: &tok, csrf: &csrf }, &carol_id, &bob_id).unwrap();
        // Now carol can act for bob.
        let d = decide(&mut w, &svc, &sign_req(&carol_token, "sign.draft.create", Phase::Effect, Some(&bob_id)));
        assert_eq!(d.decision, "allow", "linked effect: {:?}", d.deny_reason);
        // The allow reports carol's identity, not bob's.
        assert_eq!(d.user_id.as_deref(), Some(carol_id.as_str()));
    }

    #[test]
    fn unlinked_caller_denied_on_others_drafts() {
        let mut w = world();
        let bob_id = add_member(&mut w.store, "bob@example.invalid", false);
        add_member(&mut w.store, "carol@example.invalid", false);
        let carol_pair = signed_in(&mut w.store, "carol@example.invalid");
        let carol_token = delegated(&mut w, &carol_pair, SIGN_STAFF_AUDIENCE);
        let svc = service(&mut w, SIGN_STAFF_AUDIENCE);
        denied(&decide(&mut w, &svc, &sign_req(&carol_token, "sign.draft.read", Phase::Disclosure, Some(&bob_id))), DenyReason::NotPermitted);
    }

    #[test]
    fn revoked_link_denies_immediately() {
        let mut w = world();
        let bob_id = add_member(&mut w.store, "bob@example.invalid", false);
        let carol_id = add_member(&mut w.store, "carol@example.invalid", false);
        let carol_pair = signed_in(&mut w.store, "carol@example.invalid");
        let carol_token = delegated(&mut w, &carol_pair, SIGN_STAFF_AUDIENCE);
        let svc = service(&mut w, SIGN_STAFF_AUDIENCE);
        let (tok, csrf) = admin_session(&mut w);
        w.store.grant_member_link(ActorProof::Browser { token: &tok, csrf: &csrf }, &carol_id, &bob_id).unwrap();
        // Allowed before revoke.
        let d = decide(&mut w, &svc, &sign_req(&carol_token, "sign.draft.save", Phase::Effect, Some(&bob_id)));
        assert_eq!(d.decision, "allow");
        // Revoke and re-check.
        w.store.revoke_member_link(ActorProof::Browser { token: &tok, csrf: &csrf }, &carol_id, &bob_id).unwrap();
        denied(&decide(&mut w, &svc, &sign_req(&carol_token, "sign.draft.save", Phase::Effect, Some(&bob_id))), DenyReason::NotPermitted);
    }

    #[test]
    fn inactive_owner_denied_as_target_user_inactive() {
        let mut w = world();
        let bob_id = add_member(&mut w.store, "bob@example.invalid", false);
        let carol_id = add_member(&mut w.store, "carol@example.invalid", false);
        let carol_pair = signed_in(&mut w.store, "carol@example.invalid");
        let carol_token = delegated(&mut w, &carol_pair, SIGN_STAFF_AUDIENCE);
        let svc = service(&mut w, SIGN_STAFF_AUDIENCE);
        let (tok, csrf) = admin_session(&mut w);
        w.store.grant_member_link(ActorProof::Browser { token: &tok, csrf: &csrf }, &carol_id, &bob_id).unwrap();
        // Disable bob.
        raw(&w.data).execute("UPDATE users SET active = 0 WHERE id = ?1", [&bob_id]).unwrap();
        denied(&decide(&mut w, &svc, &sign_req(&carol_token, "sign.draft.read", Phase::Disclosure, Some(&bob_id))), DenyReason::TargetUserInactive);
    }

    #[test]
    fn inactive_caller_denied_as_account_disabled() {
        let mut w = world();
        let bob_id = add_member(&mut w.store, "bob@example.invalid", false);
        let carol_id = add_member(&mut w.store, "carol@example.invalid", false);
        let carol_pair = signed_in(&mut w.store, "carol@example.invalid");
        let carol_token = delegated(&mut w, &carol_pair, SIGN_STAFF_AUDIENCE);
        let svc = service(&mut w, SIGN_STAFF_AUDIENCE);
        let (tok, csrf) = admin_session(&mut w);
        w.store.grant_member_link(ActorProof::Browser { token: &tok, csrf: &csrf }, &carol_id, &bob_id).unwrap();
        // Disable carol (the caller).
        raw(&w.data).execute("UPDATE users SET active = 0 WHERE id = ?1", [&carol_id]).unwrap();
        // The caller's account check comes before the link check.
        denied(&decide(&mut w, &svc, &sign_req(&carol_token, "sign.draft.read", Phase::Disclosure, Some(&bob_id))), DenyReason::AccountDisabled);
    }

    #[test]
    fn administrator_has_no_implicit_link() {
        let mut w = world();
        let bob_id = add_member(&mut w.store, "bob@example.invalid", false);
        // Ada is the admin; she has no implicit access to bob's drafts.
        let ada_pair = signed_in(&mut w.store, "ada@example.invalid");
        let ada_token = delegated(&mut w, &ada_pair, SIGN_STAFF_AUDIENCE);
        let svc = service(&mut w, SIGN_STAFF_AUDIENCE);
        denied(&decide(&mut w, &svc, &sign_req(&ada_token, "sign.draft.read", Phase::Disclosure, Some(&bob_id))), DenyReason::NotPermitted);
    }

    #[test]
    fn grant_is_idempotent_and_revoke_is_idempotent() {
        let mut w = world();
        let bob_id = add_member(&mut w.store, "bob@example.invalid", false);
        let carol_id = add_member(&mut w.store, "carol@example.invalid", false);
        let (tok, csrf) = admin_session(&mut w);
        // Double-grant must not error.
        w.store.grant_member_link(ActorProof::Browser { token: &tok, csrf: &csrf }, &carol_id, &bob_id).unwrap();
        w.store.grant_member_link(ActorProof::Browser { token: &tok, csrf: &csrf }, &carol_id, &bob_id).unwrap();
        let grants: i64 = raw(&w.data).query_row("SELECT COUNT(*) FROM audit_events WHERE event = 'member_link_granted'", [], |r| r.get(0)).unwrap();
        assert_eq!(grants, 1, "the second grant writes no audit row");
        // Double-revoke must not error.
        w.store.revoke_member_link(ActorProof::Browser { token: &tok, csrf: &csrf }, &carol_id, &bob_id).unwrap();
        w.store.revoke_member_link(ActorProof::Browser { token: &tok, csrf: &csrf }, &carol_id, &bob_id).unwrap();
        let revokes: i64 = raw(&w.data).query_row("SELECT COUNT(*) FROM audit_events WHERE event = 'member_link_revoked'", [], |r| r.get(0)).unwrap();
        assert_eq!(revokes, 1);
    }

    #[test]
    fn grant_and_revoke_audit_the_administrator_the_caller_and_the_owner() {
        let mut w = world();
        let ada_id: String = raw(&w.data).query_row("SELECT id FROM users WHERE email = 'ada@example.invalid'", [], |r| r.get(0)).unwrap();
        let bob_id = add_member(&mut w.store, "bob@example.invalid", false);
        let carol_id = add_member(&mut w.store, "carol@example.invalid", false);
        let (tok, csrf) = admin_session(&mut w);
        w.store.grant_member_link(ActorProof::Browser { token: &tok, csrf: &csrf }, &carol_id, &bob_id).unwrap();
        w.store.revoke_member_link(ActorProof::Browser { token: &tok, csrf: &csrf }, &carol_id, &bob_id).unwrap();
        for event in ["member_link_granted", "member_link_revoked"] {
            let row: (String, String, String, Option<String>) = raw(&w.data)
                .query_row("SELECT actor_id, subject_id, related_id, link_id FROM audit_events WHERE event = ?1", [event], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })
                .unwrap();
            assert_eq!(
                row,
                (ada_id.clone(), bob_id.clone(), carol_id.clone(), None),
                "{event}: administrator, owner, caller; Sign link_id unchanged"
            );
        }
    }

    #[test]
    fn a_linked_decision_is_audited_and_reports_caller_and_owner() {
        let mut w = world();
        let ada_id: String = raw(&w.data).query_row("SELECT id FROM users WHERE email = 'ada@example.invalid'", [], |r| r.get(0)).unwrap();
        let bob_id = add_member(&mut w.store, "bob@example.invalid", false);
        let carol_id = add_member(&mut w.store, "carol@example.invalid", false);
        let carol_pair = signed_in(&mut w.store, "carol@example.invalid");
        let carol_token = delegated(&mut w, &carol_pair, SIGN_STAFF_AUDIENCE);
        let svc = service(&mut w, SIGN_STAFF_AUDIENCE);
        let (tok, csrf) = admin_session(&mut w);
        w.store.grant_member_link(ActorProof::Browser { token: &tok, csrf: &csrf }, &carol_id, &bob_id).unwrap();
        // Fetch the link id for the assertion.
        let link_id: String =
            raw(&w.data).query_row("SELECT id FROM member_links WHERE caller_id = ?1 AND owner_id = ?2", [&carol_id, &bob_id], |r| r.get(0)).unwrap();
        let d = decide(&mut w, &svc, &sign_req(&carol_token, "sign.draft.read", Phase::Disclosure, Some(&bob_id)));
        assert_eq!((d.decision, d.user_id.as_deref(), d.owner_user_id.as_deref()), ("allow", Some(carol_id.as_str()), Some(bob_id.as_str())));
        // Audit: actor=caller, subject=owner, related_id=granting admin, link_id=link row.
        let row: (String, String, String, String) = raw(&w.data)
            .query_row("SELECT actor_id, subject_id, related_id, link_id FROM audit_events WHERE event = 'member_link_used'", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .unwrap();
        assert_eq!(row, (carol_id, bob_id, ada_id, link_id));
    }

    #[test]
    fn a_link_is_one_way_and_not_transitive() {
        let mut w = world();
        // One admin login: Ada's email budget is 6 per hour.
        let (tok, csrf) = admin_session(&mut w);
        let ids: Vec<String> = ["bob", "carol", "dave"]
            .iter()
            .map(|n| {
                w.store.create_user(ActorProof::Browser { token: &tok, csrf: &csrf }, &format!("{n}@example.invalid"), "Member", false).unwrap().id
            })
            .collect();
        let (bob, carol, dave) = (&ids[0], &ids[1], &ids[2]);
        let bob_token = {
            let p = signed_in(&mut w.store, "bob@example.invalid");
            delegated(&mut w, &p, SIGN_STAFF_AUDIENCE)
        };
        let carol_token = {
            let p = signed_in(&mut w.store, "carol@example.invalid");
            delegated(&mut w, &p, SIGN_STAFF_AUDIENCE)
        };
        let svc = service(&mut w, SIGN_STAFF_AUDIENCE);
        // carol -> bob and bob -> dave.
        w.store.grant_member_link(ActorProof::Browser { token: &tok, csrf: &csrf }, carol, bob).unwrap();
        w.store.grant_member_link(ActorProof::Browser { token: &tok, csrf: &csrf }, bob, dave).unwrap();
        assert_eq!(decide(&mut w, &svc, &sign_req(&carol_token, "sign.draft.read", Phase::Disclosure, Some(bob))).decision, "allow");
        // One-way: bob cannot act for carol.
        denied(&decide(&mut w, &svc, &sign_req(&bob_token, "sign.draft.read", Phase::Disclosure, Some(carol))), DenyReason::NotPermitted);
        // Not transitive: carol cannot act for dave through bob.
        denied(&decide(&mut w, &svc, &sign_req(&carol_token, "sign.draft.read", Phase::Disclosure, Some(dave))), DenyReason::NotPermitted);
    }

    #[test]
    fn grant_needs_the_csrf_token_of_an_administrator_session() {
        let mut w = world();
        let bob_id = add_member(&mut w.store, "bob@example.invalid", false);
        let carol_id = add_member(&mut w.store, "carol@example.invalid", false);
        let (tok, _csrf) = admin_session(&mut w);
        assert!(matches!(
            w.store.grant_member_link(ActorProof::Browser { token: &tok, csrf: "wrong" }, &carol_id, &bob_id),
            Err(AuthError::NotAuthorized)
        ));
        let live: i64 = raw(&w.data).query_row("SELECT COUNT(*) FROM member_links", [], |r| r.get(0)).unwrap();
        assert_eq!(live, 0);
    }

    #[test]
    fn self_link_is_refused() {
        let mut w = world();
        let bob_id = add_member(&mut w.store, "bob@example.invalid", false);
        let (tok, csrf) = admin_session(&mut w);
        assert!(matches!(w.store.grant_member_link(ActorProof::Browser { token: &tok, csrf: &csrf }, &bob_id, &bob_id), Err(AuthError::SelfLink)));
    }

    #[test]
    fn non_admin_cannot_grant_a_link() {
        let mut w = world();
        let bob_id = add_member(&mut w.store, "bob@example.invalid", false);
        let carol_id = add_member(&mut w.store, "carol@example.invalid", false);
        // Sign carol in as a non-admin and get her session.
        let started = w.store.start_login("carol@example.invalid", IpAddr::V4(Ipv4Addr::new(10, 9, 0, 6))).unwrap();
        let s = w.store.verify_code(&started.transaction_id, &started.csrf_token, &started.code.unwrap()).unwrap();
        assert!(matches!(
            w.store.grant_member_link(ActorProof::Browser { token: &s.token, csrf: &s.csrf_token }, &bob_id, &carol_id),
            Err(AuthError::NotAuthorized)
        ));
    }

    #[test]
    fn existing_sign_staff_operations_unaffected_by_policy_v3() {
        // Submission ops are self-owned: the caller must name itself as owner.
        let mut w = world();
        let ada_id = user_id(&w, "ada@example.invalid");
        let ada_pair = signed_in(&mut w.store, "ada@example.invalid");
        let ada_token = delegated(&mut w, &ada_pair, SIGN_STAFF_AUDIENCE);
        let svc = service(&mut w, SIGN_STAFF_AUDIENCE);
        let sub_id = "sub_00000000000000000000000000000001";
        let mut r = CheckRequest {
            version: 1,
            request_id: "d".repeat(32),
            audience: SIGN_STAFF_AUDIENCE.into(),
            product_installation_id: PRODUCT.into(),
            operation: "sign.submission.send".into(),
            phase: Phase::Admission,
            target: Target { kind: "sign_submission".into(), id: sub_id.into(), auth_user_id: Some(ada_id.clone()) },
            subject_token: ada_token.clone(),
        };
        assert_eq!(decide(&mut w, &svc, &r).decision, "allow");
        r.operation = "sign.submission.read".into();
        assert_eq!(decide(&mut w, &svc, &r).decision, "allow");
    }

    /// (operation, phases where it appears). Owner required in every phase listed.
    fn owned_ops() -> Vec<(&'static str, Vec<Phase>)> {
        vec![
            ("sign.draft.save", vec![Phase::Admission, Phase::Effect, Phase::Disclosure]),
            ("sign.draft.read", vec![Phase::Admission, Phase::Disclosure]),
            ("sign.draft.list", vec![Phase::Admission, Phase::Disclosure]),
            ("sign.draft.delete", vec![Phase::Admission, Phase::Effect, Phase::Disclosure]),
        ]
    }

    #[test]
    fn owned_draft_operations_enforce_the_owner_and_link_in_every_phase() {
        let mut w = world();
        let (tok, csrf) = admin_session(&mut w);
        let bob = w.store.create_user(ActorProof::Browser { token: &tok, csrf: &csrf }, "bob@example.invalid", "Bob", false).unwrap().id;
        let carol = w.store.create_user(ActorProof::Browser { token: &tok, csrf: &csrf }, "carol@example.invalid", "Carol", false).unwrap().id;
        let bob_token = {
            let p = signed_in(&mut w.store, "bob@example.invalid");
            delegated(&mut w, &p, SIGN_STAFF_AUDIENCE)
        };
        let carol_token = {
            let p = signed_in(&mut w.store, "carol@example.invalid");
            delegated(&mut w, &p, SIGN_STAFF_AUDIENCE)
        };
        let svc = service(&mut w, SIGN_STAFF_AUDIENCE);
        for (op, phases) in owned_ops() {
            for phase in phases {
                let at = format!("{op} {phase:?}");
                // Owner allowed; caller == owner, no link.
                let d = decide(&mut w, &svc, &sign_req(&bob_token, op, phase, Some(&bob)));
                assert_eq!((d.decision, d.owner_user_id), ("allow", None), "owner {at}");
                // Missing owner → InvalidTarget.
                denied(&decide(&mut w, &svc, &sign_req(&carol_token, op, phase, None)), DenyReason::InvalidTarget);
                denied(&decide(&mut w, &svc, &sign_req(&bob_token, op, phase, None)), DenyReason::InvalidTarget);
                // Unlinked caller → NotPermitted.
                denied(&decide(&mut w, &svc, &sign_req(&carol_token, op, phase, Some(&bob))), DenyReason::NotPermitted);
                // Grant link; linked caller → allow with owner_user_id set.
                w.store.grant_member_link(ActorProof::Browser { token: &tok, csrf: &csrf }, &carol, &bob).unwrap();
                let d = decide(&mut w, &svc, &sign_req(&carol_token, op, phase, Some(&bob)));
                assert_eq!((d.decision, d.owner_user_id.as_deref()), ("allow", Some(bob.as_str())), "linked {at}");
                // Inactive caller → AccountDisabled.
                raw(&w.data).execute("UPDATE users SET active = 0 WHERE id = ?1", [&carol]).unwrap();
                denied(&decide(&mut w, &svc, &sign_req(&carol_token, op, phase, Some(&bob))), DenyReason::AccountDisabled);
                raw(&w.data).execute("UPDATE users SET active = 1 WHERE id = ?1", [&carol]).unwrap();
                // Inactive owner → TargetUserInactive.
                raw(&w.data).execute("UPDATE users SET active = 0 WHERE id = ?1", [&bob]).unwrap();
                denied(&decide(&mut w, &svc, &sign_req(&carol_token, op, phase, Some(&bob))), DenyReason::TargetUserInactive);
                raw(&w.data).execute("UPDATE users SET active = 1 WHERE id = ?1", [&bob]).unwrap();
                // Revoke link → NotPermitted.
                w.store.revoke_member_link(ActorProof::Browser { token: &tok, csrf: &csrf }, &carol, &bob).unwrap();
                denied(&decide(&mut w, &svc, &sign_req(&carol_token, op, phase, Some(&bob))), DenyReason::NotPermitted);
            }
        }
    }

    #[test]
    fn submission_operations_allow_linked_member_for_owner() {
        let mut w = world();
        let (tok, csrf) = admin_session(&mut w);
        let bob = w.store.create_user(ActorProof::Browser { token: &tok, csrf: &csrf }, "bob@example.invalid", "Bob", false).unwrap().id;
        let carol = w.store.create_user(ActorProof::Browser { token: &tok, csrf: &csrf }, "carol@example.invalid", "Carol", false).unwrap().id;
        let carol_token = {
            let p = signed_in(&mut w.store, "carol@example.invalid");
            delegated(&mut w, &p, SIGN_STAFF_AUDIENCE)
        };
        let svc = service(&mut w, SIGN_STAFF_AUDIENCE);
        let sub_id = "sub_00000000000000000000000000000001";
        let submission = |op: &str, phase: Phase, owner: Option<&str>| CheckRequest {
            version: 1,
            request_id: "f".repeat(32),
            audience: SIGN_STAFF_AUDIENCE.into(),
            product_installation_id: PRODUCT.into(),
            operation: op.into(),
            phase,
            target: Target { kind: "sign_submission".into(), id: sub_id.into(), auth_user_id: owner.map(str::to_owned) },
            subject_token: carol_token.clone(),
        };
        w.store.grant_member_link(ActorProof::Browser { token: &tok, csrf: &csrf }, &carol, &bob).unwrap();
        for (op, phases) in [
            ("sign.submission.send", vec![Phase::Admission, Phase::Effect, Phase::Disclosure]),
            ("sign.submission.read", vec![Phase::Admission, Phase::Disclosure]),
        ] {
            for phase in phases {
                let at = format!("{op} {phase:?}");
                let d = decide(&mut w, &svc, &submission(op, phase, Some(&bob)));
                assert_eq!((d.decision, d.owner_user_id.as_deref()), ("allow", Some(bob.as_str())), "linked {at}");
                denied(&decide(&mut w, &svc, &submission(op, phase, None)), DenyReason::InvalidTarget);
                let d = decide(&mut w, &svc, &submission(op, phase, Some(&carol)));
                assert_eq!((d.decision, d.owner_user_id), ("allow", None), "self {at}");
            }
        }
        // Control: a non-submission Sign operation still delegates to the linked caller.
        let d = decide(&mut w, &svc, &sign_req(&carol_token, "sign.draft.read", Phase::Disclosure, Some(&bob)));
        assert_eq!((d.decision, d.owner_user_id.as_deref()), ("allow", Some(bob.as_str())));
    }

    #[test]
    fn draft_create_has_no_owner_at_admission_and_needs_one_after() {
        let mut w = world();
        let bob = add_member(&mut w.store, "bob@example.invalid", false);
        add_member(&mut w.store, "carol@example.invalid", false);
        let carol_token = {
            let p = signed_in(&mut w.store, "carol@example.invalid");
            delegated(&mut w, &p, SIGN_STAFF_AUDIENCE)
        };
        let svc = service(&mut w, SIGN_STAFF_AUDIENCE);
        let mut check = |phase: Phase, owner: Option<&str>| decide(&mut w, &svc, &sign_req(&carol_token, "sign.draft.create", phase, owner));
        assert_eq!(check(Phase::Admission, None).decision, "allow");
        denied(&check(Phase::Admission, Some(&bob)), DenyReason::InvalidTarget);
        denied(&check(Phase::Effect, None), DenyReason::InvalidTarget);
        denied(&check(Phase::Disclosure, None), DenyReason::InvalidTarget);
        denied(&check(Phase::Effect, Some(&bob)), DenyReason::NotPermitted);
    }

    fn member_link(w: &mut W, caller_id: &str, owner_id: &str) {
        let admin_id = user_id(w, "ada@example.invalid");
        raw(&w.data)
            .execute(
                "INSERT INTO member_links (id, caller_id, owner_id, firm_id, created_by, created_at) VALUES (?,?,?,?,?,?)",
                rusqlite::params!["link-01", caller_id, owner_id, "firm", admin_id, w.clock.now()],
            )
            .unwrap();
    }

    fn staff_req(token: &str, operation: &str, phase: Phase, kind: &str, id: &str, owner: Option<&str>) -> CheckRequest {
        CheckRequest {
            version: 1,
            request_id: "a".repeat(32),
            audience: SIGN_STAFF_AUDIENCE.into(),
            product_installation_id: PRODUCT.into(),
            operation: operation.into(),
            phase,
            target: Target { kind: kind.into(), id: id.into(), auth_user_id: owner.map(str::to_owned) },
            subject_token: token.into(),
        }
    }

    fn linked_world() -> (W, String, String, String, String) {
        let mut w = world();
        let owner = add_member(&mut w.store, "bob@example.invalid", false);
        let caller = add_member(&mut w.store, "carol@example.invalid", false);
        let pair = signed_in(&mut w.store, "carol@example.invalid");
        let token = delegated(&mut w, &pair, SIGN_STAFF_AUDIENCE);
        let svc = service(&mut w, SIGN_STAFF_AUDIENCE);
        (w, owner, caller, token, svc)
    }

    #[test]
    fn linked_member_can_send_for_owner() {
        let (mut w, owner, caller, token, svc) = linked_world();
        member_link(&mut w, &caller, &owner);
        let d = decide(&mut w, &svc, &staff_req(&token, "sign.submission.send", Phase::Admission, "sign_submission", "sub-id", Some(&owner)));
        assert_eq!(d.decision, "allow");
    }

    #[test]
    fn linked_member_can_read_for_owner() {
        let (mut w, owner, caller, token, svc) = linked_world();
        member_link(&mut w, &caller, &owner);
        let d = decide(&mut w, &svc, &staff_req(&token, "sign.submission.read", Phase::Admission, "sign_submission", "sub-id", Some(&owner)));
        assert_eq!(d.decision, "allow");
    }

    #[test]
    fn unlinked_member_is_refused_send_for_owner() {
        let (mut w, owner, _caller, token, svc) = linked_world();
        denied(
            &decide(&mut w, &svc, &staff_req(&token, "sign.submission.send", Phase::Admission, "sign_submission", "sub-id", Some(&owner))),
            DenyReason::NotPermitted,
        );
    }

    #[test]
    fn linked_member_can_list_records() {
        let (mut w, owner, caller, token, svc) = linked_world();
        member_link(&mut w, &caller, &owner);
        let d = decide(&mut w, &svc, &staff_req(&token, "sign.record.list", Phase::Admission, "sign_installation", PRODUCT, Some(&owner)));
        assert_eq!(d.decision, "allow");
    }

    #[test]
    fn linked_member_can_read_record() {
        let (mut w, owner, caller, token, svc) = linked_world();
        member_link(&mut w, &caller, &owner);
        let d = decide(&mut w, &svc, &staff_req(&token, "sign.record.read", Phase::Admission, "sign_record", "rec-id", Some(&owner)));
        assert_eq!(d.decision, "allow");
    }

    #[test]
    fn linked_member_can_delete_record() {
        let (mut w, owner, caller, token, svc) = linked_world();
        member_link(&mut w, &caller, &owner);
        let d = decide(&mut w, &svc, &staff_req(&token, "sign.record.delete", Phase::Admission, "sign_record", "rec-id", Some(&owner)));
        assert_eq!(d.decision, "allow");
    }

    #[test]
    fn unlinked_member_refused_record_delete() {
        let (mut w, owner, _caller, token, svc) = linked_world();
        denied(
            &decide(&mut w, &svc, &staff_req(&token, "sign.record.delete", Phase::Admission, "sign_record", "rec-id", Some(&owner))),
            DenyReason::NotPermitted,
        );
    }

    #[test]
    fn policy_version_is_5() {
        let mut w = world();
        let pair = signed_in(&mut w.store, "ada@example.invalid");
        let token = delegated(&mut w, &pair, SIGN_STAFF_AUDIENCE);
        let svc = service(&mut w, SIGN_STAFF_AUDIENCE);
        let sub_id = "sub_00000000000000000000000000000001";
        let r = CheckRequest {
            version: 1,
            request_id: "e".repeat(32),
            audience: SIGN_STAFF_AUDIENCE.into(),
            product_installation_id: PRODUCT.into(),
            operation: "sign.submission.send".into(),
            phase: Phase::Admission,
            target: Target { kind: "sign_submission".into(), id: sub_id.into(), auth_user_id: None },
            subject_token: token,
        };
        assert_eq!(decide(&mut w, &svc, &r).policy_version, 5);
    }
}

mod draft_links {
    use super::*;
    const OPS: &[&str] = &[
        "draft.document.create",
        "draft.document.save",
        "draft.document.read",
        "draft.document.list",
        "draft.document.export",
        "draft.document.delete",
        "draft.document.recover",
        "draft.proceeding.create",
        "draft.proceeding.save",
        "draft.proceeding.read",
        "draft.proceeding.list",
        "draft.proceeding.delete",
    ];
    fn draft_req(token: &str, operation: &str, phase: Phase, owner: Option<&str>) -> CheckRequest {
        let (kind, id) = if operation.ends_with(".list") {
            ("draft_installation", PRODUCT)
        } else if operation.contains("template") {
            ("draft_template", "tpl_00000000000000000000000000000001")
        } else if operation.contains("proceeding") {
            ("draft_proceeding", "prd_00000000000000000000000000000001")
        } else {
            ("draft_document", "doc_00000000000000000000000000000001")
        };
        CheckRequest {
            version: 1,
            request_id: "d".repeat(32),
            audience: DRAFT_STAFF_AUDIENCE.into(),
            product_installation_id: PRODUCT.into(),
            operation: operation.into(),
            phase,
            target: Target { kind: kind.into(), id: id.into(), auth_user_id: owner.map(str::to_owned) },
            subject_token: token.into(),
        }
    }
    fn setup() -> (W, String, String, String, String) {
        let mut w = world();
        let bob = add_member(&mut w.store, "bob@example.invalid", false);
        let carol = add_member(&mut w.store, "carol@example.invalid", false);
        let carol_pair = signed_in(&mut w.store, "carol@example.invalid");
        let token = delegated(&mut w, &carol_pair, DRAFT_STAFF_AUDIENCE);
        let svc = service(&mut w, DRAFT_STAFF_AUDIENCE);
        (w, bob, carol, token, svc)
    }
    fn admin_session(w: &mut W) -> (String, String) {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(5);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let started = w.store.start_login("ada@example.invalid", IpAddr::V4(Ipv4Addr::new(10, 9, 1, n as u8))).unwrap();
        let s = w.store.verify_code(&started.transaction_id, &started.csrf_token, &started.code.unwrap()).unwrap();
        (s.token, s.csrf_token)
    }
    fn sign_req_local(token: &str, operation: &str, phase: Phase, owner: Option<&str>) -> CheckRequest {
        let (kind, id) =
            if operation == "sign.draft.list" { ("sign_installation", PRODUCT) } else { ("sign_draft", "dft_00000000000000000000000000000001") };
        CheckRequest {
            version: 1,
            request_id: "c".repeat(32),
            audience: SIGN_STAFF_AUDIENCE.into(),
            product_installation_id: PRODUCT.into(),
            operation: operation.into(),
            phase,
            target: Target { kind: kind.into(), id: id.into(), auth_user_id: owner.map(str::to_owned) },
            subject_token: token.into(),
        }
    }
    fn grant(w: &mut W, sess: &(String, String), caller: &str, owner: &str) {
        w.store.grant_draft_link(ActorProof::Browser { token: &sess.0, csrf: &sess.1 }, caller, owner).unwrap();
    }

    #[test]
    fn owner_acts_without_link_and_create_admission_needs_no_owner() {
        let mut w = world();
        let bob = add_member(&mut w.store, "bob@example.invalid", false);
        let pair = signed_in(&mut w.store, "bob@example.invalid");
        let token = delegated(&mut w, &pair, DRAFT_STAFF_AUDIENCE);
        let svc = service(&mut w, DRAFT_STAFF_AUDIENCE);
        assert_eq!(decide(&mut w, &svc, &draft_req(&token, "draft.document.create", Phase::Admission, None)).decision, "allow");
        assert_eq!(decide(&mut w, &svc, &draft_req(&token, "draft.document.create", Phase::Effect, Some(&bob))).decision, "allow");
        assert_eq!(decide(&mut w, &svc, &draft_req(&token, "draft.document.read", Phase::Disclosure, Some(&bob))).decision, "allow");
    }

    #[test]
    fn draft_link_allows_every_operation() {
        let (mut w, bob, carol, token, svc) = setup();
        let sess = admin_session(&mut w);
        grant(&mut w, &sess, &carol, &bob);
        for op in OPS {
            let phase = if op.contains(".read") || op.ends_with(".list") || op.ends_with(".export") { Phase::Disclosure } else { Phase::Effect };
            let d = decide(&mut w, &svc, &draft_req(&token, op, phase, Some(&bob)));
            assert_eq!(d.decision, "allow", "{op}: {:?}", d.deny_reason);
            assert_eq!(d.owner_user_id.as_deref(), Some(bob.as_str()), "{op} reports the owner");
        }
        let used: i64 = raw(&w.data).query_row("SELECT COUNT(*) FROM audit_events WHERE event = 'draft_link_used'", [], |r| r.get(0)).unwrap();
        assert!(used >= 1, "linked decisions write draft_link_used");
    }

    #[test]
    fn a_draft_link_gives_nothing_for_firm_templates() {
        let (mut w, bob, carol, token, svc) = setup();
        let sess = admin_session(&mut w);
        grant(&mut w, &sess, &carol, &bob);
        for (op, phase) in [
            ("draft.template.list", Phase::Admission),
            ("draft.template.read", Phase::Disclosure),
            ("draft.template.create", Phase::Effect),
            ("draft.template.publish", Phase::Effect),
            ("draft.template.save", Phase::Effect),
            ("draft.template.delete", Phase::Effect),
        ] {
            assert_eq!(decide(&mut w, &svc, &draft_req(&token, op, phase, Some(&carol))).decision, "allow", "{op}");
            assert_eq!(decide(&mut w, &svc, &draft_req(&token, op, phase, Some(&bob))).decision, "deny", "{op}");
        }
    }

    #[test]
    fn sign_link_alone_refused_for_every_draft_operation() {
        let (mut w, bob, carol, token, svc) = setup();
        let (tok, csrf) = admin_session(&mut w);
        w.store.grant_member_link(ActorProof::Browser { token: &tok, csrf: &csrf }, &carol, &bob).unwrap();
        for op in OPS {
            let phase = if op.contains(".read") || op.ends_with(".list") || op.ends_with(".export") { Phase::Disclosure } else { Phase::Effect };
            denied(&decide(&mut w, &svc, &draft_req(&token, op, phase, Some(&bob))), DenyReason::NotPermitted);
        }
    }

    #[test]
    fn draft_link_alone_refused_for_sign() {
        let (mut w, bob, carol, _token, _svc) = setup();
        let sess = admin_session(&mut w);
        grant(&mut w, &sess, &carol, &bob);
        let pair = signed_in(&mut w.store, "carol@example.invalid");
        let token = delegated(&mut w, &pair, SIGN_STAFF_AUDIENCE);
        let svc = service(&mut w, SIGN_STAFF_AUDIENCE);
        denied(&decide(&mut w, &svc, &sign_req_local(&token, "sign.draft.read", Phase::Disclosure, Some(&bob))), DenyReason::NotPermitted);
        denied(&decide(&mut w, &svc, &sign_req_local(&token, "sign.draft.create", Phase::Effect, Some(&bob))), DenyReason::NotPermitted);
    }

    #[test]
    fn non_owner_without_link_admin_and_wrong_audience_refused() {
        let (mut w, bob, _carol, token, svc) = setup();
        denied(&decide(&mut w, &svc, &draft_req(&token, "draft.document.read", Phase::Disclosure, Some(&bob))), DenyReason::NotPermitted);
        // Admin (Ada) without a Draft link.
        let ada_pair = signed_in(&mut w.store, "ada@example.invalid");
        let ada_token = delegated(&mut w, &ada_pair, DRAFT_STAFF_AUDIENCE);
        denied(&decide(&mut w, &svc, &draft_req(&ada_token, "draft.document.read", Phase::Disclosure, Some(&bob))), DenyReason::NotPermitted);
        // Sign token against the Draft service, and Draft token against the Sign service.
        let sign_svc = service(&mut w, SIGN_STAFF_AUDIENCE);
        let sign_pair = signed_in(&mut w.store, "carol@example.invalid");
        let sign_token = delegated(&mut w, &sign_pair, SIGN_STAFF_AUDIENCE);
        denied(&decide(&mut w, &svc, &draft_req(&sign_token, "draft.document.read", Phase::Disclosure, Some(&bob))), DenyReason::WrongAudience);
        denied(&decide(&mut w, &sign_svc, &sign_req_local(&token, "sign.draft.read", Phase::Disclosure, Some(&bob))), DenyReason::WrongAudience);
    }

    #[test]
    fn reverse_and_transitive_links_refused() {
        let mut w = world();
        let bob = add_member(&mut w.store, "bob@example.invalid", false);
        let carol = add_member(&mut w.store, "carol@example.invalid", false);
        let dave = add_member(&mut w.store, "dave@example.invalid", false);
        // Direct insert: three add_member logins already spend Ada's hourly
        // login allowance, so no fourth admin login is available here.
        let ada_id: String = raw(&w.data).query_row("SELECT id FROM users WHERE email = 'ada@example.invalid'", [], |r| r.get(0)).unwrap();
        for (caller, owner) in [(&carol, &bob), (&bob, &dave)] {
            raw(&w.data)
                .execute(
                    "INSERT INTO draft_links (id, caller_id, owner_id, firm_id, created_by, created_at) VALUES (?,?,?,?,?,?)",
                    rusqlite::params![format!("dl_{caller}"), caller, owner, "firm", &ada_id, 1],
                )
                .unwrap();
        }
        let svc = service(&mut w, DRAFT_STAFF_AUDIENCE);
        let carol_pair = signed_in(&mut w.store, "carol@example.invalid");
        let carol_token = delegated(&mut w, &carol_pair, DRAFT_STAFF_AUDIENCE);
        denied(&decide(&mut w, &svc, &draft_req(&carol_token, "draft.document.read", Phase::Disclosure, Some(&dave))), DenyReason::NotPermitted);
        let dave_pair = signed_in(&mut w.store, "dave@example.invalid");
        let dave_token = delegated(&mut w, &dave_pair, DRAFT_STAFF_AUDIENCE);
        denied(&decide(&mut w, &svc, &draft_req(&dave_token, "draft.document.read", Phase::Disclosure, Some(&bob))), DenyReason::NotPermitted);
    }

    #[test]
    fn revoked_and_disabled_refused() {
        let (mut w, bob, carol, token, svc) = setup();
        let sess = admin_session(&mut w);
        grant(&mut w, &sess, &carol, &bob);
        assert_eq!(decide(&mut w, &svc, &draft_req(&token, "draft.document.read", Phase::Disclosure, Some(&bob))).decision, "allow");
        w.store.revoke_draft_link(ActorProof::Browser { token: &sess.0, csrf: &sess.1 }, &carol, &bob).unwrap();
        denied(&decide(&mut w, &svc, &draft_req(&token, "draft.document.read", Phase::Disclosure, Some(&bob))), DenyReason::NotPermitted);
        grant(&mut w, &sess, &carol, &bob);
        raw(&w.data).execute("UPDATE users SET active = 0 WHERE id = ?1", [&carol]).unwrap();
        denied(&decide(&mut w, &svc, &draft_req(&token, "draft.document.read", Phase::Disclosure, Some(&bob))), DenyReason::AccountDisabled);
        raw(&w.data).execute("UPDATE users SET active = 1 WHERE id = ?1", [&carol]).unwrap();
        raw(&w.data).execute("UPDATE users SET active = 0 WHERE id = ?1", [&bob]).unwrap();
        denied(&decide(&mut w, &svc, &draft_req(&token, "draft.document.read", Phase::Disclosure, Some(&bob))), DenyReason::TargetUserInactive);
    }

    #[test]
    fn upgrade_from_previous_schema_keeps_sign_links_working() {
        let mut w = world();
        let bob = add_member(&mut w.store, "bob@example.invalid", false);
        let carol = add_member(&mut w.store, "carol@example.invalid", false);
        let (tok, csrf) = admin_session(&mut w);
        w.store.grant_member_link(ActorProof::Browser { token: &tok, csrf: &csrf }, &carol, &bob).unwrap();
        // Simulate a pre-v11 database: no draft_links table, version 10.
        downgrade_to_v11(&w.data);
        raw(&w.data).execute_batch("DROP TABLE draft_links; PRAGMA user_version = 10;").unwrap();
        let clock = w.clock.clone();
        let data = w.data.clone();
        drop(w.store);
        let store = Store::open(&data, clock).unwrap();
        assert_eq!(raw(&data).query_row::<i64, _, _>("PRAGMA user_version", [], |r| r.get(0)).unwrap(), 13);
        let mut w2 = W { store, clock: Arc::new(ManualClock::new(T0)), _dir: temp_root(), data };
        let pair = signed_in(&mut w2.store, "carol@example.invalid");
        let token = delegated(&mut w2, &pair, SIGN_STAFF_AUDIENCE);
        let svc = service(&mut w2, SIGN_STAFF_AUDIENCE);
        assert_eq!(decide(&mut w2, &svc, &sign_req_local(&token, "sign.draft.read", Phase::Disclosure, Some(&bob))).decision, "allow");
    }

    fn is_read(op: &str) -> bool {
        op.contains(".read") || op.ends_with(".list") || op.ends_with(".export")
    }
    fn is_create(op: &str) -> bool {
        op.ends_with(".create")
    }

    /// Every op x every phase x owner/link state. Reads reject Effect;
    /// creates need no owner only at Admission.
    #[test]
    fn all_ops_all_phases_by_state() {
        let (mut w, bob, carol, token, svc) = setup();
        let sess = admin_session(&mut w);
        let bob_pair = signed_in(&mut w.store, "bob@example.invalid");
        let bob_token = delegated(&mut w, &bob_pair, DRAFT_STAFF_AUDIENCE);
        for state in ["unlinked", "sign-only", "linked", "revoked"] {
            match state {
                "sign-only" => w.store.grant_member_link(ActorProof::Browser { token: &sess.0, csrf: &sess.1 }, &carol, &bob).unwrap(),
                "linked" => grant(&mut w, &sess, &carol, &bob),
                "revoked" => w.store.revoke_draft_link(ActorProof::Browser { token: &sess.0, csrf: &sess.1 }, &carol, &bob).unwrap(),
                _ => (),
            }
            for op in OPS {
                for phase in [Phase::Admission, Phase::Effect, Phase::Disclosure] {
                    let owner = if is_create(op) && phase == Phase::Admission { None } else { Some(bob.as_str()) };
                    let valid_phase = !(is_read(op) && phase == Phase::Effect);
                    let d = decide(&mut w, &svc, &draft_req(&bob_token, op, phase, owner));
                    assert_eq!(d.decision, if valid_phase { "allow" } else { "deny" }, "self {op} {phase:?}");
                    let d = decide(&mut w, &svc, &draft_req(&token, op, phase, owner));
                    let allowed = valid_phase && (owner.is_none() || state == "linked");
                    assert_eq!(d.decision, if allowed { "allow" } else { "deny" }, "{state} {op} {phase:?}: {:?}", d.deny_reason);
                    if valid_phase && owner.is_some() && state != "linked" {
                        assert_eq!(d.deny_reason, Some(DenyReason::NotPermitted), "{state} {op} {phase:?}");
                    }
                    let d = decide(&mut w, &svc, &draft_req(&token, op, phase, None));
                    if is_create(op) && phase == Phase::Admission {
                        assert_eq!(d.decision, "allow", "ownerless {state} {op} {phase:?}");
                    } else {
                        assert_eq!(d.deny_reason, Some(DenyReason::InvalidTarget), "ownerless {state} {op} {phase:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn every_wrong_target_type_refused() {
        let (mut w, bob, _carol, token, svc) = setup();
        let kinds = ["draft_document", "draft_proceeding", "draft_installation", "sign_draft", "sign_submission", "bogus"];
        for op in OPS {
            let correct = if op.ends_with(".list") {
                "draft_installation"
            } else if op.contains("proceeding") {
                "draft_proceeding"
            } else {
                "draft_document"
            };
            for kind in kinds {
                if kind == correct {
                    continue;
                }
                let mut r = draft_req(&token, op, Phase::Disclosure, Some(&bob));
                r.target.kind = kind.into();
                if kind == "draft_installation" {
                    r.target.id = PRODUCT.into();
                }
                let d = decide(&mut w, &svc, &r);
                assert_eq!(d.deny_reason, Some(DenyReason::InvalidTarget), "{op} with target {kind}");
            }
        }
    }

    #[test]
    fn audit_events_carry_actor_owner_link_and_name() {
        let (mut w, bob, carol, token, svc) = setup();
        let admin = user_id(&w, "ada@example.invalid");
        let sess = admin_session(&mut w);
        let live_id = |w: &W| -> String {
            raw(&w.data)
                .query_row("SELECT id FROM draft_links WHERE caller_id = ?1 AND owner_id = ?2 AND revoked_at IS NULL", [&carol, &bob], |r| r.get(0))
                .unwrap()
        };
        let events = |w: &W| -> Vec<(String, String, String, String, Option<String>)> {
            raw(&w.data)
                .prepare("SELECT event, actor_id, subject_id, related_id, link_id FROM audit_events WHERE event LIKE 'draft_link_%' ORDER BY id")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
        };
        grant(&mut w, &sess, &carol, &bob);
        let first = live_id(&w);
        let granted = events(&w);
        grant(&mut w, &sess, &carol, &bob);
        assert_eq!(events(&w), granted, "idempotent grant adds no event");
        assert_eq!(decide(&mut w, &svc, &draft_req(&token, "draft.document.read", Phase::Disclosure, Some(&bob))).decision, "allow");
        w.store.revoke_draft_link(ActorProof::Browser { token: &sess.0, csrf: &sess.1 }, &carol, &bob).unwrap();
        let revoked = events(&w);
        w.store.revoke_draft_link(ActorProof::Browser { token: &sess.0, csrf: &sess.1 }, &carol, &bob).unwrap();
        assert_eq!(events(&w), revoked, "idempotent revoke adds no event");
        grant(&mut w, &sess, &carol, &bob);
        let second = live_id(&w);
        assert_ne!(first, second, "regrant creates a new link row");
        assert_eq!(decide(&mut w, &svc, &draft_req(&token, "draft.document.read", Phase::Disclosure, Some(&bob))).decision, "allow");
        w.store.revoke_draft_link(ActorProof::Browser { token: &sess.0, csrf: &sess.1 }, &carol, &bob).unwrap();
        let mut expected = Vec::new();
        for link in [first, second] {
            for (event, actor, related) in
                [("draft_link_granted", &admin, &carol), ("draft_link_used", &carol, &admin), ("draft_link_revoked", &admin, &carol)]
            {
                expected.push((event.into(), actor.clone(), bob.clone(), related.clone(), Some(link.clone())));
            }
        }
        assert_eq!(events(&w), expected);
    }

    #[test]
    fn linked_owners_only_live_active_draft_links() {
        let (mut w, bob, carol, token, svc) = setup();
        let sess = admin_session(&mut w);
        grant(&mut w, &sess, &carol, &bob);
        let owners = w.store.draft_linked_owners(&svc, PRODUCT, &token).unwrap();
        assert_eq!(owners, vec![(bob.clone(), "Member".to_string())]);
        // Sign links and self never appear; revoked and inactive owners drop out.
        w.store.grant_member_link(ActorProof::Browser { token: &sess.0, csrf: &sess.1 }, &carol, &bob).unwrap();
        assert_eq!(w.store.draft_linked_owners(&svc, PRODUCT, &token).unwrap().len(), 1);
        w.store.revoke_draft_link(ActorProof::Browser { token: &sess.0, csrf: &sess.1 }, &carol, &bob).unwrap();
        assert!(w.store.draft_linked_owners(&svc, PRODUCT, &token).unwrap().is_empty());
        // Wrong-audience service credential and a non-Draft token are refused.
        let sign_svc = service(&mut w, SIGN_STAFF_AUDIENCE);
        assert!(w.store.draft_linked_owners(&sign_svc, PRODUCT, &token).is_err());
        assert!(w.store.draft_linked_owners(&svc, PRODUCT, &"0".repeat(64)).is_err());
        // A live link, and a real token of the same member for another audience.
        grant(&mut w, &sess, &carol, &bob);
        let pair = signed_in(&mut w.store, "carol@example.invalid");
        let sign_token = delegated(&mut w, &pair, SIGN_STAFF_AUDIENCE);
        assert!(matches!(w.store.draft_linked_owners(&svc, PRODUCT, &sign_token), Err(AuthError::NotAuthorized)));
    }

    #[test]
    fn linked_owners_refuses_inactive_revoked_and_expired() {
        let (mut w, bob, carol, token, svc) = setup();
        let sess = admin_session(&mut w);
        grant(&mut w, &sess, &carol, &bob);
        // Inactive owner drops out of the reply.
        w.store.set_user_active(ActorProof::Browser { token: &sess.0, csrf: &sess.1 }, &bob, false).unwrap();
        assert!(w.store.draft_linked_owners(&svc, PRODUCT, &token).unwrap().is_empty());
        w.store.set_user_active(ActorProof::Browser { token: &sess.0, csrf: &sess.1 }, &bob, true).unwrap();
        // Inactive caller is refused.
        w.store.set_user_active(ActorProof::Browser { token: &sess.0, csrf: &sess.1 }, &carol, false).unwrap();
        assert!(w.store.draft_linked_owners(&svc, PRODUCT, &token).is_err());
        w.store.set_user_active(ActorProof::Browser { token: &sess.0, csrf: &sess.1 }, &carol, true).unwrap();
        // Revoked session is refused. Vary the login IP: signed_in's fixed IP
        // would hit the peer hourly limit after setup's logins.
        let login = |w: &mut W, email: &str, n: u8| -> (String, String) {
            // Step past the hourly issuance window so repeated logins as the
            // same member do not hit the per-email limit.
            w.clock.advance(3601);
            let started = w.store.start_login(email, IpAddr::V4(Ipv4Addr::new(10, 9, 4, n))).unwrap();
            let s = w.store.verify_code(&started.transaction_id, &started.csrf_token, &started.code.unwrap()).unwrap();
            (s.token, s.csrf_token)
        };
        let (session, csrf) = login(&mut w, "carol@example.invalid", 1);
        let token2 = delegated(&mut w, &session, DRAFT_STAFF_AUDIENCE);
        assert_eq!(w.store.draft_linked_owners(&svc, PRODUCT, &token2).unwrap().len(), 1);
        w.store.sign_out(&session, &csrf).unwrap();
        assert!(w.store.draft_linked_owners(&svc, PRODUCT, &token2).is_err());
        // Expired token is refused.
        let (session, _) = login(&mut w, "carol@example.invalid", 2);
        let token3 = delegated(&mut w, &session, DRAFT_STAFF_AUDIENCE);
        w.clock.advance(1200);
        assert!(w.store.draft_linked_owners(&svc, PRODUCT, &token3).is_err());
    }

    #[test]
    fn linked_owners_without_installation_is_unavailable() {
        let dir = temp_root();
        let data = dir.path().join("data");
        let clock = Arc::new(ManualClock::new(T0));
        let mut store = Store::open(&data, clock).unwrap();
        store.bootstrap("ada@example.invalid", "Ada").unwrap();
        // No init_installation: no installation identity.
        assert!(matches!(store.draft_linked_owners(&"0".repeat(64), PRODUCT, &"0".repeat(64)), Err(AuthError::AdmissionUnavailable)));
    }

    #[test]
    fn draft_link_grant_is_capped_at_the_linked_owners_maximum() {
        let mut w = world();
        let sess = admin_session(&mut w);
        let caller = add_member(&mut w.store, "caller@example.invalid", false);
        // Insert owners directly: 32 logins would hit the peer hourly limit.
        let mut owners = Vec::new();
        {
            let mut conn = raw(&w.data);
            let tx = conn.transaction().unwrap();
            for i in 0..32 {
                let id = format!("{i:032x}");
                tx.execute(
                    "INSERT INTO users (id, firm_id, email, display_name, active, is_admin, created_at) VALUES (?1, 'firm', ?2, 'Owner', 1, 0, 0)",
                    rusqlite::params![id, format!("owner{i}@example.invalid")],
                )
                .unwrap();
                owners.push(id);
            }
            tx.commit().unwrap();
        }
        for owner in &owners {
            grant(&mut w, &sess, &caller, owner);
        }
        let svc = service(&mut w, DRAFT_STAFF_AUDIENCE);
        let pair = signed_in(&mut w.store, "caller@example.invalid");
        let token = delegated(&mut w, &pair, DRAFT_STAFF_AUDIENCE);
        assert_eq!(w.store.draft_linked_owners(&svc, PRODUCT, &token).unwrap().len(), 32);
        // The 33rd new link is refused: no row, no granted audit event.
        let extra = "ff".repeat(16);
        raw(&w.data)
            .execute(
                "INSERT INTO users (id, firm_id, email, display_name, active, is_admin, created_at) VALUES (?1, 'firm', 'extra@example.invalid', 'Extra', 1, 0, 0)",
                rusqlite::params![extra],
            )
            .unwrap();
        let before: i64 = raw(&w.data).query_row("SELECT COUNT(*) FROM draft_links", [], |r| r.get(0)).unwrap();
        let events_before: i64 =
            raw(&w.data).query_row("SELECT COUNT(*) FROM audit_events WHERE event = 'draft_link_granted'", [], |r| r.get(0)).unwrap();
        assert!(matches!(
            w.store.grant_draft_link(ActorProof::Browser { token: &sess.0, csrf: &sess.1 }, &caller, &extra),
            Err(AuthError::DraftLinkLimitReached)
        ));
        assert_eq!(raw(&w.data).query_row("SELECT COUNT(*) FROM draft_links", [], |r| r.get::<_, i64>(0)).unwrap(), before);
        assert_eq!(
            raw(&w.data).query_row("SELECT COUNT(*) FROM audit_events WHERE event = 'draft_link_granted'", [], |r| r.get::<_, i64>(0)).unwrap(),
            events_before
        );
        // Regranting an existing live link still works at the cap.
        grant(&mut w, &sess, &caller, &owners[0]);
        // After one revoke a new grant works again.
        w.store.revoke_draft_link(ActorProof::Browser { token: &sess.0, csrf: &sess.1 }, &caller, &owners[0]).unwrap();
        grant(&mut w, &sess, &caller, &extra);
        // A Sign link is unaffected by the Draft cap.
        w.store.grant_member_link(ActorProof::Browser { token: &sess.0, csrf: &sess.1 }, &caller, &extra).unwrap();
    }
}

mod members_http {
    use super::*;

    struct M {
        app: Router,
        svc: String,
        share_svc: String,
        admin: String,
        staff: String,
        staff_id: String,
        admin_id: String,
        _w: W,
    }

    fn members() -> M {
        let mut w = world();
        let staff_id = add_member(&mut w.store, "bob@example.invalid", false);
        let admin_id = user_id(&w, "ada@example.invalid");
        let admin = browser_session(&mut w.store, "ada@example.invalid");
        let staff = browser_session(&mut w.store, "bob@example.invalid");
        let svc = service(&mut w, LINCHPIN_APP_SESSION_AUDIENCE);
        let share_svc = service(&mut w, SHARE_AUDIENCE);
        let store = Store::open(&w.data, w.clock.clone()).unwrap();
        let transport: Arc<dyn MailTransport> = Arc::new(FakeSink::new());
        let browser =
            router::Browser::new(store, "https://auth.example.invalid".into(), "example.invalid".into(), transport).unwrap().with_admission(true);
        M { app: router::routes(browser), svc, share_svc, admin, staff, staff_id, admin_id, _w: w }
    }

    async fn api(m: &M, op: &str, bearer: Option<&str>, body: serde_json::Value) -> (StatusCode, serde_json::Value) {
        let (status, headers, text) = call(&m.app, post(&format!("/internal/v1/members/{op}"), bearer, "application/json", body.to_string())).await;
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        (status, serde_json::from_str(&text).unwrap_or(serde_json::Value::Null))
    }

    #[tokio::test]
    async fn admin_gets_2xx_and_the_wire_shape() {
        let m = members();
        let svc = Some(m.svc.as_str());
        let (status, body) = api(&m, "list", svc, serde_json::json!({"session_token": m.admin})).await;
        assert_eq!(status, StatusCode::OK);
        let list = body["members"].as_array().unwrap();
        assert_eq!(list.len(), 2);
        let mut keys: Vec<_> = list[0].as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(keys, ["active", "created_at", "display_name", "email", "id", "is_admin"]);

        let add = serde_json::json!({"session_token": m.admin, "email": "cy@example.invalid", "display_name": "Cy", "is_admin": false});
        let (status, body) = api(&m, "add", svc, add).await;
        assert_eq!(status, StatusCode::CREATED);
        assert!(body["id"].is_string());

        let (status, _) = api(&m, "set-admin", svc, serde_json::json!({"session_token": m.admin, "user_id": m.staff_id, "is_admin": true})).await;
        assert_eq!(status, StatusCode::NO_CONTENT);

        let (status, body) = api(&m, "recovery", svc, serde_json::json!({"session_token": m.admin, "user_id": m.staff_id})).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body["code"].is_string());
    }

    #[tokio::test]
    async fn a_staff_session_is_not_permitted() {
        let m = members();
        let svc = Some(m.svc.as_str());
        let s = &m.staff;
        for (op, body) in [
            ("list", serde_json::json!({"session_token": s})),
            ("add", serde_json::json!({"session_token": s, "email": "cy@example.invalid", "display_name": "Cy", "is_admin": false})),
            ("set-admin", serde_json::json!({"session_token": s, "user_id": m.staff_id, "is_admin": true})),
            ("recovery", serde_json::json!({"session_token": s, "user_id": m.admin_id})),
        ] {
            let (status, body) = api(&m, op, svc, body).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{op}");
            assert_eq!(body["error"], "not_permitted");
        }
    }

    #[tokio::test]
    async fn passkey_and_policy_operations_follow_the_same_admin_rule() {
        let m = members();
        let svc = Some(m.svc.as_str());
        let (status, body) = api(&m, "passkeys", svc, serde_json::json!({"session_token": m.admin, "user_id": m.staff_id})).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["passkeys"], serde_json::json!([]));
        let (status, body) = api(&m, "policy", svc, serde_json::json!({"session_token": m.admin})).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["strict_new_device"], false);
        let (status, _) = api(&m, "policy/set", svc, serde_json::json!({"session_token": m.admin, "enabled": false})).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (status, body) = api(&m, "passkeys/remove", svc, serde_json::json!({"session_token": m.admin, "passkey_id": "missing"})).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["error"], "not_found");

        for (op, body) in [
            ("passkeys", serde_json::json!({"session_token": m.staff, "user_id": m.admin_id})),
            ("policy", serde_json::json!({"session_token": m.staff})),
            ("policy/set", serde_json::json!({"session_token": m.staff, "enabled": true})),
        ] {
            let (status, body) = api(&m, op, svc, body).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{op}");
            assert_eq!(body["error"], "not_permitted");
        }
        let (status, _) = api(&m, "policy/set", svc, serde_json::json!({"session_token": m.admin, "enabled": true, "extra": 1})).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "unknown fields are rejected");
    }

    #[tokio::test]
    async fn a_missing_or_unbound_bearer_is_unauthorized() {
        let m = members();
        let body = || serde_json::json!({"session_token": m.admin});
        let (status, _) = api(&m, "list", None, body()).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let (status, _) = api(&m, "list", Some(&"0".repeat(64)), body()).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        // A credential bound to another audience is not enough.
        let (status, _) = api(&m, "list", Some(&m.share_svc), body()).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn demoting_the_last_administrator_is_a_conflict() {
        let m = members();
        let body = serde_json::json!({"session_token": m.admin, "user_id": m.admin_id, "is_admin": false});
        let (status, body) = api(&m, "set-admin", Some(&m.svc), body).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"], "last_active_admin");
    }

    #[tokio::test]
    async fn draft_links_use_their_own_table_and_require_acknowledgement() {
        let m = members();
        let svc = Some(m.svc.as_str());
        let grant = |product: Option<&str>, ack: Option<&str>| {
            let mut body = serde_json::json!({"session_token": m.admin, "caller_id": m.staff_id, "owner_id": m.admin_id});
            if let Some(p) = product {
                body["product"] = serde_json::json!(p);
            }
            if let Some(a) = ack {
                body["acknowledged"] = serde_json::json!(a);
            }
            body
        };
        // Draft grant without (or with a wrong) acknowledgement: 400, no row.
        for ack in [None, Some("yes")] {
            let (status, _) = api(&m, "links/grant", svc, grant(Some("draft"), ack)).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "draft grant ack={ack:?}");
        }
        let (status, body) = api(&m, "links", svc, serde_json::json!({"session_token": m.admin, "owner_id": m.admin_id, "product": "draft"})).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(&body["links"], &serde_json::json!([]));
        // Sign rejects any supplied acknowledgement, including explicit null.
        for product in [None, Some("sign")] {
            for ack in [serde_json::Value::Null, serde_json::json!("all_client_files")] {
                let mut body = grant(product, None);
                body["acknowledged"] = ack;
                for op in ["links/grant", "links/revoke"] {
                    let (status, _) = api(&m, op, svc, body.clone()).await;
                    assert_eq!(status, StatusCode::BAD_REQUEST, "{op} Sign product={product:?}");
                }
            }
        }
        let (status, sign) = api(&m, "links", svc, serde_json::json!({"session_token": m.admin, "owner_id": m.admin_id})).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(sign["links"], serde_json::json!([]), "refused Sign grants change nothing");
        // Proper Draft grant lands in draft_links only.
        let (status, _) = api(&m, "links/grant", svc, grant(Some("draft"), Some("all_client_files"))).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (_status, body) = api(&m, "links", svc, serde_json::json!({"session_token": m.admin, "owner_id": m.admin_id, "product": "draft"})).await;
        assert_eq!(body["links"].as_array().unwrap().len(), 1);
        let (_status, body) = api(&m, "links", svc, serde_json::json!({"session_token": m.admin, "owner_id": m.admin_id})).await;
        assert_eq!(&body["links"], &serde_json::json!([]), "Sign list untouched");
        // Revoke by product only removes from that table.
        let (status, _) = api(
            &m,
            "links/revoke",
            svc,
            serde_json::json!({"session_token": m.admin, "caller_id": m.staff_id, "owner_id": m.admin_id, "product": "draft"}),
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (_status, body) = api(&m, "links", svc, serde_json::json!({"session_token": m.admin, "owner_id": m.admin_id, "product": "draft"})).await;
        assert_eq!(body["links"], serde_json::json!([]));
        // Unknown product is 400 on grant, revoke and list.
        for op in ["links/grant", "links/revoke", "links"] {
            let body = if op == "links" {
                serde_json::json!({"session_token": m.admin, "owner_id": m.admin_id, "product": "bogus"})
            } else {
                grant(Some("bogus"), None)
            };
            let (status, _) = api(&m, op, svc, body).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{op} bogus product");
        }
    }

    #[tokio::test]
    async fn a_staff_session_cannot_manage_draft_links() {
        let m = members();
        let svc = Some(m.svc.as_str());
        let link = |session: &str| serde_json::json!({"session_token": session, "caller_id": m.staff_id, "owner_id": m.admin_id, "product": "draft"});
        let grant = |session: &str| {
            let mut body = link(session);
            body["acknowledged"] = "all_client_files".into();
            body
        };
        let rows = || -> (i64, i64) {
            raw(&m._w.data).query_row("SELECT count(*), count(revoked_at) FROM draft_links", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
        };
        let refused = |reply: (StatusCode, serde_json::Value)| {
            assert_eq!(reply.0, StatusCode::FORBIDDEN);
            assert_eq!(reply.1["error"], "not_permitted");
        };
        refused(api(&m, "links/grant", svc, grant(&m.staff)).await);
        assert_eq!(rows(), (0, 0));
        assert_eq!(api(&m, "links/grant", svc, grant(&m.admin)).await.0, StatusCode::NO_CONTENT);
        refused(api(&m, "links", svc, serde_json::json!({"session_token": m.staff, "owner_id": m.admin_id, "product": "draft"})).await);
        refused(api(&m, "links/revoke", svc, link(&m.staff)).await);
        assert_eq!(rows(), (1, 0));
    }

    #[tokio::test]
    async fn draft_link_limit_returns_its_own_conflict_code() {
        let m = members();
        let conn = raw(&m._w.data);
        // Synthetic inactive owners model turnover: retained live links still count.
        for i in 0..32 {
            let id = format!("{i:032x}");
            conn.execute(
                "INSERT INTO users (id, firm_id, email, display_name, active, is_admin, created_at) VALUES (?1, 'firm', ?2, 'Synthetic', 0, 0, 0)",
                rusqlite::params![id, format!("owner{i}@example.invalid")],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO draft_links (id, caller_id, owner_id, firm_id, created_by, created_at) VALUES (?1, ?2, ?1, 'firm', ?3, 0)",
                rusqlite::params![id, m.staff_id, m.admin_id],
            )
            .unwrap();
        }
        let (status, body) = api(
            &m,
            "links/grant",
            Some(&m.svc),
            serde_json::json!({
                "session_token": m.admin, "caller_id": m.staff_id, "owner_id": m.admin_id,
                "product": "draft", "acknowledged": "all_client_files",
            }),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body, serde_json::json!({"error": "draft_link_limit_reached"}));
        let links: i64 = conn.query_row("SELECT COUNT(*) FROM draft_links", [], |r| r.get(0)).unwrap();
        let events: i64 = conn.query_row("SELECT COUNT(*) FROM audit_events WHERE event = 'draft_link_granted'", [], |r| r.get(0)).unwrap();
        assert_eq!(links, 32, "refused grant inserts no row");
        assert_eq!(events, 0, "refused grant writes no event");
    }

    #[tokio::test]
    async fn browser_link_route_is_sign_only() {
        let mut w = world();
        let staff_id = add_member(&mut w.store, "bob@example.invalid", false);
        let admin_id = user_id(&w, "ada@example.invalid");
        let started = w.store.start_login("ada@example.invalid", IpAddr::V4(Ipv4Addr::new(10, 9, 1, 42))).unwrap();
        let s = w.store.verify_code(&started.transaction_id, &started.csrf_token, &started.code.unwrap()).unwrap();
        let store = Store::open(&w.data, w.clock.clone()).unwrap();
        let transport: Arc<dyn MailTransport> = Arc::new(FakeSink::new());
        let browser =
            router::Browser::new(store, "https://auth.example.invalid".into(), "example.invalid".into(), transport).unwrap().with_admission(true);
        let app = router::routes(browser);
        let form = |path: &str, extra: &str| {
            Request::builder()
                .method("POST")
                .uri(path)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header("origin", "https://auth.example.invalid")
                .header("x-csrf-token", s.csrf_token.as_str())
                .header(header::COOKIE, format!("__Host-auth-session={}", s.token))
                .body(Body::from(format!("caller={staff_id}&owner={admin_id}{extra}")))
                .unwrap()
        };
        for extra in ["&product=draft", "&product=", "&product=bogus", "&product=sign&product=sign"] {
            let (status, _, _) = call(&app, form("/admin/links/grant", extra)).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "browser grant {extra}");
        }
        let (status, _, body) = call(&app, form("/admin/links/grant", "&product=sign")).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(!body.contains("ALL"), "Sign grant response carries no Draft warning");
        let (status, _, _) = call(&app, form("/admin/links/grant", "")).await;
        assert_eq!(status, StatusCode::OK);
        let (status, _, _) = call(&app, form("/admin/links/revoke", "&product=draft")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        // The Sign link granted above is in member_links, never draft_links.
        let conn = raw(&w.data);
        let sign: i64 = conn.query_row("SELECT COUNT(*) FROM member_links WHERE revoked_at IS NULL", [], |r| r.get(0)).unwrap();
        let draft: i64 = conn.query_row("SELECT COUNT(*) FROM draft_links WHERE revoked_at IS NULL", [], |r| r.get(0)).unwrap();
        assert_eq!((sign, draft), (1, 0));
    }

    #[tokio::test]
    async fn draft_linked_owners_over_http() {
        let mut w = world();
        let bob = add_member(&mut w.store, "bob@example.invalid", false);
        let carol = add_member(&mut w.store, "carol@example.invalid", false);
        let started = w.store.start_login("ada@example.invalid", IpAddr::V4(Ipv4Addr::new(10, 9, 6, 1))).unwrap();
        let admin = w.store.verify_code(&started.transaction_id, &started.csrf_token, &started.code.unwrap()).unwrap();
        w.store.grant_draft_link(ActorProof::Browser { token: &admin.token, csrf: &admin.csrf_token }, &carol, &bob).unwrap();
        w.clock.advance(3601);
        let carol_pair = signed_in(&mut w.store, "carol@example.invalid");
        let token = delegated(&mut w, &carol_pair, DRAFT_STAFF_AUDIENCE);
        let svc = service(&mut w, DRAFT_STAFF_AUDIENCE);
        let sign_svc = service(&mut w, SIGN_STAFF_AUDIENCE);
        let body = serde_json::json!({"product_installation_id": PRODUCT, "subject_token": token});
        let build = |admission: bool| {
            let store = Store::open(&w.data, w.clock.clone()).unwrap();
            let transport: Arc<dyn MailTransport> = Arc::new(FakeSink::new());
            router::Browser::new(store, "https://auth.example.invalid".into(), "example.invalid".into(), transport).unwrap().with_admission(admission)
        };
        let app = router::routes(build(true));
        let (status, _, text) = call(&app, post("/internal/v1/draft/linked-owners", Some(&svc), "application/json", body.to_string())).await;
        assert_eq!(status, StatusCode::OK, "{text}");
        let parsed: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(parsed, serde_json::json!({"owners": [{"user_id": bob, "display_name": "Member"}]}));
        // No bearer, Sign credential, wrong installation: 401.
        let (status, _, _) = call(&app, post("/internal/v1/draft/linked-owners", None, "application/json", body.to_string())).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let (status, _, _) = call(&app, post("/internal/v1/draft/linked-owners", Some(&sign_svc), "application/json", body.to_string())).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let mut wrong = body.clone();
        wrong["product_installation_id"] = serde_json::json!("lps_00000000000000000000000000000002");
        let (status, _, _) = call(&app, post("/internal/v1/draft/linked-owners", Some(&svc), "application/json", wrong.to_string())).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        // Unknown body field: 4xx.
        let mut extra = body.clone();
        extra["surprise"] = serde_json::json!(1);
        let (status, _, _) = call(&app, post("/internal/v1/draft/linked-owners", Some(&svc), "application/json", extra.to_string())).await;
        assert!(status.is_client_error(), "{status}");
        // Admission disabled: unavailable reply.
        let off = router::routes(build(false));
        let (status, _, _) = call(&off, post("/internal/v1/draft/linked-owners", Some(&svc), "application/json", body.to_string())).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        // GET is refused.
        let get = Request::builder().method("GET").uri("/internal/v1/draft/linked-owners").body(Body::empty()).unwrap();
        let (status, _, _) = call(&app, get).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "GET is refused");
    }

    #[tokio::test]
    async fn unknown_json_fields_are_rejected() {
        let m = members();
        for (op, body) in [
            ("list", serde_json::json!({"session_token": m.admin, "extra": 1})),
            ("set-admin", serde_json::json!({"session_token": m.admin, "user_id": m.staff_id, "is_admin": true, "extra": 1})),
            ("add", serde_json::json!({"session_token": m.admin, "email": "cy@example.invalid", "display_name": "Cy", "is_admin": false, "x": 1})),
            ("recovery", serde_json::json!({"session_token": m.admin, "user_id": m.staff_id, "extra": 1})),
        ] {
            let (status, _) = api(&m, op, Some(&m.svc), body).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{op}");
        }
    }
}

/// The apps that draw their own pages: every active person can use one, and only an administrator can administer it.
mod served_apps {
    use super::*;

    const APPS: [(&str, &str); 2] = [("finance", FINANCE_STAFF_AUDIENCE), ("time", TIME_STAFF_AUDIENCE)];

    fn ask(w: &mut W, (app, audience): (&str, &str), svc: &str, token: &str, operation: &str) -> Decision {
        let mut request = req(token, &format!("{app}.{operation}"), Phase::Admission, &format!("{app}_installation"), PRODUCT, None);
        request.audience = audience.into();
        decide(w, svc, &request)
    }

    #[test]
    fn only_an_administrator_can_administer_an_app() {
        for app in APPS {
            administers(app);
        }
    }

    fn administers(app: (&str, &str)) {
        let mut w = world();
        let bob = add_member(&mut w.store, "bob@example.invalid", false);
        let svc = service(&mut w, app.1);
        let [ada_token, bob_token] = ["ada@example.invalid", "bob@example.invalid"].map(|email| {
            let session = signed_in(&mut w.store, email);
            delegated(&mut w, &session, app.1)
        });
        for operation in ["use", "administer"] {
            assert_eq!(ask(&mut w, app, &svc, &ada_token, operation).decision, "allow", "{operation}");
        }
        assert_eq!(ask(&mut w, app, &svc, &bob_token, "use").user_id, Some(bob.clone()));
        denied(&ask(&mut w, app, &svc, &bob_token, "administer"), DenyReason::NotPermitted);
        // The next check sees a new administrator, and one who is not an administrator any more.
        raw(&w.data).execute("UPDATE users SET is_admin = 1 - is_admin", []).unwrap();
        assert_eq!(ask(&mut w, app, &svc, &bob_token, "administer").decision, "allow");
        denied(&ask(&mut w, app, &svc, &ada_token, "administer"), DenyReason::NotPermitted);
        raw(&w.data).execute("UPDATE users SET active = 0 WHERE id = ?1", [&bob]).unwrap();
        denied(&ask(&mut w, app, &svc, &bob_token, "use"), DenyReason::AccountDisabled);
        // The target is always this installation.
        let mut other = req(&ada_token, &format!("{}.use", app.0), Phase::Admission, &format!("{}_installation", app.0), "another", None);
        other.audience = app.1.into();
        denied(&decide(&mut w, &svc, &other), DenyReason::InvalidTarget);
    }

    #[tokio::test]
    async fn only_the_service_of_the_app_gets_the_names_of_the_staff() {
        for (app, audience) in APPS {
            names(app, audience).await;
        }
    }

    async fn names(served: &str, audience: &str) {
        let mut w = world();
        let bob = add_member(&mut w.store, "bob@example.invalid", false);
        raw(&w.data).execute("UPDATE users SET active = 0 WHERE id = ?1", [&bob]).unwrap();
        let ada = user_id(&w, "ada@example.invalid");
        let (svc, draft_svc) = (service(&mut w, audience), service(&mut w, DRAFT_STAFF_AUDIENCE));
        let register_svc = service(&mut w, REGISTER_STAFF_AUDIENCE);
        let other_svc = service(&mut w, if served == "time" { FINANCE_STAFF_AUDIENCE } else { TIME_STAFF_AUDIENCE });
        let session = signed_in(&mut w.store, "ada@example.invalid");
        let staff_token = delegated(&mut w, &session, audience);
        let app = |admission| {
            let store = Store::open(&w.data, w.clock.clone()).unwrap();
            let transport: Arc<dyn MailTransport> = Arc::new(FakeSink::new());
            router::routes(
                router::Browser::new(store, "https://auth.example.invalid".into(), "example.invalid".into(), transport)
                    .unwrap()
                    .with_admission(admission),
            )
        };
        let (on, off) = (app(true), app(false));
        let ask = |bearer: Option<&str>, product: &str| {
            let body = serde_json::json!({"product_installation_id": product}).to_string();
            post(&format!("/internal/v1/{served}/people"), bearer, "application/json", body)
        };
        let (status, _, text) = call(&on, ask(Some(&svc), PRODUCT)).await;
        assert_eq!(status, StatusCode::OK, "{text}");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&text).unwrap(),
            serde_json::json!({"people": [
                {"user_id": ada, "display_name": "Ada", "active": true},
                {"user_id": bob, "display_name": "Member", "active": false},
            ]})
        );
        for (bearer, product) in [
            (None, PRODUCT),
            (Some(&draft_svc), PRODUCT),
            (Some(&other_svc), PRODUCT),
            (Some(&register_svc), PRODUCT),
            // The token of a person is not a service credential.
            (Some(&staff_token), PRODUCT),
            (Some(&svc), "lps_00000000000000000000000000000002"),
        ] {
            assert_eq!(call(&on, ask(bearer.map(String::as_str), product)).await.0, StatusCode::UNAUTHORIZED);
        }
        assert_eq!(call(&off, ask(Some(&svc), PRODUCT)).await.0, StatusCode::SERVICE_UNAVAILABLE);
    }
}

#[test]
fn register_matter_read_binds_staff_installation_and_exact_target() {
    let mut w = world();
    let bob = add_member(&mut w.store, "bob-register@example.invalid", false);
    let session = signed_in(&mut w.store, "bob-register@example.invalid");
    let token = delegated(&mut w, &session, REGISTER_STAFF_AUDIENCE);
    let svc = service(&mut w, REGISTER_STAFF_AUDIENCE);
    let company = "a".repeat(32);
    let matter = "01234567-89ab-cdef-0123-456789abcdef";
    let mut request = req(&token, "register.matter.read", Phase::Admission, "register_matter", &format!("{company}:{matter}"), None);
    request.audience = REGISTER_STAFF_AUDIENCE.into();
    for phase in [Phase::Admission, Phase::Disclosure] {
        request.phase = phase;
        let decision = decide(&mut w, &svc, &request);
        assert_eq!(decision.decision, "allow");
        assert_eq!(decision.user_id.as_deref(), Some(bob.as_str()));
        assert_eq!(decision.target.id, request.target.id);
    }
    request.phase = Phase::Effect;
    denied(&decide(&mut w, &svc, &request), DenyReason::InvalidTarget);
    request.phase = Phase::Admission;
    for bad in [
        "bad:01234567-89ab-cdef-0123-456789abcdef".to_owned(),
        format!("{company}:00000000-0000-0000-0000-000000000000"),
        format!("{company}:01234567-89AB-cdef-0123-456789abcdef"),
        format!("{company}:0123456789abcdef0123456789abcdef"),
    ] {
        request.target.id = bad;
        denied(&decide(&mut w, &svc, &request), DenyReason::InvalidTarget);
    }
    request.target.id = format!("{company}:{matter}");
    request.target.auth_user_id = Some(bob);
    denied(&decide(&mut w, &svc, &request), DenyReason::InvalidTarget);
    request.target.auth_user_id = None;
    request.target.kind = "draft_document".into();
    denied(&decide(&mut w, &svc, &request), DenyReason::InvalidTarget);
    request.target.kind = "register_matter".into();
    let other = delegated(&mut w, &session, SIGN_STAFF_AUDIENCE);
    request.subject_token = other;
    denied(&decide(&mut w, &svc, &request), DenyReason::WrongAudience);
    request.subject_token = token;
    raw(&w.data).execute("UPDATE sessions SET revoked = 1 WHERE id = ?1", [hex_sha(&session)]).unwrap();
    request.phase = Phase::Disclosure;
    denied(&decide(&mut w, &svc, &request), DenyReason::DeviceRevoked);
}
