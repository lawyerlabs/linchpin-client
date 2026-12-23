use axum::{
    Router,
    body::{Body, to_bytes},
    http::Request,
};
use linchpin_auth_client::admission::{Phase, PluginOperation};
use linchpin_plugins_service::{Boundary, Failure, Outcome, Service, routes};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
    },
};
use tower::ServiceExt;

const ADMIN: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const STAFF_TOKEN: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const OTHER_TOKEN: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
const STAFF: &str = "dddddddddddddddddddddddddddddddd";
const OTHER: &str = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
const PACKAGE: &str = "firm.canlii";
const MANAGE: &str = "/management/v1/packages";
const DISCOVER: &str = "/staff/v1/plugins";
const ACTION: &str = "/staff/v1/plugins/firm.canlii/actions/research_case";
const REQUEST: &str = r#"{"version":2,"operation":"canlii.research_case","inputs":{"database_id":"onsc","case_id":"synthetic-private-input"}}"#;
const APPROVALS: &str = include_str!("../../../../../linchpin/contracts/firm-apps/fixtures/external-plugins/approval-vectors.json");

#[derive(Default)]
struct Flags {
    active: AtomicBool,
    healthy: AtomicBool,
    calls: AtomicUsize,
    expire_during_call: AtomicBool,
}

struct Synthetic(Arc<Flags>);

impl Boundary for Synthetic {
    fn authenticate(&self, bearer: &str, operation: PluginOperation, _: Phase) -> Outcome<String> {
        let user = match (bearer, operation) {
            (ADMIN, PluginOperation::Manage | PluginOperation::Inspect) => "administrator",
            (STAFF_TOKEN, PluginOperation::List | PluginOperation::Run) => STAFF,
            (OTHER_TOKEN, PluginOperation::List | PluginOperation::Run) => OTHER,
            _ => return Err(Failure::Denied),
        };
        Ok(user.into())
    }

    fn require_active_module(&self) -> Outcome<()> {
        if self.0.active.load(SeqCst) { Ok(()) } else { Err(Failure::Inactive) }
    }

    fn destination(&self, package: &str) -> Option<&str> {
        (package == PACKAGE).then_some("https://canlii.internal.example/v1/action")
    }

    fn healthy(&self, _: &str) -> Outcome<()> {
        if self.0.healthy.load(SeqCst) { Ok(()) } else { Err(Failure::Unavailable) }
    }

    fn post(&self, _: &str, _: &[u8]) -> Outcome<(u16, Vec<u8>)> {
        self.0.calls.fetch_add(1, SeqCst);
        if self.0.expire_during_call.load(SeqCst) {
            self.0.active.store(false, SeqCst);
        }
        Ok((
            200,
            serde_json::to_vec(&json!({"version":2,"result":{
                "type":"card/v1","title":"Synthetic case","fields":[],
                "sections":[{"label":"Citation","items":[{"text":"<b>quoted text</b>","url":"https://unapproved.example/"}],"truncated":false}],
                "source":{"name":"CanLII","operation":"canlii.research_case","fetched_at":"2026-12-22T16:00:00Z"}
            }}))
            .unwrap(),
        ))
    }
}

struct Fixture {
    app: Router,
    flags: Arc<Flags>,
    db: PathBuf,
    _dir: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("plugins.sqlite");
        let flags = Arc::new(Flags::default());
        flags.healthy.store(true, SeqCst);
        let app = routes(Arc::new(Service::open(&db, Synthetic(flags.clone())).unwrap()));
        Self { app, flags, db, _dir: dir }
    }

    async fn call(&self, method: &str, path: &str, token: &str, data: &str, confirm: Option<&str>) -> (u16, Value) {
        let mut req =
            Request::builder().method(method).uri(path).header("authorization", format!("Bearer {token}")).header("content-type", "application/json");
        if let Some(token) = confirm {
            req = req.header("linchpin-plugin-confirmation", token);
        }
        let reply = self.app.clone().oneshot(req.body(Body::from(data.to_owned())).unwrap()).await.unwrap();
        let status = reply.status().as_u16();
        let data = to_bytes(reply.into_body(), 2 * 1024 * 1024).await.unwrap();
        (status, if data.is_empty() { Value::Null } else { serde_json::from_slice(&data).unwrap() })
    }

    async fn stage(&self, write: bool, whitespace: bool) -> (String, Value) {
        let fixtures: Value = serde_json::from_str(APPROVALS).unwrap();
        let raw = fixtures["manifests"]["existing_read"].as_str().unwrap();
        let mut manifest: Value = serde_json::from_str(raw).unwrap();
        let mut approval = fixtures["reference_approvals"]["existing_read"].clone();
        if write {
            manifest["actions"][0]["effect"] = json!("write");
            approval["grants"][0]["effect"] = json!("write");
        }
        let mut raw = if write { manifest.to_string() } else { raw.to_owned() };
        if whitespace {
            raw.push(' ');
        }
        let (status, uploaded) = self.call("POST", MANAGE, ADMIN, &raw, None).await;
        assert_eq!(status, 201, "{uploaded}");
        let digest = uploaded["digest"].as_str().unwrap().to_owned();
        approval["manifest_sha256"] = json!(digest);
        approval["backend"]["destination"] = json!(Synthetic(self.flags.clone()).destination(PACKAGE));
        (digest, approval)
    }

    async fn approve(&self, digest: &str, approval: &Value) -> u16 {
        self.call("PUT", &format!("{MANAGE}/{PACKAGE}/{digest}/approval"), ADMIN, &approval.to_string(), None).await.0
    }

    async fn enable(&self, digest: &str) -> u16 {
        self.call("POST", &format!("{MANAGE}/{PACKAGE}/{digest}/enable"), ADMIN, "", None).await.0
    }

    async fn grant(&self, allow: bool) -> u16 {
        self.call("PUT", &format!("{MANAGE}/{PACKAGE}/access/{STAFF}"), ADMIN, &json!({"allow":allow}).to_string(), None).await.0
    }

    async fn set_key(&self, token: &str, secret: &str, value: &str) -> (u16, Value) {
        self.call("PUT", &format!("{MANAGE}/{PACKAGE}/keys/{secret}"), token, &json!({"value": value}).to_string(), None).await
    }

    async fn key_status(&self) -> Value {
        self.call("GET", &format!("{MANAGE}/{PACKAGE}/keys"), ADMIN, "", None).await.1
    }

    async fn staged_ready(&self, write: bool) -> (String, Value) {
        self.flags.active.store(true, SeqCst);
        let (digest, approval) = self.stage(write, false).await;
        assert_eq!(self.approve(&digest, &approval).await, 204);
        assert_eq!(self.enable(&digest).await, 204);
        assert_eq!(self.grant(true).await, 204);
        assert_eq!(self.set_key(ADMIN, "api_key", "synthetic-key-value").await.0, 204);
        (digest, approval)
    }
}

