//! The browser Share proxy against the real Auth delegate handler and store (F1).
//! The Share side asks Auth to admit each forwarded token, as Share does. All fixtures are synthetic.
use super::{HOST, ORIGIN, SHARE_ID, Stub, module_files};
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::connect_info::MockConnectInfo,
    http::{Request, StatusCode, header},
};
use linchpin_app::{
    router::{AppState, ShareState, routes},
    share::{ForwardError, Reply, ShareExchange, ShareForward, Upstream},
};
use linchpin_auth_client::{Result as AuthResult, Secret, map_status};
use linchpin_auth_server::{
    clock::ManualClock,
    mail::FakeSink,
    router,
    store::{
        Store,
        admission::{CheckOutcome, CheckRequest, DELEGATED_TTL, DenyReason, Phase, SHARE_STAFF_AUDIENCE, Target},
        challenge::Session,
        membership::ActorProof,
    },
};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::os::unix::fs::PermissionsExt;
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

const PRODUCT: &str = "lps_00000000000000000000000000000001";
const ADMIN: &str = "ada@example.invalid";
const START: i64 = 1_800_000_000;

/// The app's side of `/internal/v1/session/delegate`.
struct Delegate {
    auth: Router,
    service: String,
}

impl ShareExchange for Delegate {
    fn delegate(&self, session: Secret) -> AuthResult<Secret> {
        let body = serde_json::json!({ "session_token": session.expose(), "audience": SHARE_STAFF_AUDIENCE }).to_string();
        let request = Request::post("/internal/v1/session/delegate")
            .header(header::AUTHORIZATION, format!("Bearer {}", self.service))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body))
            .unwrap();
        tokio::runtime::Handle::current().block_on(async {
            let response = self.auth.clone().oneshot(request).await.unwrap();
            let status = response.status();
            let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
            if status != StatusCode::OK {
                return Err(map_status(status.as_u16(), &bytes));
            }
            let reply: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            Ok(Secret::from_string(reply["delegated_token"].as_str().unwrap().to_owned()))
        })
    }
}

/// Share's staff listener: it forwards a request only when Auth admits the token.
struct Share {
    store: Arc<Mutex<Store>>,
    service: String,
    tokens: Mutex<Vec<String>>,
}

impl Share {
    fn check(&self, token: &str) -> Option<DenyReason> {
        let request = CheckRequest {
            version: 1,
            request_id: "a".repeat(32),
            audience: SHARE_STAFF_AUDIENCE.into(),
            product_installation_id: PRODUCT.into(),
            operation: "share.own.publish".into(),
            phase: Phase::Admission,
            target: Target { kind: "share".into(), id: SHARE_ID.into(), auth_user_id: None },
            subject_token: token.into(),
        };
        match self.store.lock().unwrap().admission_check(&self.service, &request).unwrap() {
            CheckOutcome::Decided(d) => d.deny_reason,
            other => panic!("expected a decision, got {other:?}"),
        }
    }
}

impl ShareForward for Share {
    fn forward(&self, request: Upstream) -> Result<Reply, ForwardError> {
        self.tokens.lock().unwrap().push(request.bearer.clone());
        let status = if self.check(&request.bearer).is_none() { 200 } else { 401 };
        Ok(Reply { status, body: b"{}".to_vec() })
    }
}

struct World {
    app: Router,
    share: Arc<Share>,
    store: Arc<Mutex<Store>>,
    clock: Arc<ManualClock>,
    _dir: tempfile::TempDir,
}

/// Auth refuses a data directory below a group- or world-writable one, so this
/// takes the first base it accepts, as Auth's own tests do.
fn open_auth(clock: Arc<ManualClock>) -> (tempfile::TempDir, std::path::PathBuf, Store) {
    let bases = [Some(env!("CARGO_TARGET_TMPDIR").into()), std::env::var_os("XDG_RUNTIME_DIR"), std::env::var_os("HOME")];
    for base in bases.into_iter().flatten() {
        let Ok(dir) = tempfile::tempdir_in(base) else { continue };
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let data = dir.path().join("data");
        if let Ok(store) = Store::open(&data, clock.clone()) {
            return (dir, data, store);
        }
    }
    panic!("Auth accepts no test directory")
}

fn world() -> World {
    let clock = Arc::new(ManualClock::new(START));
    let (dir, data, mut auth) = open_auth(clock.clone());
    auth.bootstrap(ADMIN, "Ada").unwrap();
    auth.init_installation().unwrap();
    let service = auth.mint_service_credential(SHARE_STAFF_AUDIENCE, PRODUCT).unwrap().1.to_string();
    let browser = router::Browser::new(auth, "https://auth.example.invalid".into(), "example.invalid".into(), Arc::new(FakeSink::default()))
        .unwrap()
        .with_admission(true);
    // A second handle on the same database, for Share's checks and for account changes.
    let store = Arc::new(Mutex::new(Store::open(&data, clock.clone()).unwrap()));
    let share = Arc::new(Share { store: store.clone(), service: service.clone(), tokens: Mutex::default() });
    let state = AppState {
        bridge: Arc::new(Stub(true)),
        expected_hostname: Arc::from(HOST),
        plan: None,
        share: Some(Arc::new(ShareState {
            exchange: Arc::new(Delegate {
                // The listener gives each request its peer address.
                auth: router::routes(browser).layer(MockConnectInfo(SocketAddr::from(([127, 0, 0, 1], 4000)))),
                service,
            }),
            forward: share.clone(),
            public_origin: "https://share.firm.example".into(),
            files: Arc::new(module_files("js")),
        })),
        sign: None,
        licence: None,
        firm_settings: None,
        mail: None,
        firm_reviews: Arc::default(),
        credential_checks: Default::default(),
        deployment_id: None,
        auth_installation_id: "lpa_test".into(),
        sign_installation_id: None,
        members: None,
        share_management: None,
        assistant: None,
        capture: None,
        plugins: None,
        draft: None,
        convert: None,
        finance: None,
        time: None,
    };
    World { app: routes(state), share, store, clock, _dir: dir }
}

