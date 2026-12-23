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

    async fn staged_ready(&self, write: bool) -> (String, Value) {
        self.flags.active.store(true, SeqCst);
        let (digest, approval) = self.stage(write, false).await;
        assert_eq!(self.approve(&digest, &approval).await, 204);
        assert_eq!(self.enable(&digest).await, 204);
        assert_eq!(self.grant(true).await, 204);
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