#[tokio::test]
async fn checks_activation_and_staff_before_dispatch_and_again_before_disclosure() {
    let f = Fixture::new();
    assert_eq!(f.call("POST", MANAGE, ADMIN, "{}", None).await.0, 503);
    assert_eq!(f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await.0, 503);
    assert_eq!(f.flags.calls.load(SeqCst), 0);

    f.staged_ready(false).await;
    assert_eq!(f.call("GET", DISCOVER, OTHER_TOKEN, "", None).await.1, json!({"packages":[]}));
    let ungranted = f.call("POST", ACTION, OTHER_TOKEN, REQUEST, None).await;
    assert_eq!(ungranted.0, 403);
    assert_eq!(f.call("POST", &ACTION.replace(PACKAGE, "firm.missing"), OTHER_TOKEN, REQUEST, None).await, ungranted);
    assert_eq!(f.call("POST", ACTION, STAFF_TOKEN, &REQUEST.replace("case_id", "unknown"), None).await.0, 400);
    assert_eq!(f.flags.calls.load(SeqCst), 0);

    let (status, answer) = f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["result"]["source"]["name"], "CanLII");
    assert_eq!(answer["result"]["sections"][0]["items"][0], json!({"text":"<b>quoted text</b>"}));
    assert_eq!(f.grant(false).await, 204);
    assert_eq!(f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await.0, 403);
    assert_eq!(f.flags.calls.load(SeqCst), 1);

    assert_eq!(f.grant(true).await, 204);
    f.flags.expire_during_call.store(true, SeqCst);
    let (status, answer) = f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await;
    assert_eq!(status, 503);
    assert!(!answer.to_string().contains("Synthetic case"));
    assert_eq!(f.flags.calls.load(SeqCst), 2);
    assert_eq!(f.call("POST", &format!("{MANAGE}/{PACKAGE}/disable"), ADMIN, "", None).await.0, 204);

    let audit = f.call("GET", "/management/v1/audit", ADMIN, "", None).await.1;
    assert!(!audit.to_string().contains("synthetic-private-input"));
    assert!(!audit.to_string().contains("quoted text"));
    let keys = audit["events"][0].as_object().unwrap().keys().map(String::as_str).collect::<Vec<_>>();
    assert_eq!(keys, ["actor", "decision", "digest", "package", "time"]);
}