impl World {
    fn sign_in(&self, email: &str) -> Session {
        let mut store = self.store.lock().unwrap();
        let started = store.start_login(email, IpAddr::V4(Ipv4Addr::new(10, 9, 0, 1))).unwrap();
        store.verify_code(&started.transaction_id, &started.csrf_token, &started.code.unwrap()).unwrap()
    }

    async fn call(&self, session: &str, method: &str, path: &str, content_type: &str) -> StatusCode {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, HOST)
            .header(header::ORIGIN, ORIGIN)
            .header(header::CONTENT_TYPE, content_type)
            .header(header::COOKIE, format!("__Host-auth-session={session}"))
            .body(Body::from("{}"))
            .unwrap();
        self.app.clone().oneshot(request).await.unwrap().status()
    }

    /// The requests of one publication: create, the manifest and file parts, commit.
    async fn publish(&self, session: &str) -> [StatusCode; 4] {
        let share = format!("/app/share/api/shares/{SHARE_ID}");
        [
            self.call(session, "POST", "/app/share/api/shares", "application/json").await,
            self.call(session, "PUT", &format!("{share}/objects/0/parts/0"), "application/octet-stream").await,
            self.call(session, "PUT", &format!("{share}/objects/1/parts/0"), "application/octet-stream").await,
            self.call(session, "POST", &format!("{share}/commit"), "application/json").await,
        ]
    }

    async fn list(&self, session: &str) -> StatusCode {
        self.call(session, "GET", "/app/share/api/shares", "application/json").await
    }

    fn last_token(&self) -> String {
        self.share.tokens.lock().unwrap().last().unwrap().clone()
    }
}

const OK: [StatusCode; 4] = [StatusCode::OK; 4];

#[tokio::test]
async fn one_session_publishes_twenty_shares_in_five_minutes() {
    let w = world();
    let session = w.sign_in(ADMIN);
    for share in 1..=20 {
        // The page also reads the sender's list between publications.
        assert_eq!(w.list(&session.token).await, StatusCode::OK, "list before share {share}");
        assert_eq!(w.publish(&session.token).await, OK, "share {share}");
        w.clock.advance(10);
    }
}

#[tokio::test]
async fn sign_out_ends_the_next_request_and_the_issued_token() {
    let w = world();
    let session = w.sign_in(ADMIN);
    assert_eq!(w.publish(&session.token).await, OK);
    let issued = w.last_token();
    w.store.lock().unwrap().sign_out(&session.token, &session.csrf_token).unwrap();
    assert_eq!(w.list(&session.token).await, StatusCode::UNAUTHORIZED);
    assert_eq!(w.share.check(&issued), Some(DenyReason::DeviceRevoked));
}

#[tokio::test]
async fn disabling_a_user_ends_that_user_only() {
    let w = world();
    let admin = w.sign_in(ADMIN);
    let proof = ActorProof::Browser { token: &admin.token, csrf: &admin.csrf_token };
    let member = w.store.lock().unwrap().create_user(proof, "bo@example.invalid", "Bo", false).unwrap().id;
    let session = w.sign_in("bo@example.invalid");
    assert_eq!(w.publish(&session.token).await, OK);
    let issued = w.last_token();
    let proof = ActorProof::Browser { token: &admin.token, csrf: &admin.csrf_token };
    w.store.lock().unwrap().set_user_active(proof, &member, false).unwrap();
    assert_eq!(w.list(&session.token).await, StatusCode::UNAUTHORIZED);
    assert_eq!(w.share.check(&issued), Some(DenyReason::AccountDisabled));
    assert_eq!(w.list(&admin.token).await, StatusCode::OK);
}

#[tokio::test]
async fn two_sessions_at_once_keep_their_own_tokens() {
    let w = world();
    let (one, two) = (w.sign_in(ADMIN), w.sign_in(ADMIN));
    assert_eq!(w.list(&one.token).await, StatusCode::OK);
    let first = w.last_token();
    // The second session's traffic never ends a token of the first.
    for _ in 0..10 {
        assert_eq!(w.publish(&two.token).await, OK);
    }
    assert_eq!(w.share.check(&first), None);
    assert_eq!(tokio::join!(w.publish(&one.token), w.publish(&two.token)), (OK, OK));
    // Sign-out of one leaves the other.
    w.store.lock().unwrap().sign_out(&one.token, &one.csrf_token).unwrap();
    assert_eq!(w.share.check(&first), Some(DenyReason::DeviceRevoked));
    assert_eq!(w.list(&one.token).await, StatusCode::UNAUTHORIZED);
    assert_eq!(w.list(&two.token).await, StatusCode::OK);
}

#[tokio::test]
async fn a_token_expires_and_the_session_gets_a_new_one() {
    let w = world();
    let session = w.sign_in(ADMIN);
    assert_eq!(w.list(&session.token).await, StatusCode::OK);
    let old = w.last_token();
    w.clock.advance(DELEGATED_TTL);
    assert_eq!(w.share.check(&old), Some(DenyReason::Expired));
    assert_eq!(w.list(&session.token).await, StatusCode::OK);
    assert_ne!(w.last_token(), old);
    // An idle session gets no token.
    w.clock.advance(3600);
    assert_eq!(w.list(&session.token).await, StatusCode::UNAUTHORIZED);
}