#[tokio::test]
async fn switches_only_to_exact_approved_healthy_versions_and_persists_state() {
    let f = Fixture::new();
    let (current, approval) = f.staged_ready(false).await;
    let (next, next_approval) = f.stage(false, true).await;
    assert_ne!(current, next);
    assert_eq!(f.approve(&next, &approval).await, 404);
    assert_eq!(f.enable(&next).await, 404);
    assert_eq!(f.approve(&next, &next_approval).await, 204);
    f.flags.healthy.store(false, SeqCst);
    assert_eq!(f.enable(&next).await, 503);
    assert_eq!(f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await.0, 200);

    f.flags.healthy.store(true, SeqCst);
    assert_eq!(f.enable(&next).await, 204);
    let reopened = routes(Arc::new(Service::open(&f.db, Synthetic(f.flags.clone())).unwrap()));
    let reply = reopened
        .oneshot(Request::builder().uri(DISCOVER).header("authorization", format!("Bearer {STAFF_TOKEN}")).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(to_bytes(reply.into_body(), 1024).await.unwrap(), br#"{"packages":["firm.canlii"]}"#[..]);
}

#[tokio::test]
async fn key_changes_are_module_gated_isolated_and_take_effect_on_next_call() {
    const KEY: &str = "synthetic-key-value";
    let f = Fixture::new();
    // No install yet: set is refused (inactive module first).
    assert_eq!(f.set_key(ADMIN, "api_key", KEY).await.0, 503);

    f.flags.active.store(true, SeqCst);
    let (digest, approval) = f.stage(false, false).await;
    assert_eq!(f.approve(&digest, &approval).await, 204);
    assert_eq!(f.enable(&digest).await, 204);
    assert_eq!(f.grant(true).await, 204);

    // Missing required key refuses dispatch before the backend.
    let (status, body) = f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await;
    assert_eq!((status, body["error"]["code"].as_str()), (503, Some("setup_required")));
    assert_eq!(f.flags.calls.load(SeqCst), 0);
    assert_eq!(f.key_status().await["keys"][0]["status"], "missing");

    // Undeclared secret and staff token cannot set keys; empty value is invalid.
    assert_eq!(f.set_key(ADMIN, "other_secret", KEY).await.0, 404);
    assert_eq!(f.set_key(STAFF_TOKEN, "api_key", KEY).await.0, 403);
    assert_eq!(f.set_key(ADMIN, "api_key", "").await.0, 400);

    let (status, body) = f.set_key(ADMIN, "api_key", KEY).await;
    assert_eq!(status, 204);
    assert!(!body.to_string().contains(KEY));
    assert_eq!(f.key_status().await["keys"][0]["status"], "configured");
    assert_eq!(f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await.0, 200);

    // Replacement and deletion take effect on the next call, no restart.
    assert_eq!(f.set_key(ADMIN, "api_key", "synthetic-key-replacement").await.0, 204);
    assert_eq!(f.call("DELETE", &format!("{MANAGE}/{PACKAGE}/keys/api_key"), ADMIN, "", None).await.0, 204);
    assert_eq!(f.key_status().await["keys"][0]["status"], "missing");
    let (status, body) = f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await;
    assert_eq!((status, body["error"]["code"].as_str()), (503, Some("setup_required")));

    // After expiry: set is refused, delete still works (management-only).
    assert_eq!(f.set_key(ADMIN, "api_key", KEY).await.0, 204);
    f.flags.active.store(false, SeqCst);
    assert_eq!(f.set_key(ADMIN, "api_key", KEY).await.0, 503);
    assert_eq!(f.call("DELETE", &format!("{MANAGE}/{PACKAGE}/keys/api_key"), STAFF_TOKEN, "", None).await.0, 403);
    assert_eq!(f.call("DELETE", &format!("{MANAGE}/{PACKAGE}/keys/api_key"), ADMIN, "", None).await.0, 204);

    // Key value never appears in audit or inventory output.
    let audit = f.call("GET", "/management/v1/audit", ADMIN, "", None).await.1;
    assert!(!audit.to_string().contains(KEY));
    assert!(!audit.to_string().contains("synthetic-key-replacement"));
    let inventory = f.call("GET", MANAGE, ADMIN, "", None).await.1;
    assert!(!inventory.to_string().contains(KEY));
}

#[tokio::test]
async fn canlii_key_mount_projects_atomically_and_is_isolated_to_canlii() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("plugins.sqlite");
    let mount = dir.path().join("canlii-mount");
    let flags = Arc::new(Flags::default());
    flags.healthy.store(true, SeqCst);
    let f = Fixture { app: routes(Arc::new(Service::open_with_mount(&db, Synthetic(flags.clone()), &mount).unwrap())), flags, db, _dir: dir };
    let mount_file = mount.join("canlii");
    // Simulated per-call reader: reads the mount file fresh, like CanLII's read_secret_file.
    let read_mount = || std::fs::read_to_string(&mount_file).ok();

    f.flags.active.store(true, SeqCst);
    let (digest, approval) = f.stage(false, false).await;
    assert_eq!(f.approve(&digest, &approval).await, 204);
    assert_eq!(f.enable(&digest).await, 204);
    assert_eq!(f.grant(true).await, 204);
    assert_eq!(read_mount(), None);

    assert_eq!(f.set_key(ADMIN, "api_key", "mount-fake-one").await.0, 204);
    assert_eq!(read_mount().as_deref(), Some("mount-fake-one"));
    // Rotation is visible on the next read; no restart.
    assert_eq!(f.set_key(ADMIN, "api_key", "mount-fake-two").await.0, 204);
    assert_eq!(read_mount().as_deref(), Some("mount-fake-two"));
    // Deletion removes the mount file; next read sees setup-required absence.
    assert_eq!(f.call("DELETE", &format!("{MANAGE}/{PACKAGE}/keys/api_key"), ADMIN, "", None).await.0, 204);
    assert_eq!(read_mount(), None);
    // A different package's key never creates a mount file.
    assert_eq!(f.set_key(ADMIN, "api_key", "mount-fake-three").await.0, 204);
    assert_eq!(read_mount().as_deref(), Some("mount-fake-three"));
    assert_eq!(f.call("DELETE", &format!("{MANAGE}/{PACKAGE}/keys/api_key"), ADMIN, "", None).await.0, 204);
    // Mount dir holds only the single CanLII file, never other secrets.
    assert!(std::fs::read_dir(&mount).unwrap().all(|e| e.unwrap().file_name() == "canlii"));
    let audit = f.call("GET", "/management/v1/audit", ADMIN, "", None).await.1;
    assert!(!audit.to_string().contains("mount-fake"));
}

struct AllowAll;
impl linchpin_canlii_plugin::AdmissionGate for AllowAll {
    fn check(&self, _agent: &str, _staff: &str) -> linchpin_canlii_plugin::Admission {
        linchpin_canlii_plugin::Admission::Allowed
    }
}

/// Fake upstream: counts every request, serves caseBrowse, stops on flag (no hang when idle).
struct FakeUpstream {
    base: String,
    seen: Arc<std::sync::Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    handle: std::thread::JoinHandle<()>,
}
fn fake_upstream() -> FakeUpstream {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let (seen2, stop2) = (seen.clone(), stop.clone());
    let handle = std::thread::spawn(move || {
        while !stop2.load(SeqCst) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    stream.set_nonblocking(false).ok();
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 4096];
                    if let Ok(n) = stream.read(&mut chunk) {
                        buf.extend_from_slice(&chunk[..n]);
                    }
                    seen2.lock().unwrap().push(String::from_utf8_lossy(&buf).lines().next().unwrap_or("").to_string());
                    let body = r#"{"url":"https://www.canlii.org/en/on/onsc/doc/2024/2024onsc1/2024onsc1.html","citation":"2024 ONSC 1 (CanLII)"}"#;
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    );
                }
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(20)),
            }
        }
    });
    FakeUpstream { base: format!("http://{addr}/v1"), seen, stop, handle }
}

struct CanliiBoundary {
    flags: Arc<Flags>,
    svc: Arc<linchpin_canlii_plugin::CanliiService<AllowAll>>,
}
impl Boundary for CanliiBoundary {
    fn authenticate(&self, bearer: &str, operation: PluginOperation, phase: Phase) -> Outcome<String> {
        Synthetic(self.flags.clone()).authenticate(bearer, operation, phase)
    }
    fn require_active_module(&self) -> Outcome<()> {
        Synthetic(self.flags.clone()).require_active_module()
    }
    fn destination(&self, package: &str) -> Option<&str> {
        (package == PACKAGE).then_some("https://canlii.internal.example/v1/action")
    }
    fn healthy(&self, package: &str) -> Outcome<()> {
        Synthetic(self.flags.clone()).healthy(package)
    }
    fn post(&self, _: &str, raw: &[u8]) -> Outcome<(u16, Vec<u8>)> {
        let (status, body) = self.svc.handle(raw, "agent", "staff");
        Ok((status, serde_json::to_vec(&body).unwrap()))
    }
}

/// Checks the status and keeps the body for the leak check.
fn keep(bodies: &mut Vec<String>, (status, body): (u16, Value), expected: u16) {
    assert_eq!(status, expected, "{body}");
    bodies.push(body.to_string());
}

#[tokio::test]
async fn joined_management_api_projection_canlii_reader_and_expiry() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("plugins.sqlite");
    let mount = dir.path().join("canlii-mount");
    let flags = Arc::new(Flags::default());
    flags.healthy.store(true, SeqCst);
    let upstream = fake_upstream();
    let svc = Arc::new(linchpin_canlii_plugin::CanliiService::with_secret_file(
        AllowAll,
        upstream.base.clone(),
        mount.join("canlii"),
        std::time::Duration::from_secs(5),
    ));
    let f = Fixture {
        app: routes(Arc::new(Service::open_with_mount(&db, CanliiBoundary { flags: flags.clone(), svc }, &mount).unwrap())),
        flags,
        db,
        _dir: dir,
    };
    let mut bodies: Vec<String> = Vec::new();
    f.flags.active.store(true, SeqCst);
    let (digest, approval) = f.stage(false, false).await;
    keep(&mut bodies, f.call("PUT", &format!("{MANAGE}/{PACKAGE}/{digest}/approval"), ADMIN, &approval.to_string(), None).await, 204);
    keep(&mut bodies, f.call("POST", &format!("{MANAGE}/{PACKAGE}/{digest}/enable"), ADMIN, "", None).await, 204);
    keep(&mut bodies, f.call("PUT", &format!("{MANAGE}/{PACKAGE}/access/{STAFF}"), ADMIN, &json!({"allow":true}).to_string(), None).await, 204);
    // No key: service gate returns setup_required, upstream untouched.
    let (status, body) = f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await;
    bodies.push(body.to_string());
    assert_eq!((status, body["error"]["code"].as_str()), (503, Some("setup_required")));
    assert_eq!(upstream.seen.lock().unwrap().len(), 0);

    keep(&mut bodies, f.set_key(ADMIN, "api_key", "joined-fake-one").await, 204);
    let (s, b) = f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await;
    assert_eq!(s, 200);
    bodies.push(b.to_string());
    keep(&mut bodies, f.set_key(ADMIN, "api_key", "joined-fake-two").await, 204);
    let (s, b) = f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await;
    assert_eq!(s, 200);
    bodies.push(b.to_string());
    keep(&mut bodies, f.call("DELETE", &format!("{MANAGE}/{PACKAGE}/keys/api_key"), ADMIN, "", None).await, 204);
    let (status, body) = f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await;
    bodies.push(body.to_string());
    assert_eq!((status, body["error"]["code"].as_str()), (503, Some("setup_required")));
    assert_eq!(upstream.seen.lock().unwrap().len(), 2);
    // Restore a key, then expire the module.
    keep(&mut bodies, f.set_key(ADMIN, "api_key", "joined-fake-three").await, 204);
    // An invalid value is refused by validation while the module is active.
    keep(&mut bodies, f.set_key(ADMIN, "api_key", "joined-fake-three with space").await, 400);
    f.flags.active.store(false, SeqCst);
    let (status, b) = f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await;
    assert_eq!(status, 503);
    bodies.push(b.to_string());
    keep(&mut bodies, f.set_key(ADMIN, "api_key", "joined-fake-three").await, 503);
    assert_eq!(f.key_status().await["keys"][0]["status"], "configured");
    keep(&mut bodies, f.call("DELETE", &format!("{MANAGE}/{PACKAGE}/keys/api_key"), STAFF_TOKEN, "", None).await, 403);
    keep(&mut bodies, f.call("DELETE", &format!("{MANAGE}/{PACKAGE}/keys/api_key"), ADMIN, "", None).await, 204);
    assert!(!mount.join("canlii").exists());
    bodies.push(f.call("GET", "/management/v1/audit", ADMIN, "", None).await.1.to_string());
    bodies.push(f.call("GET", MANAGE, ADMIN, "", None).await.1.to_string());
    bodies.push(f.key_status().await.to_string());
    upstream.stop.store(true, SeqCst);
    upstream.handle.join().unwrap();
    let seen = upstream.seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert!(seen[0].contains("api_key=joined-fake-one"), "{seen:?}");
    assert!(seen[1].contains("api_key=joined-fake-two"), "{seen:?}");
    for key in ["joined-fake-one", "joined-fake-two", "joined-fake-three"] {
        for body in &bodies {
            assert!(!body.contains(key), "key {key} leaked in {body}");
        }
        let raw = std::fs::read(&f.db).unwrap();
        assert!(!raw.windows(key.len()).any(|w| w == key.as_bytes()), "key {key} in sqlite file");
        if let Ok(wal) = std::fs::read(format!("{}-wal", f.db.display())) {
            assert!(!wal.windows(key.len()).any(|w| w == key.as_bytes()), "key {key} in sqlite -wal");
        }
    }
}

#[tokio::test]
async fn access_is_checked_before_key_presence_and_view_reports_setup_required() {
    let f = Fixture::new();
    f.flags.active.store(true, SeqCst);
    let (digest, approval) = f.stage(false, false).await;
    assert_eq!(f.approve(&digest, &approval).await, 204);
    assert_eq!(f.enable(&digest).await, 204);
    // No key, no grant: 403 (not setup_required) for run and confirm.
    let (status, body) = f.call("POST", ACTION, OTHER_TOKEN, REQUEST, None).await;
    assert_eq!((status, body["error"]["code"].as_str()), (403, Some("not_authorized")));
    let (status, body) = f.call("POST", &format!("{ACTION}/confirm"), OTHER_TOKEN, REQUEST, None).await;
    assert_eq!((status, body["error"]["code"].as_str()), (403, Some("not_authorized")));
    assert_eq!(f.flags.calls.load(SeqCst), 0);
    assert_eq!(f.grant(true).await, 204);
    let (status, body) = f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await;
    assert_eq!((status, body["error"]["code"].as_str()), (503, Some("setup_required")));
    let (status, body) = f.call("POST", &format!("{ACTION}/confirm"), STAFF_TOKEN, REQUEST, None).await;
    assert_eq!((status, body["error"]["code"].as_str()), (503, Some("setup_required")));
    assert_eq!(f.flags.calls.load(SeqCst), 0);
    let (status, body) = f.call("GET", &format!("{DISCOVER}/firm.canlii"), STAFF_TOKEN, "", None).await;
    assert_eq!(status, 200);
    assert_eq!(body["setup_required"], json!(true));
}

#[tokio::test]
async fn uninstall_without_any_key_returns_204_and_key_status_works_when_disabled() {
    let f = Fixture::new();
    f.flags.active.store(true, SeqCst);
    let (digest, approval) = f.stage(false, false).await;
    assert_eq!(f.approve(&digest, &approval).await, 204);
    assert_eq!(f.enable(&digest).await, 204);
    // Never saved a key: uninstall must not fail on the missing key folder.
    assert_eq!(f.call("POST", &format!("{MANAGE}/{PACKAGE}/uninstall"), ADMIN, "", None).await.0, 204);
    // Re-enable, then disable: key_status still works for a disabled install.
    let (digest, approval) = f.stage(false, false).await;
    assert_eq!(f.approve(&digest, &approval).await, 204);
    assert_eq!(f.enable(&digest).await, 204);
    assert_eq!(f.call("POST", &format!("{MANAGE}/{PACKAGE}/disable"), ADMIN, "", None).await.0, 204);
    assert_eq!(f.key_status().await["keys"][0]["status"], "missing");
    assert_eq!(f.set_key(ADMIN, "api_key", "synthetic-key-value").await.0, 204);
    assert_eq!(f.key_status().await["keys"][0]["status"], "configured");
}

#[tokio::test]
async fn project_existing_removes_stale_mount_when_main_key_absent() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("plugins.sqlite");
    let mount = dir.path().join("canlii-mount");
    std::fs::create_dir_all(&mount).unwrap();
    std::fs::write(mount.join("canlii"), "stale-fake").unwrap();
    let flags = Arc::new(Flags::default());
    let _svc = Service::open_with_mount(&db, Synthetic(flags), &mount).unwrap();
    assert!(!mount.join("canlii").exists());
}

#[tokio::test]
async fn key_change_audit_records_request_before_completion() {
    let f = Fixture::new();
    f.staged_ready(false).await;
    assert_eq!(f.call("DELETE", &format!("{MANAGE}/{PACKAGE}/keys/api_key"), ADMIN, "", None).await.0, 204);
    let audit = f.call("GET", "/management/v1/audit", ADMIN, "", None).await.1;
    let decisions: Vec<&str> = audit["events"].as_array().unwrap().iter().map(|e| e["decision"].as_str().unwrap()).collect();
    let req = decisions.iter().position(|d| *d == "key_delete_requested").unwrap();
    let done = decisions.iter().position(|d| *d == "key_deleted").unwrap();
    assert!(req > done, "{decisions:?}"); // audit_list is newest-first
    assert!(decisions.iter().position(|d| *d == "key_set_requested").unwrap() > decisions.iter().position(|d| *d == "key_set").unwrap());
}

#[tokio::test]
async fn writes_need_fresh_single_use_confirmation_for_exact_values() {
    let f = Fixture::new();
    f.staged_ready(true).await;
    assert_eq!(f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await.0, 409);
    let confirm_path = format!("{ACTION}/confirm");
    let (status, body) = f.call("POST", &confirm_path, STAFF_TOKEN, REQUEST, None).await;
    assert_eq!(status, 200, "{body}");
    let token = body["confirmation"].as_str().unwrap();
    assert_eq!(f.call("POST", ACTION, STAFF_TOKEN, &REQUEST.replace("onsc", "onca"), Some(token)).await.0, 409);
    assert_eq!(f.flags.calls.load(SeqCst), 0);
    let (first, second) =
        tokio::join!(f.call("POST", ACTION, STAFF_TOKEN, REQUEST, Some(token)), f.call("POST", ACTION, STAFF_TOKEN, REQUEST, Some(token)),);
    let mut statuses = [first.0, second.0];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 409]);
    assert_eq!(f.flags.calls.load(SeqCst), 1);
}

fn block_key_audit(db: &PathBuf) {
    rusqlite::Connection::open(db)
        .unwrap()
        .execute_batch("CREATE TRIGGER block_audit BEFORE INSERT ON audit_events WHEN NEW.decision LIKE 'key%' BEGIN SELECT RAISE(ABORT,'x'); END")
        .unwrap();
}
fn key_files(db: &std::path::Path) -> Vec<(PathBuf, Vec<u8>)> {
    let dir = db.parent().unwrap().join("plugin-keys");
    std::fs::read_dir(&dir).map(|e| e.filter_map(Result::ok).map(|e| (e.path(), std::fs::read(e.path()).unwrap())).collect()).unwrap_or_default()
}

#[tokio::test]
async fn forced_audit_failure_blocks_key_changes_without_writing() {
    // No key saved.
    let f = Fixture::new();
    f.flags.active.store(true, SeqCst);
    let (digest, approval) = f.stage(false, false).await;
    assert_eq!(f.approve(&digest, &approval).await, 204);
    assert_eq!(f.enable(&digest).await, 204);
    assert_eq!(f.grant(true).await, 204);
    block_key_audit(&f.db);
    assert_eq!(f.set_key(ADMIN, "api_key", "audit-fake-one").await.0, 503);
    assert!(key_files(&f.db).is_empty());
    // With a key saved first (separate fixture, trigger added after).
    let f = Fixture::new();
    f.staged_ready(false).await;
    let before = key_files(&f.db);
    assert_eq!(before.len(), 1);
    block_key_audit(&f.db);
    assert_eq!(f.set_key(ADMIN, "api_key", "audit-fake-two").await.0, 503);
    assert_eq!(f.call("DELETE", &format!("{MANAGE}/{PACKAGE}/keys/api_key"), ADMIN, "", None).await.0, 503);
    assert_eq!(key_files(&f.db), before);
}

#[tokio::test]
async fn disable_and_uninstall_work_after_expiry() {
    let f = Fixture::new();
    f.staged_ready(false).await;
    f.flags.active.store(false, SeqCst);
    assert_eq!(f.call("POST", &format!("{MANAGE}/{PACKAGE}/disable"), ADMIN, "", None).await.0, 204);
    assert_eq!(key_files(&f.db).len(), 1);
    assert_eq!(f.call("POST", &format!("{MANAGE}/{PACKAGE}/uninstall"), ADMIN, "", None).await.0, 204);
    assert!(key_files(&f.db).is_empty());
}

#[tokio::test]
async fn enable_with_inactive_module_returns_503_and_stays_not_ready() {
    let f = Fixture::new();
    f.flags.active.store(true, SeqCst);
    let (digest, approval) = f.stage(false, false).await;
    assert_eq!(f.approve(&digest, &approval).await, 204);
    f.flags.active.store(false, SeqCst);
    assert_eq!(f.enable(&digest).await, 503);
    let inventory = f.call("GET", MANAGE, ADMIN, "", None).await.1;
    assert_eq!(inventory["packages"][0]["state"], "approved");
}

#[cfg(unix)]
#[tokio::test]
async fn failed_uninstall_key_deletion_is_retryable() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    f.staged_ready(false).await;
    let dir = f.db.parent().unwrap().join("plugin-keys");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    assert_eq!(f.call("POST", &format!("{MANAGE}/{PACKAGE}/uninstall"), ADMIN, "", None).await.0, 503);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(f.call("POST", &format!("{MANAGE}/{PACKAGE}/uninstall"), ADMIN, "", None).await.0, 204);
    assert!(key_files(&f.db).is_empty());
}

#[cfg(unix)]
#[tokio::test]
async fn failed_mounted_copy_deletion_is_retryable() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("plugins.sqlite");
    let mount = dir.path().join("canlii-mount");
    let flags = Arc::new(Flags::default());
    flags.healthy.store(true, SeqCst);
    let f = Fixture { app: routes(Arc::new(Service::open_with_mount(&db, Synthetic(flags.clone()), &mount).unwrap())), flags, db, _dir: dir };
    f.staged_ready(false).await;
    assert!(mount.join("canlii").is_file());
    std::fs::set_permissions(&mount, std::fs::Permissions::from_mode(0o500)).unwrap();
    assert_eq!(f.call("DELETE", &format!("{MANAGE}/{PACKAGE}/keys/api_key"), ADMIN, "", None).await.0, 503);
    std::fs::set_permissions(&mount, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(f.call("DELETE", &format!("{MANAGE}/{PACKAGE}/keys/api_key"), ADMIN, "", None).await.0, 204);
    assert!(!mount.join("canlii").exists());
}

// --- Container test (ignored: needs Docker + linchpin-canlii:local) ---
struct ContainerGuard(Vec<String>);
impl Drop for ContainerGuard {
    fn drop(&mut self) {
        for id in &self.0 {
            let _ = std::process::Command::new("docker").args(["rm", "-f", id]).output();
        }
    }
}
fn docker(args: &[&str]) -> std::process::Output {
    std::process::Command::new("docker").args(args).output().expect("docker")
}
fn docker_ok(args: &[&str]) -> String {
    let out = docker(args);
    assert!(out.status.success(), "docker {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}
fn container_call(id: &str, token: &str) -> String {
    // Same request shape as probe_canlii_container.sh: POST /v2/action via perl in-container.
    let script = "my ($body)=@ARGV; my $s=IO::Socket::INET->new(PeerAddr=>\"127.0.0.1:8443\",Proto=>\"tcp\",Timeout=>5) or exit 1; print $s \"POST /v2/action HTTP/1.1\\r\\nHost: x\\r\\nAuthorization: Bearer $TOKEN\\r\\nContent-Type: application/json\\r\\nContent-Length: \".length($body).\"\\r\\nConnection: close\\r\\n\\r\\n$body\"; my $r=do{local $/;<$s>}; print $r=~/\"code\":\"(\\w+)\"/?$1:\"no-code\";";
    let script = script.replace("$TOKEN", token);
    docker_ok(&[
        "exec",
        id,
        "perl",
        "-MIO::Socket::INET",
        "-e",
        &script,
        r#"{"version":2,"operation":"canlii.research_statute","inputs":{"database_id":"ons","statute_id":"fixture"}}"#,
    ])
}
fn wait_listening(id: &str) {
    for _ in 0..20 {
        if docker(&[
            "exec",
            id,
            "perl",
            "-MIO::Socket::INET",
            "-e",
            "exit(!IO::Socket::INET->new(PeerAddr=>\"127.0.0.1:8443\",Proto=>\"tcp\",Timeout=>1))",
        ])
        .status
        .success()
        {
            return;
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    let out = docker(&["logs", id]);
    panic!("container {id} never listened; logs: {} {}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
}
fn run_container(keydir: &std::path::Path, tokdir: &std::path::Path, user: Option<String>, mount_key: bool) -> String {
    let mut args: Vec<String> = vec![
        "run".into(),
        "-d".into(),
        "--pull=never".into(),
        "--network".into(),
        "none".into(),
        "--read-only".into(),
        "--cap-drop".into(),
        "ALL".into(),
        "--security-opt".into(),
        "no-new-privileges".into(),
    ];
    if let Some(u) = user {
        args.push("--user".into());
        args.push(u);
    }
    if mount_key {
        args.push("--mount".into());
        args.push(format!("type=bind,src={},dst=/run/plugin-keys,readonly", keydir.display()));
    }
    args.push("--mount".into());
    args.push(format!("type=bind,src={},dst=/run/plugin-token,readonly", tokdir.display()));
    args.push("-e".into());
    args.push("CANLII_LISTEN=127.0.0.1:8443".into());
    args.push("-e".into());
    args.push("CANLII_API_KEY_FILE=/run/plugin-keys/canlii".into());
    args.push("-e".into());
    args.push("CANLII_BACKEND_TOKEN_FILE=/run/plugin-token/token".into());
    args.push("linchpin-canlii:local".into());
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    docker_ok(&refs)
}
fn host_digest(path: &std::path::Path) -> String {
    let out = std::process::Command::new("sha256sum").arg(path).output().unwrap();
    String::from_utf8_lossy(&out.stdout).split_whitespace().next().unwrap().to_owned()
}

#[tokio::test]
#[ignore = "needs Docker and the linchpin-canlii:local image"]
async fn canlii_container_reads_service_written_key() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("plugins.sqlite");
    let keydir = dir.path().join("canlii-keys");
    let tokdir = dir.path().join("canlii-token");
    std::fs::create_dir_all(&keydir).unwrap();
    std::fs::create_dir_all(&tokdir).unwrap();
    std::fs::set_permissions(&keydir, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::set_permissions(&tokdir, std::fs::Permissions::from_mode(0o755)).unwrap();
    let token = "synthetic-bearer-0123456789abcdef0123456789";
    std::fs::write(tokdir.join("token"), token).unwrap();
    std::fs::set_permissions(tokdir.join("token"), std::fs::Permissions::from_mode(0o644)).unwrap();
    let flags = Arc::new(Flags::default());
    flags.healthy.store(true, SeqCst);
    let f = Fixture { app: routes(Arc::new(Service::open_with_mount(&db, Synthetic(flags.clone()), &keydir).unwrap())), flags, db, _dir: dir };
    f.flags.active.store(true, SeqCst);
    let (digest, approval) = f.stage(false, false).await;
    assert_eq!(f.approve(&digest, &approval).await, 204);
    assert_eq!(f.enable(&digest).await, 204);
    assert_eq!(f.grant(true).await, 204);
    let uid = libc_uid();
    let mut guard = ContainerGuard(vec![]);
    let id = run_container(&keydir, &tokdir, Some(format!("{uid}:{uid}")), true);
    guard.0.push(id.clone());
    wait_listening(&id);
    assert_eq!(container_call(&id, token), "setup_required");
    assert_eq!(f.set_key(ADMIN, "api_key", "container-fake-one").await.0, 204);
    assert_eq!(container_call(&id, token), "unavailable");
    let inside1 = docker_ok(&["exec", &id, "sha256sum", "/run/plugin-keys/canlii"]);
    assert_eq!(inside1.split_whitespace().next().unwrap(), host_digest(&keydir.join("canlii")));
    assert_eq!(f.set_key(ADMIN, "api_key", "container-fake-two").await.0, 204);
    assert_eq!(container_call(&id, token), "unavailable");
    let inside2 = docker_ok(&["exec", &id, "sha256sum", "/run/plugin-keys/canlii"]);
    assert_ne!(inside1, inside2);
    assert_eq!(inside2.split_whitespace().next().unwrap(), host_digest(&keydir.join("canlii")));
    assert_eq!(f.call("DELETE", &format!("{MANAGE}/{PACKAGE}/keys/api_key"), ADMIN, "", None).await.0, 204);
    assert_eq!(container_call(&id, token), "setup_required");
    // Default image user (10001) cannot read the owner-only key: setup_required while set.
    assert_eq!(f.set_key(ADMIN, "api_key", "container-fake-one").await.0, 204);
    let id2 = run_container(&keydir, &tokdir, None, true);
    guard.0.push(id2.clone());
    wait_listening(&id2);
    assert_eq!(container_call(&id2, token), "setup_required");
    // Peer without the key mount sees no key file.
    let peer = run_container(&keydir, &tokdir, Some(format!("{uid}:{uid}")), false);
    guard.0.push(peer.clone());
    wait_listening(&peer);
    assert!(!docker(&["exec", &peer, "sh", "-c", "test -e /run/plugin-keys/canlii"]).status.success());
    for cid in &guard.0 {
        let out = docker(&["logs", cid]);
        let logs = String::from_utf8_lossy(&out.stdout).into_owned();
        let logs2 = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(!logs.contains("container-fake") && !logs2.contains("container-fake"), "key in logs");
    }
}
fn libc_uid() -> u32 {
    String::from_utf8_lossy(&std::process::Command::new("id").arg("-u").output().unwrap().stdout).trim().parse().unwrap()
}
