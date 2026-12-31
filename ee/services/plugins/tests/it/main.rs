mod assistant;
mod backend_tls;
mod draft;
mod receipt;

use axum::{
    Router,
    body::{Body, to_bytes},
    http::Request,
};
use linchpin_auth_client::{
    admission::{Phase, PluginOperation},
    entitlement::ModuleId,
};
use linchpin_plugin_contract::app::AppPlugin;
use linchpin_plugins_service::{AppState, Boundary, Failure, KeyMount, Outcome, Service, routes};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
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

const HOSTED_LEGALX: &str = "https://plugins.linchpinpractice.com/legalx/v2/action";
const MOVED: &str = "https://moved.internal.example/v1/action";

#[derive(Default)]
struct Flags {
    active: AtomicBool,
    healthy: AtomicBool,
    calls: AtomicUsize,
    /// The bytes that the plugin got.
    sent: Mutex<Vec<Vec<u8>>>,
    expire_during_call: AtomicBool,
    /// Module checks that still succeed before the module expires (0 = no limit).
    module_checks_left: AtomicUsize,
    /// Manage checks that still succeed before the administrator is revoked (0 = no limit).
    manage_checks_left: AtomicUsize,
    manage_revoked: AtomicBool,
    /// The operator configured another destination.
    moved: AtomicBool,
    /// Draft receipt: 0 missing, 1 current, 2 expired, 3 unverifiable.
    draft_receipt_mode: AtomicUsize,
    /// The app under test is Finance, not Draft.
    finance: AtomicBool,
    /// The app is configured, and its package is not on the server.
    package_absent: AtomicBool,
    packaged_draft: AtomicBool,
    /// Shipped draft manifest (raw, signature) injected by tests.
    draft_shipped: Mutex<Option<(Vec<u8>, [u8; 64])>>,
    assistant_shipped: Mutex<Option<(Vec<u8>, [u8; 64])>>,
    assistant_configured: AtomicBool,
    assistant_licensed: AtomicBool,
    draft_credential: Mutex<[u8; 32]>,
    draft_available: AtomicBool,
    /// A change that occurs at the last sign-in check, after the service read the data.
    before_disclosure: Mutex<Option<BeforeDisclosure>>,
}

type BeforeDisclosure = Box<dyn FnOnce(&Flags) -> Outcome<()> + Send>;

struct Synthetic(Arc<Flags>);

impl Boundary for Synthetic {
    fn authenticate(&self, bearer: &str, operation: PluginOperation, phase: Phase) -> Outcome<String> {
        if matches!(phase, Phase::Disclosure)
            && let Some(change) = self.0.before_disclosure.lock().unwrap().take()
        {
            change(&self.0)?;
        }
        if matches!(operation, PluginOperation::Manage) {
            if self.0.manage_revoked.load(SeqCst) {
                return Err(Failure::Denied);
            }
            if self.0.manage_checks_left.load(SeqCst) > 0 && self.0.manage_checks_left.fetch_sub(1, SeqCst) == 1 {
                self.0.manage_revoked.store(true, SeqCst);
            }
        }
        let user = match (bearer, operation) {
            (ADMIN, PluginOperation::Manage | PluginOperation::Inspect) => "administrator",
            (STAFF_TOKEN, PluginOperation::List | PluginOperation::Run) => STAFF,
            (OTHER_TOKEN, PluginOperation::List | PluginOperation::Run) => OTHER,
            _ => return Err(Failure::Denied),
        };
        Ok(user.into())
    }

    fn install_receipt(&self, module: ModuleId, _: &str) -> Outcome<()> {
        if matches!(module, ModuleId::Draft | ModuleId::Finance) && self.0.draft_available.load(SeqCst) { Ok(()) } else { Err(Failure::Unavailable) }
    }
    fn require_active_module(&self, module: ModuleId) -> Outcome<()> {
        if module == ModuleId::Chat {
            return if self.0.assistant_licensed.load(SeqCst) { Ok(()) } else { Err(Failure::NotActivated) };
        }
        if matches!(module, ModuleId::Draft | ModuleId::Finance) {
            return match self.0.draft_receipt_mode.load(SeqCst) {
                1 => Ok(()),
                2 => Err(Failure::Inactive),
                0 => Err(Failure::NotActivated),
                _ => Err(Failure::Unavailable),
            };
        }
        if !self.0.active.load(SeqCst) {
            return Err(Failure::Inactive);
        }
        if self.0.module_checks_left.load(SeqCst) > 0 && self.0.module_checks_left.fetch_sub(1, SeqCst) == 1 {
            self.0.active.store(false, SeqCst);
        }
        Ok(())
    }

    fn destination(&self, package: &str) -> Option<&str> {
        match package {
            PACKAGE if self.0.moved.load(SeqCst) => Some(MOVED),
            PACKAGE => Some("https://canlii.internal.example/v1/action"),
            "firm.legalx" if self.0.moved.load(SeqCst) => Some(HOSTED_LEGALX),
            "firm.legalx" => Some("https://legalx-proxy:8443/v2/action"),
            "firm.other" => Some("https://other.internal.example/v1/action"),
            _ => None,
        }
    }

    fn healthy(&self, _: &str) -> Outcome<()> {
        if self.0.healthy.load(SeqCst) { Ok(()) } else { Err(Failure::Unavailable) }
    }

    fn packaged_draft(&self) -> bool {
        self.0.packaged_draft.load(SeqCst)
    }

    fn app(&self, app: AppPlugin) -> Option<AppState> {
        use linchpin_plugins_service::receipt::ReceiptState;
        if app == AppPlugin::Assistant {
            return self.0.assistant_configured.load(SeqCst).then(|| AppState {
                shipped: self.0.assistant_shipped.lock().unwrap().clone(),
                available: true,
                receipt: if self.0.assistant_licensed.load(SeqCst) { ReceiptState::Current } else { ReceiptState::Missing },
                expires_at: None,
                credential: None,
            });
        }
        let under_test = if self.0.finance.load(SeqCst) { AppPlugin::Finance } else { AppPlugin::Draft };
        let shipped = self.0.draft_shipped.lock().unwrap().clone().filter(|_| app == under_test)?;
        let receipt = match self.0.draft_receipt_mode.load(SeqCst) {
            1 => ReceiptState::Current,
            2 => ReceiptState::Expired,
            0 => ReceiptState::Missing,
            _ => ReceiptState::Unverifiable,
        };
        Some(AppState {
            shipped: (!self.0.package_absent.load(SeqCst)).then_some(shipped),
            available: self.0.draft_available.load(SeqCst),
            receipt,
            // 2027-02-01T00:00:00Z: the receipt is valid until the end of January.
            expires_at: matches!(receipt, ReceiptState::Current | ReceiptState::Expired).then_some(1_801_440_000),
            credential: Some(*self.0.draft_credential.lock().unwrap()),
        })
    }

    fn post_legalx(&self, key: &linchpin_auth_client::Secret, raw: &[u8]) -> Outcome<(u16, Vec<u8>)> {
        self.0.calls.fetch_add(1, SeqCst);
        let request: Value = serde_json::from_slice(raw).unwrap();
        assert_eq!(request["operation"], "legalx.search_cases");
        assert!(!request.to_string().contains(key.expose()));
        if key.expose() == format!("lxf_{}", "a".repeat(43)) {
            return Ok((401, key.expose().as_bytes().to_vec()));
        }
        assert!(key.expose() == format!("lxf_{}", "b".repeat(43)));
        Ok((
            200,
            serde_json::to_vec(&json!({"version":2,"result":{
                "type":"card/v1","title":"Synthetic case","fields":[],"sections":[],
                "source":{"name":"LegalX","operation":"legalx.search_cases","fetched_at":"2026-12-22T16:00:00Z"}
            }}))
            .unwrap(),
        ))
    }

    fn post(&self, _: &str, raw: &[u8]) -> Outcome<(u16, Vec<u8>)> {
        self.0.calls.fetch_add(1, SeqCst);
        self.0.sent.lock().unwrap().push(raw.to_vec());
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
        if let Some((view, _)) = path.split_once("/actions/") {
            req = req.header("linchpin-plugin-revision", self.revision(view, token).await);
        }
        let reply = self.app.clone().oneshot(req.body(Body::from(data.to_owned())).unwrap()).await.unwrap();
        let status = reply.status().as_u16();
        let data = to_bytes(reply.into_body(), 2 * 1024 * 1024).await.unwrap();
        (status, if data.is_empty() { Value::Null } else { serde_json::from_slice(&data).unwrap() })
    }

    /// The revision that a staff member sees now, or one that matches nothing.
    async fn revision(&self, view: &str, token: &str) -> String {
        let request = Request::builder().uri(view).header("authorization", format!("Bearer {token}")).body(Body::empty()).unwrap();
        let reply = self.app.clone().oneshot(request).await.unwrap();
        let data = to_bytes(reply.into_body(), 2 * 1024 * 1024).await.unwrap();
        serde_json::from_slice::<Value>(&data).unwrap()["revision"].as_str().unwrap_or("none").to_owned()
    }

    /// Installs a second package with the same secret name and its own destination.
    async fn install_other(&self) {
        let fixtures: Value = serde_json::from_str(APPROVALS).unwrap();
        let mut manifest: Value = serde_json::from_str(fixtures["manifests"]["existing_read"].as_str().unwrap()).unwrap();
        manifest["id"] = json!("firm.other");
        let mut approval = fixtures["reference_approvals"]["existing_read"].clone();
        approval["package_id"] = json!("firm.other");
        let (status, uploaded) = self.call("POST", MANAGE, ADMIN, &manifest.to_string(), None).await;
        assert_eq!(status, 201, "{uploaded}");
        let digest = uploaded["digest"].as_str().unwrap();
        approval["manifest_sha256"] = json!(digest);
        approval["backend"]["destination"] = json!(Synthetic(self.flags.clone()).destination("firm.other"));
        assert_eq!(self.call("PUT", &format!("{MANAGE}/firm.other/{digest}/approval"), ADMIN, &approval.to_string(), None).await.0, 204);
        assert_eq!(self.call("POST", &format!("{MANAGE}/firm.other/{digest}/enable"), ADMIN, "", None).await.0, 204);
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

    async fn revoke(&self, digest: &str) -> u16 {
        self.call("DELETE", &format!("{MANAGE}/{PACKAGE}/{digest}/approval"), ADMIN, "", None).await.0
    }

    async fn audit_decisions(&self) -> Vec<String> {
        self.call("GET", "/management/v1/audit", ADMIN, "", None).await.1["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|event| event["decision"].as_str().unwrap().to_owned())
            .collect()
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
#[ignore = "set LINCHPIN_TEST_LEGALX_MANIFEST to the exact catalogue manifest file"]
async fn hosted_legalx_requires_fresh_approval_and_uses_only_the_current_firm_key() {
    let f = Fixture::new();
    f.flags.active.store(true, SeqCst);
    let raw = std::fs::read_to_string(std::env::var_os("LINCHPIN_TEST_LEGALX_MANIFEST").unwrap()).unwrap();
    let manifest: Value = serde_json::from_str(&raw).unwrap();
    let (status, uploaded) = f.call("POST", MANAGE, ADMIN, &raw, None).await;
    assert_eq!(status, 201, "{uploaded}");
    let digest = uploaded["digest"].as_str().unwrap();
    let package = format!("{MANAGE}/firm.legalx");
    let approve = format!("{package}/{digest}/approval");
    let enable = format!("{package}/{digest}/enable");
    let key = format!("{package}/keys/api_key");
    let action = format!("{DISCOVER}/firm.legalx/actions/search_cases");
    let request = r#"{"version":2,"operation":"legalx.search_cases","inputs":{"case_words":"synthetic"}}"#;
    let mut approval = json!({
        "schema":1, "package_id":"firm.legalx", "manifest_sha256":digest,
        "grants":manifest["actions"].as_array().unwrap().iter().map(|a| json!({
            "action":a["id"],"operation":a["operation"],"inputs":a["inputs"],"effect":a["effect"]
        })).collect::<Vec<_>>(),
        "backend":{"type":"existing","destination":Synthetic(f.flags.clone()).destination("firm.legalx")},
        "egress":[], "link_hosts":manifest["link_hosts"], "key_ids":["api_key"]
    });
    assert_eq!(f.call("PUT", &approve, ADMIN, &approval.to_string(), None).await.0, 204);
    assert_eq!(f.call("POST", &enable, ADMIN, "", None).await.0, 204);
    assert_eq!(f.call("PUT", &format!("{package}/access/{STAFF}"), ADMIN, r#"{"allow":true}"#, None).await.0, 204);
    let old = format!("lxf_{}", "a".repeat(43));
    let new = format!("lxf_{}", "b".repeat(43));
    assert_eq!(f.call("PUT", &key, ADMIN, &json!({"value":old}).to_string(), None).await.0, 204);

    f.flags.moved.store(true, SeqCst);
    assert_eq!(f.call("POST", &action, STAFF_TOKEN, request, None).await.0, 403);
    assert_ne!(f.call("PUT", &approve, ADMIN, &approval.to_string(), None).await.0, 204);
    approval["backend"]["destination"] = json!(HOSTED_LEGALX);
    assert_eq!(f.call("PUT", &approve, ADMIN, &approval.to_string(), None).await.0, 204);
    assert_eq!(f.call("POST", &enable, ADMIN, "", None).await.0, 204);
    assert_eq!(f.call("POST", &action, OTHER_TOKEN, request, None).await.0, 403);
    assert_eq!(f.flags.calls.load(SeqCst), 0);
    assert_eq!(f.call("PUT", &key, ADMIN, r#"{"value":"invalid"}"#, None).await.0, 400);
    let (status, error) = f.call("POST", &action, STAFF_TOKEN, request, None).await;
    assert_eq!((status, error["error"]["code"].as_str()), (503, Some("setup_required")));
    assert!(!error.to_string().contains(&old));
    assert_eq!(f.flags.calls.load(SeqCst), 1);
    assert_eq!(f.call("PUT", &key, ADMIN, &json!({"value":new}).to_string(), None).await.0, 204);
    let (status, card) = f.call("POST", &action, STAFF_TOKEN, request, None).await;
    assert_eq!(status, 200, "{card}");
    assert_eq!(card["result"]["title"], "Synthetic case");
    assert_eq!(f.call("DELETE", &key, ADMIN, "", None).await.0, 204);
    let (status, error) = f.call("POST", &action, STAFF_TOKEN, request, None).await;
    assert_eq!((status, error["error"]["code"].as_str()), (503, Some("setup_required")));
    assert_eq!(f.flags.calls.load(SeqCst), 2);
    let audit = f.call("GET", "/management/v1/audit", ADMIN, "", None).await.1.to_string();
    assert!(!audit.contains(&old) && !audit.contains(&new));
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

/// ADR 0026, decision 2: the `draft` location gives a plugin no document data.
#[tokio::test]
async fn a_plugin_that_lists_draft_cannot_get_document_data() {
    let f = Fixture::new();
    f.flags.active.store(true, SeqCst);
    let fixtures: Value = serde_json::from_str(APPROVALS).unwrap();
    let mut manifest: Value = serde_json::from_str(fixtures["manifests"]["existing_read"].as_str().unwrap()).unwrap();
    manifest["apps"] = json!(["draft"]);
    let (status, uploaded) = f.call("POST", MANAGE, ADMIN, &manifest.to_string(), None).await;
    assert_eq!(status, 201, "{uploaded}");
    let digest = uploaded["digest"].as_str().unwrap();
    let mut approval = fixtures["reference_approvals"]["existing_read"].clone();
    approval["manifest_sha256"] = json!(digest);
    approval["backend"]["destination"] = json!(Synthetic(f.flags.clone()).destination(PACKAGE));
    assert_eq!(f.approve(digest, &approval).await, 204);
    assert_eq!(f.enable(digest).await, 204);
    assert_eq!(f.grant(true).await, 204);
    assert_eq!(f.set_key(ADMIN, "api_key", "synthetic-key-value").await.0, 204);

    let good: Value = serde_json::from_str(REQUEST).unwrap();
    for name in ["draft_id", "document_text", "party_name", "file_name", "context"] {
        let (mut outside, mut inside) = (good.clone(), good.clone());
        outside[name] = json!("synthetic");
        inside["inputs"][name] = json!("synthetic");
        for request in [outside, inside] {
            assert_eq!(f.call("POST", ACTION, STAFF_TOKEN, &request.to_string(), None).await.0, 400, "{request}");
        }
    }
    assert!(f.flags.sent.lock().unwrap().is_empty());
    assert_eq!(f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await.0, 200);
    assert_eq!(*f.flags.sent.lock().unwrap(), [REQUEST.as_bytes()], "the plugin gets the request of the staff member only");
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
    assert_eq!(
        to_bytes(reply.into_body(), 1024).await.unwrap(),
        br#"{"packages":[{"apps":["plugins"],"label":"CanLII research","package":"firm.canlii"}]}"#[..]
    );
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
    // Second package, same secret name, own destination: mount stays untouched.
    f.install_other().await;
    // Mount unchanged while no CanLII key is saved.
    assert_eq!(f.call("PUT", &format!("{MANAGE}/firm.other/keys/api_key"), ADMIN, &json!({"value": "other-fake"}).to_string(), None).await.0, 204);
    assert_eq!(read_mount(), None);
    // And unchanged (same bytes, one file) while a CanLII key is saved.
    assert_eq!(f.set_key(ADMIN, "api_key", "mount-fake-four").await.0, 204);
    assert_eq!(read_mount().as_deref(), Some("mount-fake-four"));
    assert_eq!(
        f.call("PUT", &format!("{MANAGE}/firm.other/keys/api_key"), ADMIN, &json!({"value": "other-fake-two"}).to_string(), None).await.0,
        204
    );
    assert_eq!(read_mount().as_deref(), Some("mount-fake-four"));
    assert_eq!(std::fs::read_dir(&mount).unwrap().count(), 1);
    // Mount dir holds only the single CanLII file, never other secrets.
    assert!(std::fs::read_dir(&mount).unwrap().all(|e| e.unwrap().file_name() == "canlii"));
    let audit = f.call("GET", "/management/v1/audit", ADMIN, "", None).await.1;
    assert!(!audit.to_string().contains("mount-fake"));
}

#[tokio::test]
async fn each_package_folder_gets_only_the_key_of_that_package() {
    let mut f = Fixture::new();
    let (canlii, other) = (f.db.with_file_name("canlii-mount"), f.db.with_file_name("other-mount"));
    let mounts = [KeyMount::canlii(&canlii), KeyMount::new("firm.other", &other)];
    let open = |f: &Fixture| routes(Arc::new(Service::open_with_folders(&f.db, Synthetic(f.flags.clone()), &mounts, None).unwrap()));
    let files = |folder: &std::path::Path| {
        let files = std::fs::read_dir(folder).unwrap().map(|file| file.unwrap());
        files.map(|file| (file.file_name().into_string().unwrap(), std::fs::read_to_string(file.path()).unwrap())).collect::<Vec<_>>()
    };
    let one = |name: &str, value: &str| vec![(name.to_owned(), value.to_owned())];
    let other_key = format!("{MANAGE}/firm.other/keys/api_key");
    f.app = open(&f);
    f.staged_ready(false).await;
    f.install_other().await;
    assert_eq!(f.set_key(ADMIN, "api_key", "canlii-fake").await.0, 204);
    assert!(files(&other).is_empty());

    for value in ["other-fake", "other-replaced"] {
        assert_eq!(f.call("PUT", &other_key, ADMIN, &json!({"value": value}).to_string(), None).await.0, 204);
        assert_eq!((files(&canlii), files(&other)), (one("canlii", "canlii-fake"), one("api_key", value)));
    }
    // The folders are in memory, so a start writes both copies again.
    std::fs::remove_file(canlii.join("canlii")).unwrap();
    std::fs::remove_file(other.join("api_key")).unwrap();
    f.app = open(&f);
    assert_eq!((files(&canlii), files(&other)), (one("canlii", "canlii-fake"), one("api_key", "other-replaced")));

    assert_eq!(f.call("DELETE", &other_key, ADMIN, "", None).await.0, 204);
    assert_eq!((files(&canlii), files(&other)), (one("canlii", "canlii-fake"), vec![]));
    assert_eq!(f.call("PUT", &other_key, ADMIN, &json!({"value": "other-again"}).to_string(), None).await.0, 204);
    assert_eq!(f.call("POST", &format!("{MANAGE}/firm.other/uninstall"), ADMIN, "", None).await.0, 204);
    assert_eq!((files(&canlii), files(&other)), (one("canlii", "canlii-fake"), vec![]));
    // A copy that stayed after the uninstall is removed at the next start.
    std::fs::write(other.join("api_key"), "stale-fake").unwrap();
    f.app = open(&f);
    assert!(files(&other).is_empty());
    let audit = f.call("GET", "/management/v1/audit", ADMIN, "", None).await.1.to_string();
    assert!(!audit.contains("-fake") && !audit.contains("other-"));
}

#[test]
fn plugins_never_share_a_key_folder() {
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name);
    let refused =
        |mounts: &[KeyMount]| Service::open_with_folders(&path("state/plugins.sqlite"), Synthetic(Arc::new(Flags::default())), mounts, None).is_err();
    let canlii = KeyMount::canlii(path("keys"));
    assert!(refused(&[canlii.clone(), KeyMount::new("firm.other", path("keys"))]), "same folder");
    assert!(refused(&[canlii.clone(), KeyMount::new("firm.other", path("keys/inside"))]), "inside");
    assert!(refused(&[KeyMount::new("firm.other", path("keys/inside")), canlii.clone()]), "around");
    assert!(refused(&[canlii.clone(), KeyMount::new(PACKAGE, path("second"))]), "two folders for one package");
    assert!(refused(&[canlii.clone(), KeyMount::new("firm.other", path("state"))]), "service state");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(path("keys"), path("alias")).unwrap();
        assert!(refused(&[canlii.clone(), KeyMount::new("firm.other", path("alias"))]), "link to the folder");
    }
    assert!(!refused(&[canlii, KeyMount::new("firm.other", path("other"))]), "separate folders");
}

#[test]
fn a_key_folder_needs_a_configured_backend() {
    use linchpin_plugins_service::runtime::{Config, Runtime};
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name);
    std::fs::write(path("management"), "a".repeat(64)).unwrap();
    std::fs::write(path("staff"), "b".repeat(64)).unwrap();
    let start = |package: &str| {
        let config = json!({
            "listen": "127.0.0.1:8784", "database": path("plugins.sqlite"), "auth_origin": "https://auth.example",
            "auth_installation_id": format!("lpa_{}", "1".repeat(32)),
            "product_installation_id": format!("lps_{}", "2".repeat(32)),
            "management_credential_file": path("management"), "staff_credential_file": path("staff"),
            "deployment_id": "33333333-3333-4333-8333-333333333333", "receipt_file": path("receipt"),
            "receipt_keys": {}, "backends": {"firm.legalx": {"destination": "https://x.example/v2/action", "credential_file": path("token")}},
            "canlii_key_mount": path("canlii"), "key_mounts": {package: path("legalx")},
        });
        std::fs::write(path("config.json"), config.to_string()).unwrap();
        let config = Config::read(&path("config.json")).unwrap();
        assert_eq!(config.key_mounts(), [KeyMount::canlii(path("canlii")), KeyMount::new(package, path("legalx"))]);
        Runtime::new(config).is_ok()
    };
    assert!(start("firm.legalx"));
    assert!(!start("firm.legalxx"));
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
    fn install_receipt(&self, module: ModuleId, _: &str) -> Outcome<()> {
        if matches!(module, ModuleId::Draft | ModuleId::Finance) && self.flags.draft_available.load(SeqCst) {
            Ok(())
        } else {
            Err(Failure::Unavailable)
        }
    }
    fn require_active_module(&self, module: ModuleId) -> Outcome<()> {
        Synthetic(self.flags.clone()).require_active_module(module)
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

/// Criterion 7. A confirmation is valid for one person, for five minutes, and for one enabled version.
#[tokio::test]
async fn an_old_confirmation_or_one_of_another_person_is_refused() {
    let f = Fixture::new();
    let (digest, _) = f.staged_ready(true).await;
    assert_eq!(f.call("PUT", &format!("{MANAGE}/{PACKAGE}/access/{OTHER}"), ADMIN, r#"{"allow":true}"#, None).await.0, 204);
    let confirm = || async {
        let (status, body) = f.call("POST", &format!("{ACTION}/confirm"), STAFF_TOKEN, REQUEST, None).await;
        assert_eq!(status, 200, "{body}");
        body["confirmation"].as_str().unwrap().to_owned()
    };

    let token = confirm().await;
    assert_eq!(f.call("POST", ACTION, OTHER_TOKEN, REQUEST, Some(&token)).await.0, 409);
    let db = rusqlite::Connection::open(&f.db).unwrap();
    let left: i64 = db.query_row("SELECT expires_at-unixepoch() FROM confirmations", [], |row| row.get(0)).unwrap();
    assert!((290..=300).contains(&left), "{left}");
    assert_eq!(db.execute("UPDATE confirmations SET expires_at=unixepoch()", []).unwrap(), 1);
    assert_eq!(f.call("POST", ACTION, STAFF_TOKEN, REQUEST, Some(&token)).await.0, 409);

    let token = confirm().await;
    assert_eq!(f.call("POST", &format!("{MANAGE}/{PACKAGE}/disable"), ADMIN, "", None).await.0, 204);
    assert_eq!(f.enable(&digest).await, 204);
    assert_eq!(f.call("POST", ACTION, STAFF_TOKEN, REQUEST, Some(&token)).await.0, 409);
    assert_eq!(f.flags.calls.load(SeqCst), 0);
    let token = confirm().await;
    assert_eq!(f.call("POST", ACTION, STAFF_TOKEN, REQUEST, Some(&token)).await.0, 200);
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
async fn revoke_disables_in_use_version_and_blocks_enable_until_reapproved() {
    let f = Fixture::new();
    let (digest, approval) = f.staged_ready(false).await;
    assert_eq!(f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await.0, 200);
    assert_eq!(f.revoke(&digest).await, 204);
    // In use: disabled in the same transaction, so staff calls stop at once.
    assert_eq!(f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await.0, 403);
    assert_eq!(f.enable(&digest).await, 404);
    let detail = f.call("GET", &format!("{MANAGE}/{PACKAGE}/{digest}"), ADMIN, "", None).await.1;
    assert_eq!(detail["state"], "disabled");
    assert_eq!(detail["approval_current"], false);
    assert_eq!(f.approve(&digest, &approval).await, 204);
    assert_eq!(f.enable(&digest).await, 204);
    assert_eq!(f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await.0, 200);
    assert!(f.audit_decisions().await.iter().any(|d| d == "approval_revoked"));
}

#[tokio::test]
async fn revoke_unknown_non_admin_and_second_revoke() {
    let f = Fixture::new();
    f.flags.active.store(true, SeqCst);
    let (digest, approval) = f.stage(false, false).await;
    assert_eq!(f.approve(&digest, &approval).await, 204);
    assert_eq!(f.call("DELETE", &format!("{MANAGE}/{PACKAGE}/{}/approval", "0".repeat(64)), ADMIN, "", None).await.0, 404);
    assert_eq!(f.call("DELETE", &format!("{MANAGE}/{PACKAGE}/{digest}/approval"), STAFF_TOKEN, "", None).await.0, 403);
    assert_eq!(f.revoke(&digest).await, 204);
    assert_eq!(f.revoke(&digest).await, 204);
    assert_eq!(f.audit_decisions().await.iter().filter(|d| *d == "approval_revoked").count(), 1);
    // A revoked (empty) approval no longer shows as approved.
    let inventory = f.call("GET", MANAGE, ADMIN, "", None).await.1;
    assert_eq!(inventory["packages"][0]["state"], "uploaded");
    assert_eq!(f.enable(&digest).await, 404);
}

#[tokio::test]
async fn rollback_to_a_revoked_version_is_refused_and_current_stays() {
    let f = Fixture::new();
    let (current, _) = f.staged_ready(false).await;
    let (next, next_approval) = f.stage(false, true).await;
    assert_eq!(f.approve(&next, &next_approval).await, 204);
    assert_eq!(f.enable(&next).await, 204);
    assert_eq!(f.revoke(&current).await, 204);
    assert_eq!(f.enable(&current).await, 404);
    assert_eq!(f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await.0, 200);
}

#[tokio::test]
async fn revoke_works_after_expiry_and_survives_a_restart() {
    let f = Fixture::new();
    let (digest, _) = f.staged_ready(false).await;
    f.flags.active.store(false, SeqCst);
    assert_eq!(f.revoke(&digest).await, 204);
    let reopened = routes(Arc::new(Service::open(&f.db, Synthetic(f.flags.clone())).unwrap()));
    let reply = reopened
        .oneshot(
            Request::builder()
                .uri(format!("{MANAGE}/{PACKAGE}/{digest}"))
                .header("authorization", format!("Bearer {ADMIN}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let data = to_bytes(reply.into_body(), 1024 * 1024).await.unwrap();
    let detail: Value = serde_json::from_slice(&data).unwrap();
    assert_eq!(detail["approval_current"], false);
}

#[tokio::test]
async fn revoke_during_a_staff_call_discards_the_result() {
    let f = Fixture::new();
    let (digest, _) = f.staged_ready(false).await;
    // The revoke's store effect (empty approval, disable, epoch bump) lands
    // between dispatch and disclosure, as the before_disclosure hook allows.
    let db = f.db.clone();
    *f.flags.before_disclosure.lock().unwrap() = Some(Box::new(move |_| {
        let conn = rusqlite::Connection::open(db).unwrap();
        conn.execute("UPDATE approvals SET approval=X'' WHERE package=?1 AND digest=?2", rusqlite::params![PACKAGE, digest]).unwrap();
        conn.execute("UPDATE installs SET state='disabled', epoch=epoch+1 WHERE package=?1 AND digest=?2", rusqlite::params![PACKAGE, digest])
            .unwrap();
        Ok(())
    }));
    let (status, answer) = f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await;
    assert_eq!(status, 403);
    assert!(!answer.to_string().contains("Synthetic case"));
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
    let (digest, _) = f.staged_ready(false).await;
    let dir = f.db.parent().unwrap().join("plugin-keys");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    assert_eq!(f.call("POST", &format!("{MANAGE}/{PACKAGE}/uninstall"), ADMIN, "", None).await.0, 503);
    assert_eq!(f.call("GET", &format!("{MANAGE}/{PACKAGE}/{digest}"), ADMIN, "", None).await.1["uninstall_pending"], true);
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

fn mounted() -> (Fixture, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("plugins.sqlite");
    let mount = dir.path().join("canlii-mount");
    let flags = Arc::new(Flags::default());
    flags.healthy.store(true, SeqCst);
    let app = routes(Arc::new(Service::open_with_mount(&db, Synthetic(flags.clone()), &mount).unwrap()));
    (Fixture { app, flags, db, _dir: dir }, mount)
}

#[tokio::test]
async fn failed_key_replacement_blocks_calls_until_an_administrator_retries() {
    let (mut f, mount) = mounted();
    f.staged_ready(false).await;
    // A folder at the temporary file name makes the vault write fail after projection.
    let blocker = key_files(&f.db)[0].0.with_extension("tmp");
    std::fs::create_dir(&blocker).unwrap();
    assert_eq!(f.set_key(ADMIN, "api_key", "replacement-fake").await.0, 503);
    std::fs::remove_dir(&blocker).unwrap();
    assert_ne!(f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await.0, 200);
    // A restart must not hide the unfinished change.
    f.app = routes(Arc::new(Service::open_with_mount(&f.db, Synthetic(f.flags.clone()), &mount).unwrap()));
    assert_ne!(f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await.0, 200);
    assert_eq!(f.flags.calls.load(SeqCst), 0);
    assert_eq!(f.set_key(ADMIN, "api_key", "replacement-fake").await.0, 204);
    assert_eq!(std::fs::read_to_string(mount.join("canlii")).unwrap(), "replacement-fake");
    assert_eq!(f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await.0, 200);
}

#[tokio::test]
async fn failed_completion_audit_blocks_calls_and_both_changes_can_be_retried() {
    let f = Fixture::new();
    f.staged_ready(false).await;
    let sql = |text: &str| rusqlite::Connection::open(&f.db).unwrap().execute_batch(text).unwrap();
    sql("CREATE TRIGGER block_done BEFORE INSERT ON audit_events WHEN NEW.decision IN ('key_set','key_deleted') BEGIN SELECT RAISE(ABORT,'x'); END");
    assert_eq!(f.set_key(ADMIN, "api_key", "completion-fake").await.0, 503);
    assert_ne!(f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await.0, 200);
    let delete = format!("{MANAGE}/{PACKAGE}/keys/api_key");
    assert_eq!(f.call("DELETE", &delete, ADMIN, "", None).await.0, 503);
    sql("DROP TRIGGER block_done");
    // The file is already gone; the retry still completes and records the deletion.
    assert_eq!(f.call("DELETE", &delete, ADMIN, "", None).await.0, 204);
    assert_eq!(f.call("DELETE", &delete, ADMIN, "", None).await.0, 404);
    assert_eq!(f.set_key(ADMIN, "api_key", "completion-fake").await.0, 204);
    assert_eq!(f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await.0, 200);
}

#[tokio::test]
async fn mount_that_overlaps_service_state_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state");
    let vault = state.join("plugin-keys");
    std::fs::create_dir_all(&vault).unwrap();
    let db = state.join("plugins.sqlite");
    let refused = |mount: &std::path::Path| Service::open_with_mount(&db, Synthetic(Arc::new(Flags::default())), mount).is_err();
    assert!(refused(&vault), "vault root");
    assert!(refused(&vault.join("inside")), "inside the vault");
    assert!(refused(&state), "database directory");
    assert!(refused(dir.path()), "parent of the database directory");
    #[cfg(unix)]
    {
        let alias = dir.path().join("alias");
        std::os::unix::fs::symlink(&vault, &alias).unwrap();
        assert!(refused(&alias), "symlink to the vault");
    }
    assert!(!refused(&state.join("canlii-mount")), "separate directory");
    #[cfg(unix)]
    {
        // The vault itself can be a link to storage outside the database directory.
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(outside.join("keys")).unwrap();
        std::fs::remove_dir_all(&vault).unwrap();
        std::os::unix::fs::symlink(outside.join("keys"), &vault).unwrap();
        assert!(refused(&outside), "parent of the linked vault");
    }
}

#[tokio::test]
async fn version_switch_is_refused_while_an_undeclared_key_is_saved() {
    let f = Fixture::new();
    f.staged_ready(false).await;
    let fixtures: Value = serde_json::from_str(APPROVALS).unwrap();
    let mut manifest: Value = serde_json::from_str(fixtures["manifests"]["existing_read"].as_str().unwrap()).unwrap();
    let mut approval = fixtures["reference_approvals"]["existing_read"].clone();
    manifest["backend"]["secrets"] = json!([]);
    approval["key_ids"] = json!([]);
    let (status, uploaded) = f.call("POST", MANAGE, ADMIN, &manifest.to_string(), None).await;
    assert_eq!(status, 201, "{uploaded}");
    let next = uploaded["digest"].as_str().unwrap().to_owned();
    approval["manifest_sha256"] = json!(next);
    approval["backend"]["destination"] = json!(Synthetic(f.flags.clone()).destination(PACKAGE));
    assert_eq!(f.approve(&next, &approval).await, 204);
    assert_eq!(f.enable(&next).await, 409);
    // The folder lists its files but does not let the service inspect them.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let vault = f.db.parent().unwrap().join("plugin-keys");
        std::fs::set_permissions(&vault, std::fs::Permissions::from_mode(0o400)).unwrap();
        let switched = f.enable(&next).await;
        let deleted = f.call("DELETE", &format!("{MANAGE}/{PACKAGE}/keys/api_key"), ADMIN, "", None).await.0;
        let status = f.call("GET", &format!("{MANAGE}/{PACKAGE}/keys"), ADMIN, "", None).await.0;
        let run = f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await.0;
        std::fs::set_permissions(&vault, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!((switched, deleted, status, run), (503, 503, 503, 503));
        assert_eq!(f.flags.calls.load(SeqCst), 0);
    }
    assert_eq!(f.call("DELETE", &format!("{MANAGE}/{PACKAGE}/keys/api_key"), ADMIN, "", None).await.0, 204);
    assert_eq!(f.enable(&next).await, 204);
    assert!(key_files(&f.db).is_empty());
}

#[tokio::test]
async fn interrupted_write_files_are_removed_at_startup_and_uninstall() {
    let (f, mount) = mounted();
    f.staged_ready(false).await;
    std::fs::write(mount.join("canlii.tmp"), "interrupted-fake").unwrap();
    let vault_tmp = key_files(&f.db)[0].0.with_extension("tmp");
    std::fs::write(&vault_tmp, "interrupted-fake").unwrap();
    drop(Service::open_with_mount(&f.db, Synthetic(f.flags.clone()), &mount).unwrap());
    assert!(!mount.join("canlii.tmp").exists());
    assert!(!vault_tmp.exists());
    // The same interruption during the first save, when no complete key exists.
    assert_eq!(f.call("DELETE", &format!("{MANAGE}/{PACKAGE}/keys/api_key"), ADMIN, "", None).await.0, 204);
    std::fs::write(mount.join("canlii.tmp"), "interrupted-fake").unwrap();
    drop(Service::open_with_mount(&f.db, Synthetic(f.flags.clone()), &mount).unwrap());
    assert!(!mount.join("canlii.tmp").exists());
    std::fs::write(mount.join("canlii.tmp"), "interrupted-fake").unwrap();
    assert_eq!(f.call("POST", &format!("{MANAGE}/{PACKAGE}/uninstall"), ADMIN, "", None).await.0, 204);
    assert_eq!(std::fs::read_dir(&mount).unwrap().count(), 0);
}

#[tokio::test]
async fn key_changes_recheck_administrator_and_module_after_waiting() {
    let f = Fixture::new();
    f.staged_ready(false).await;
    let before = key_files(&f.db);
    f.flags.module_checks_left.store(1, SeqCst);
    assert_eq!(f.set_key(ADMIN, "api_key", "expired-fake").await.0, 503);
    assert_eq!(key_files(&f.db), before);
    f.flags.active.store(true, SeqCst);
    for (method, path) in [("DELETE", "keys/api_key"), ("POST", "uninstall")] {
        f.flags.manage_revoked.store(false, SeqCst);
        f.flags.manage_checks_left.store(1, SeqCst);
        assert_eq!(f.call(method, &format!("{MANAGE}/{PACKAGE}/{path}"), ADMIN, "", None).await.0, 403, "{path}");
        assert_eq!(key_files(&f.db), before);
    }
}

#[tokio::test]
async fn startup_does_not_project_a_key_for_a_removed_install() {
    let (f, mount) = mounted();
    f.staged_ready(false).await;
    let saved = key_files(&f.db);
    assert_eq!(f.call("POST", &format!("{MANAGE}/{PACKAGE}/uninstall"), ADMIN, "", None).await.0, 204);
    // Simulates a deletion that the file system lost at power failure.
    std::fs::write(&saved[0].0, &saved[0].1).unwrap();
    drop(Service::open_with_mount(&f.db, Synthetic(f.flags.clone()), &mount).unwrap());
    assert!(!mount.join("canlii").exists());
    assert!(key_files(&f.db).is_empty());
}

#[tokio::test]
async fn uninstall_retry_after_failed_removed_audit_and_reinstall() {
    let f = Fixture::new();
    f.staged_ready(false).await;
    rusqlite::Connection::open(&f.db)
        .unwrap()
        .execute_batch("CREATE TRIGGER block_removed BEFORE INSERT ON audit_events WHEN NEW.decision='removed' BEGIN SELECT RAISE(ABORT,'x'); END")
        .unwrap();
    assert_eq!(f.call("POST", &format!("{MANAGE}/{PACKAGE}/uninstall"), ADMIN, "", None).await.0, 503);
    // Install still usable (not removed): a staff call still works.
    assert_eq!(f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await.0, 503); // pending change blocks dispatch
    rusqlite::Connection::open(&f.db).unwrap().execute_batch("DROP TRIGGER block_removed").unwrap();
    assert_eq!(f.call("POST", &format!("{MANAGE}/{PACKAGE}/uninstall"), ADMIN, "", None).await.0, 204);
    assert!(key_files(&f.db).is_empty());
    // Reinstall after uninstall works.
    let (digest, approval) = f.stage(false, false).await;
    assert_eq!(f.approve(&digest, &approval).await, 204);
    assert_eq!(f.enable(&digest).await, 204);
    assert_eq!(f.grant(true).await, 204);
    assert_eq!(f.set_key(ADMIN, "api_key", "synthetic-key-value").await.0, 204);
    assert_eq!(f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await.0, 200);
}

#[tokio::test]
async fn delete_absent_key_is_404_and_leaves_calls_usable() {
    let f = Fixture::new();
    f.flags.active.store(true, SeqCst);
    let (digest, approval) = f.stage(false, false).await;
    assert_eq!(f.approve(&digest, &approval).await, 204);
    assert_eq!(f.enable(&digest).await, 204);
    assert_eq!(f.grant(true).await, 204);
    assert_eq!(f.call("DELETE", &format!("{MANAGE}/{PACKAGE}/keys/api_key"), ADMIN, "", None).await.0, 404);
    assert_eq!(f.key_status().await["keys"][0]["status"], "missing");
    assert_eq!(f.set_key(ADMIN, "api_key", "synthetic-key-value").await.0, 204);
    assert_eq!(f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await.0, 200);
}

#[tokio::test]
async fn key_status_reports_incomplete_while_change_unfinished() {
    let f = Fixture::new();
    f.staged_ready(false).await;
    rusqlite::Connection::open(&f.db)
        .unwrap()
        .execute_batch("CREATE TRIGGER block_done BEFORE INSERT ON audit_events WHEN NEW.decision='key_set' BEGIN SELECT RAISE(ABORT,'x'); END")
        .unwrap();
    assert_eq!(f.set_key(ADMIN, "api_key", "incomplete-fake").await.0, 503);
    assert_eq!(f.key_status().await["keys"][0]["status"], "incomplete");
    rusqlite::Connection::open(&f.db).unwrap().execute_batch("DROP TRIGGER block_done").unwrap();
    assert_eq!(f.set_key(ADMIN, "api_key", "incomplete-fake").await.0, 204);
    assert_eq!(f.key_status().await["keys"][0]["status"], "configured");
}

#[tokio::test]
async fn finishing_one_key_does_not_clear_another_unfinished_key() {
    let f = Fixture::new();
    f.flags.active.store(true, SeqCst);
    let fixtures: Value = serde_json::from_str(APPROVALS).unwrap();
    let mut manifest: Value = serde_json::from_str(fixtures["manifests"]["existing_read"].as_str().unwrap()).unwrap();
    let mut approval = fixtures["reference_approvals"]["existing_read"].clone();
    manifest["backend"]["secrets"].as_array_mut().unwrap().push(json!({"id":"second","label":"Second key","required":true}));
    approval["key_ids"] = json!(["api_key", "second"]);
    let digest = f.call("POST", MANAGE, ADMIN, &manifest.to_string(), None).await.1["digest"].as_str().unwrap().to_owned();
    approval["manifest_sha256"] = json!(digest);
    approval["backend"]["destination"] = json!(Synthetic(f.flags.clone()).destination(PACKAGE));
    assert_eq!(f.approve(&digest, &approval).await, 204);
    assert_eq!(f.enable(&digest).await, 204);
    assert_eq!(f.grant(true).await, 204);
    assert_eq!(f.set_key(ADMIN, "api_key", "first-fake").await.0, 204);
    let blocker = key_files(&f.db)[0].0.with_extension("tmp");
    std::fs::create_dir(&blocker).unwrap();
    assert_eq!(f.set_key(ADMIN, "api_key", "first-fake-two").await.0, 503);
    std::fs::remove_dir(&blocker).unwrap();
    assert_eq!(f.set_key(ADMIN, "second", "second-fake").await.0, 204);
    let status = f.key_status().await;
    assert_eq!((&status["keys"][0]["status"], &status["keys"][1]["status"]), (&json!("incomplete"), &json!("configured")));
    let (status, body) = f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await;
    assert_eq!((status, body["error"]["code"].as_str()), (503, Some("setup_required")));
    assert_eq!(f.set_key(ADMIN, "api_key", "first-fake-two").await.0, 204);
    assert_eq!(f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await.0, 200);
}

#[tokio::test]
async fn startup_deletes_returned_keys_of_removed_installs_without_a_mount() {
    let f = Fixture::new();
    f.staged_ready(false).await;
    let saved = key_files(&f.db);
    assert_eq!(f.call("POST", &format!("{MANAGE}/{PACKAGE}/uninstall"), ADMIN, "", None).await.0, 204);
    std::fs::write(&saved[0].0, &saved[0].1).unwrap();
    drop(Service::open(&f.db, Synthetic(f.flags.clone())).unwrap());
    assert!(key_files(&f.db).is_empty());
}

#[cfg(unix)]
#[test]
fn linked_database_is_refused_and_databases_that_share_a_vault_share_the_lock() {
    use linchpin_plugins_service::runtime::lock_state;
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state");
    let mount = state.join("canlii-mount");
    std::fs::create_dir_all(&mount).unwrap();
    // The link hides that the real database is in the mounted folder.
    let link = state.join("linked.sqlite");
    std::os::unix::fs::symlink(mount.join("real.sqlite"), &link).unwrap();
    let service = || Synthetic(Arc::new(Flags::default()));
    assert!(Service::open_with_mount(&link, service(), &mount).is_err());
    assert!(Service::open(&link, service()).is_err());
    assert!(!mount.join("real.sqlite").exists());

    let lock = lock_state(&state.join("one.sqlite"), &[], None).unwrap();
    assert!(lock_state(&state.join("two.sqlite"), &[], None).is_err());
    let alias = dir.path().join("alias");
    std::os::unix::fs::symlink(&state, &alias).unwrap();
    assert!(lock_state(&alias.join("one.sqlite"), &[], None).is_err());
    drop(lock);
    lock_state(&state.join("two.sqlite"), &[], None).unwrap();
    // Two services cannot share the folder of a vault key.
    let key = dir.path().join("vault-key/key");
    let lock = lock_state(&dir.path().join("a/one.sqlite"), &[], Some(&key)).unwrap();
    assert!(lock_state(&dir.path().join("b/two.sqlite"), &[], Some(&key)).is_err());
    drop(lock);
}

#[tokio::test]
async fn emptied_key_file_that_returns_after_deletion_counts_as_missing() {
    let (f, mount) = mounted();
    f.staged_ready(false).await;
    // A second name for the same file shows what deletion leaves on the disk.
    let saved = key_files(&f.db)[0].0.clone();
    let copies = [(saved.clone(), f.db.with_extension("vault-copy")), (mount.join("canlii"), f.db.with_extension("mount-copy"))];
    for (file, copy) in &copies {
        std::fs::hard_link(file, copy).unwrap();
    }
    assert_eq!(f.call("DELETE", &format!("{MANAGE}/{PACKAGE}/keys/api_key"), ADMIN, "", None).await.0, 204);
    for (file, copy) in &copies {
        assert!(std::fs::read(copy).unwrap().is_empty());
        std::fs::rename(copy, file).unwrap();
    }
    drop(Service::open_with_mount(&f.db, Synthetic(f.flags.clone()), &mount).unwrap());
    assert!(!mount.join("canlii").exists());
    assert_eq!(f.key_status().await["keys"][0]["status"], "missing");
    let (status, body) = f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await;
    assert_eq!((status, body["error"]["code"].as_str()), (503, Some("setup_required")));
}

#[cfg(unix)]
#[test]
fn startup_cleanup_removes_a_link_but_keeps_its_source() {
    let dir = tempfile::tempdir().unwrap();
    let (state, mount, source) = (dir.path().join("state"), dir.path().join("mount"), dir.path().join("operator-key"));
    let vault = state.join("plugin-keys");
    std::fs::create_dir_all(&vault).unwrap();
    std::fs::create_dir(&mount).unwrap();
    std::fs::write(&source, "operator-fake").unwrap();
    for link in [mount.join("canlii"), mount.join("canlii.tmp"), vault.join("left.tmp")] {
        std::os::unix::fs::symlink(&source, link).unwrap();
    }
    drop(Service::open_with_mount(&state.join("plugins.sqlite"), Synthetic(Arc::new(Flags::default())), &mount).unwrap());
    assert_eq!(std::fs::read_to_string(&source).unwrap(), "operator-fake");
    assert_eq!(std::fs::read_dir(&mount).unwrap().count() + std::fs::read_dir(&vault).unwrap().count(), 0);
}

#[test]
fn second_process_start_is_refused_before_it_touches_key_files() {
    use std::process::Command;
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name);
    let db = path("plugins.sqlite");
    let mount = path("canlii-mount");
    std::fs::create_dir(&mount).unwrap();
    std::fs::write(mount.join("canlii"), "current-fake").unwrap();
    std::fs::write(path("management"), "a".repeat(64)).unwrap();
    std::fs::write(path("staff"), "b".repeat(64)).unwrap();
    // Port 0 would let the process listen, so the port is one that this test holds.
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let config = json!({
        "listen": port.local_addr().unwrap(), "database": db, "auth_origin": "https://auth.example",
        "auth_installation_id": format!("lpa_{}", "1".repeat(32)),
        "product_installation_id": format!("lps_{}", "2".repeat(32)),
        "management_credential_file": path("management"), "staff_credential_file": path("staff"),
        "deployment_id": "33333333-3333-4333-8333-333333333333", "receipt_file": path("receipt"),
        "receipt_keys": {"test": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"}, "backends": {}, "canlii_key_mount": mount,
    });
    std::fs::write(path("config.json"), config.to_string()).unwrap();
    let start = || Command::new(env!("CARGO_BIN_EXE_linchpin-plugins-service")).arg(path("config.json")).output().unwrap();

    let lock = linchpin_plugins_service::runtime::lock_state(&db, &[], None).unwrap();
    assert!(!start().status.success());
    assert_eq!(std::fs::read_to_string(mount.join("canlii")).unwrap(), "current-fake");
    assert!(!db.exists());
    drop(lock);
    // A restored copy of the service state that still names the mount in use.
    std::fs::create_dir(path("restored")).unwrap();
    let lock = linchpin_plugins_service::runtime::lock_state(&path("restored").join("plugins.sqlite"), &[KeyMount::canlii(&mount)], None).unwrap();
    assert!(!start().status.success());
    assert_eq!(std::fs::read_to_string(mount.join("canlii")).unwrap(), "current-fake");
    drop(lock);
    // Without the lock the same configuration reaches startup, which removes the unowned copy.
    assert!(!start().status.success());
    assert!(!mount.join("canlii").exists());
}

// --- Container test (ignored: needs Docker + linchpin-canlii:local) ---
#[cfg(unix)]
struct ContainerGuard(Vec<String>);
#[cfg(unix)]
impl Drop for ContainerGuard {
    fn drop(&mut self) {
        for id in &self.0 {
            let _ = std::process::Command::new("docker").args(["rm", "-f", id]).output();
        }
    }
}
#[cfg(unix)]
fn docker(args: &[&str]) -> std::process::Output {
    std::process::Command::new("docker").args(args).output().expect("docker")
}
#[cfg(unix)]
fn docker_ok(args: &[&str]) -> String {
    let out = docker(args);
    assert!(out.status.success(), "docker {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}
#[cfg(unix)]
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
#[cfg(unix)]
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
#[cfg(unix)]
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
#[cfg(unix)]
fn host_digest(path: &std::path::Path) -> String {
    let out = std::process::Command::new("sha256sum").arg(path).output().unwrap();
    String::from_utf8_lossy(&out.stdout).split_whitespace().next().unwrap().to_owned()
}

#[cfg(unix)]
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
#[cfg(unix)]
fn libc_uid() -> u32 {
    String::from_utf8_lossy(&std::process::Command::new("id").arg("-u").output().unwrap().stdout).trim().parse().unwrap()
}

const VAULT_KEY: &str = "plugin-vault.key";
fn holds(bytes: &[u8], text: &str) -> bool {
    bytes.windows(text.len()).any(|part| part == text.as_bytes())
}

#[tokio::test]
async fn saved_keys_are_encrypted_and_bound_to_their_place() {
    let mut f = Fixture::new();
    f.staged_ready(false).await;
    assert_eq!(f.set_key(ADMIN, "api_key", "sealed-fake-one").await.0, 204);
    let state = f.db.parent().unwrap().to_path_buf();
    let (path, record) = key_files(&f.db).remove(0);
    assert!(!holds(&record, "sealed-fake-one"));
    let key = std::fs::read(state.join(VAULT_KEY)).unwrap();
    assert_eq!(key.len(), 32);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(state.join(VAULT_KEY)).unwrap().permissions().mode() & 0o777, 0o600);
    }
    // The same value gives a different record each time.
    assert_eq!(f.set_key(ADMIN, "api_key", "sealed-fake-one").await.0, 204);
    assert_ne!(std::fs::read(&path).unwrap(), record);

    // A restart keeps the vault key, and startup writes the projected copy again.
    let mount = state.join("canlii-mount");
    let reopen = |f: &Fixture| routes(Arc::new(Service::open_with_mount(&f.db, Synthetic(f.flags.clone()), &mount).unwrap()));
    f.app = reopen(&f);
    assert_eq!(std::fs::read(state.join(VAULT_KEY)).unwrap(), key);
    assert_eq!(std::fs::read_to_string(mount.join("canlii")).unwrap(), "sealed-fake-one");

    // A changed record, or one from another place, does not open here.
    let good = std::fs::read(&path).unwrap();
    let mut changed = good.clone();
    *changed.last_mut().unwrap() ^= 1;
    // The same package and vault key, but saved under another secret name.
    let foreign = {
        let cipher = linchpin_sealed_store::Cipher::new(key.as_slice().try_into().unwrap());
        let name = path.file_name().unwrap().to_str().unwrap();
        let context = |name: &str| [b"linchpin-plugin-key-v1\0", name.as_bytes()].concat();
        assert_eq!(&**cipher.open(&good, &context(name)).unwrap(), b"sealed-fake-one");
        cipher.seal(b"foreign-fake", &context(&format!("{}{}", &name[..65], linchpin_plugin_contract::sha256_hex(b"other")))).unwrap()
    };
    for (record, status) in [(changed, "missing"), (foreign, "missing"), (good, "configured")] {
        std::fs::write(&path, record).unwrap();
        f.app = reopen(&f);
        assert_eq!(f.key_status().await["keys"][0]["status"], status);
        assert_eq!(mount.join("canlii").exists(), status == "configured");
    }
}

#[tokio::test]
async fn startup_removes_a_key_that_is_plain_text() {
    let mut f = Fixture::new();
    f.staged_ready(false).await;
    let (path, _) = key_files(&f.db).remove(0);
    // From an earlier version, or written by a person who does not have the vault key.
    std::fs::write(&path, "plain-fake\n").unwrap();
    let mount = f.db.with_file_name("canlii-mount");
    f.app = routes(Arc::new(Service::open_with_mount(&f.db, Synthetic(f.flags.clone()), &mount).unwrap()));
    assert!(!path.exists());
    assert_eq!(f.key_status().await["keys"][0]["status"], "missing");
    assert!(!mount.join("canlii").exists());
    assert_eq!(f.set_key(ADMIN, "api_key", "again-fake").await.0, 204);
    assert_eq!(std::fs::read_to_string(mount.join("canlii")).unwrap(), "again-fake");
}

#[cfg(unix)]
#[test]
fn startup_keeps_other_files_when_the_vault_is_a_link_to_the_state_folder() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state");
    std::fs::create_dir(&state).unwrap();
    std::os::unix::fs::symlink(&state, state.join("plugin-keys")).unwrap();
    std::fs::write(state.join("module-receipt"), "receipt").unwrap();
    let (db, key) = (state.join("plugins.sqlite"), dir.path().join("vault-key/key"));
    let open = || Service::open_with_folders(&db, Synthetic(Arc::new(Flags::default())), &[], Some(&key)).is_ok();
    assert!(open());
    let size = std::fs::metadata(&db).unwrap().len();
    assert!(size > 0 && open());
    assert_eq!(std::fs::metadata(&db).unwrap().len(), size);
    assert_eq!(std::fs::read_to_string(state.join("module-receipt")).unwrap(), "receipt");
}

#[tokio::test]
async fn a_lost_vault_key_needs_the_plugin_key_again() {
    let mut f = Fixture::new();
    f.staged_ready(false).await;
    let vault_key = f.db.with_file_name(VAULT_KEY);
    let reopen = |f: &Fixture| Service::open(&f.db, Synthetic(f.flags.clone())).map(|service| routes(Arc::new(service)));
    std::fs::remove_file(&vault_key).unwrap();
    f.app = reopen(&f).unwrap();
    assert_eq!(f.key_status().await["keys"][0]["status"], "missing");
    let (status, body) = f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await;
    assert_eq!((status, body["error"]["code"].as_str()), (503, Some("setup_required")));
    // The unreadable record can be deleted, and a new key works.
    assert_eq!(f.call("DELETE", &format!("{MANAGE}/{PACKAGE}/keys/api_key"), ADMIN, "", None).await.0, 204);
    assert!(key_files(&f.db).is_empty());
    assert_eq!(f.set_key(ADMIN, "api_key", "again-fake").await.0, 204);
    assert_eq!(f.key_status().await["keys"][0]["status"], "configured");
    // A damaged vault key stops the start. It is never replaced.
    std::fs::write(&vault_key, [7; 31]).unwrap();
    assert!(reopen(&f).is_err());
    assert_eq!(std::fs::read(&vault_key).unwrap(), [7; 31]);
}

#[test]
fn the_vault_key_is_never_in_the_vault_or_the_mount() {
    let dir = tempfile::tempdir().unwrap();
    let (state, mount) = (dir.path().join("state"), dir.path().join("mount"));
    let db = state.join("plugins.sqlite");
    let open = |key: PathBuf| Service::open_with_folders(&db, Synthetic(Arc::new(Flags::default())), &[KeyMount::canlii(&mount)], Some(&key));
    for folder in [state.join("plugin-keys"), state.join("plugin-keys/sub"), mount.clone(), mount.join("sub")] {
        assert!(open(folder.join("key")).is_err());
        assert!(!folder.join("key").exists());
    }
    // The startup cleanup would delete a key with this name.
    assert!(open(dir.path().join("vault-key/.tmp-key-mine")).is_err());
    let key = dir.path().join("vault-key/key");
    assert!(open(key.clone()).is_ok());
    assert_eq!(std::fs::read(&key).unwrap().len(), 32);
    assert!(!state.join(VAULT_KEY).exists());
}

// --- Backup / restore end-to-end (ignored: needs Go) ---
// Drives the real in-process service, checkpoints the WAL, stages the state
// (database, receipt, plugin-keys without service.lock), captures and
// restores it through the Go library helper, then reopens the service in a
// new folder with a new projection mount. Synthetic keys only.
#[tokio::test]
#[ignore = "needs Go toolchain"]
async fn backup_restore_preserves_approvals_keys_and_receipt() {
    use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
    use linchpin_auth_client::entitlement::verify_module;
    use linchpin_plugin_contract::sha256_hex;
    use ring::rand::SystemRandom;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use std::process::Command;

    const DEPLOYMENT: &str = "33333333-3333-4333-8333-333333333333";
    const CANLII_KEY: &str = "backup-fake-canlii-key";
    const OTHER_KEY: &str = "backup-fake-other-key";

    let backup_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../deploy/firm/backup");
    let run_helper = |cfg: &Value| -> std::process::Output {
        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("cfg.json");
        std::fs::write(&cfg_path, cfg.to_string()).unwrap();
        Command::new("go")
            .args(["test", "-count=1", "-run", "^TestBackupHelper$", ".", "--", "-helper-config"])
            .arg(&cfg_path)
            .current_dir(&backup_dir)
            .output()
            .unwrap()
    };
    // Every row of every table, so nothing the service stores can change unseen.
    let dump = |path: &std::path::Path| -> Vec<String> {
        let conn = rusqlite::Connection::open(path).unwrap();
        let mut tables = conn.prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name").unwrap();
        let tables = tables.query_map([], |row| row.get::<_, String>(0)).unwrap().map(Result::unwrap).collect::<Vec<_>>();
        let mut out = Vec::new();
        for table in tables {
            let mut statement = conn.prepare(&format!("SELECT * FROM \"{table}\"")).unwrap();
            let columns = statement.column_count();
            let mut rows = statement.query([]).unwrap();
            while let Some(row) = rows.next().unwrap() {
                let values = (0..columns).map(|i| row.get::<_, rusqlite::types::Value>(i).unwrap()).collect::<Vec<_>>();
                out.push(format!("{table}: {values:?}"));
            }
        }
        out.sort();
        out
    };

    // Synthetic LM1 receipt for external_plugins.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let material = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
    let key_pair = Ed25519KeyPair::from_pkcs8(material.as_ref()).unwrap();
    let public_key: [u8; 32] = key_pair.public_key().as_ref().try_into().unwrap();
    let payload =
        json!({"installation_id": DEPLOYMENT, "module": "external_plugins", "revision": 1, "issued_at": now, "expires_at": now + 31_536_000});
    let body = format!("LM1.lm1-test-1.{}", URL_SAFE_NO_PAD.encode(payload.to_string()));
    let receipt = format!("{body}.{}", URL_SAFE_NO_PAD.encode(key_pair.sign(body.as_bytes())));

    // First service: upload, approve, enable, grant, save two fake keys.
    // `live` outlives `drop(f)`, which closes the service (Fixture owns only a dummy dir).
    let live = tempfile::tempdir().unwrap();
    let db = live.path().join("plugins.sqlite");
    let mount = live.path().join("canlii-mount");
    let flags = Arc::new(Flags::default());
    flags.healthy.store(true, SeqCst);
    let f = Fixture {
        app: routes(Arc::new(Service::open_with_mount(&db, Synthetic(flags.clone()), &mount).unwrap())),
        flags,
        db: db.clone(),
        _dir: tempfile::tempdir().unwrap(),
    };
    f.flags.active.store(true, SeqCst);
    let (digest, _approval) = f.staged_ready(false).await;
    assert_eq!(f.set_key(ADMIN, "api_key", CANLII_KEY).await.0, 204);
    // Second package with its own key.
    let fixtures: Value = serde_json::from_str(APPROVALS).unwrap();
    let mut other_manifest: Value = serde_json::from_str(fixtures["manifests"]["existing_read"].as_str().unwrap()).unwrap();
    other_manifest["id"] = json!("firm.other");
    let mut other_approval = fixtures["reference_approvals"]["existing_read"].clone();
    other_approval["package_id"] = json!("firm.other");
    let (status, uploaded) = f.call("POST", MANAGE, ADMIN, &other_manifest.to_string(), None).await;
    assert_eq!(status, 201, "{uploaded}");
    let other_digest = uploaded["digest"].as_str().unwrap().to_owned();
    other_approval["manifest_sha256"] = json!(other_digest);
    other_approval["backend"]["destination"] = json!(Synthetic(f.flags.clone()).destination("firm.other"));
    assert_eq!(f.call("PUT", &format!("{MANAGE}/firm.other/{other_digest}/approval"), ADMIN, &other_approval.to_string(), None).await.0, 204);
    assert_eq!(f.call("POST", &format!("{MANAGE}/firm.other/{other_digest}/enable"), ADMIN, "", None).await.0, 204);
    assert_eq!(f.call("PUT", &format!("{MANAGE}/firm.other/keys/api_key"), ADMIN, &json!({"value": OTHER_KEY}).to_string(), None).await.0, 204);
    assert_eq!(f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await.0, 200);
    let before_inventory = f.call("GET", MANAGE, ADMIN, "", None).await.1;
    assert!(before_inventory.to_string().contains(&digest));
    drop(f);

    // Checkpoint the WAL, then stage exactly the state the library captures.
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        let busy: i64 = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0)).unwrap();
        assert_eq!(busy, 0, "the checkpoint did not complete");
    }
    let before = dump(&db);
    let stage = tempfile::tempdir().unwrap();
    std::fs::copy(&db, stage.path().join("plugins.sqlite")).unwrap();
    std::fs::create_dir(stage.path().join("plugin-keys")).unwrap();
    let mut entries: Vec<Value> = Vec::new();
    let mut add = |name: &str, path: &PathBuf| {
        entries.push(json!({"name": name, "sha256": sha256_hex(&std::fs::read(path).unwrap())}));
    };
    add("plugins.sqlite", &stage.path().join("plugins.sqlite"));
    let receipt_path = stage.path().join("module-receipt");
    linchpin_plugins_service::receipt::ReceiptFile::new(receipt_path.clone(), DEPLOYMENT.into(), [("lm1-test-1".into(), public_key)].into())
        .install(&receipt)
        .unwrap();
    add("module-receipt", &receipt_path);
    for file in std::fs::read_dir(db.parent().unwrap().join("plugin-keys")).unwrap() {
        let file = file.unwrap();
        if file.file_name() == "service.lock" {
            continue;
        }
        let name = format!("plugin-keys/{}", file.file_name().to_string_lossy());
        std::fs::copy(file.path(), stage.path().join(&name)).unwrap();
        add(&name, &stage.path().join(&name));
    }
    assert_eq!(entries.len(), 4, "expected db, receipt and two key files");

    // Generate the age identity in a 0600 file via the helper, then capture.
    let identity = tempfile::tempdir().unwrap();
    let identity_file = identity.path().join("identity");
    let out = run_helper(&json!({"mode": "generate", "identity_file": identity_file.to_string_lossy()}));
    assert!(out.status.success(), "generate failed: {}", String::from_utf8_lossy(&out.stderr));
    let dst = tempfile::tempdir().unwrap();
    let out = run_helper(
        &json!({"mode": "capture", "src": stage.path().to_string_lossy(), "dst": dst.path().to_string_lossy(), "identity_file": identity_file.to_string_lossy(), "entries": entries}),
    );
    assert!(out.status.success(), "capture failed: {}", String::from_utf8_lossy(&out.stderr));
    let archive = std::fs::read(dst.path().join("backup.age")).unwrap();
    assert!(!archive.windows(CANLII_KEY.len()).any(|w| w == CANLII_KEY.as_bytes()));
    assert!(!archive.windows(OTHER_KEY.len()).any(|w| w == OTHER_KEY.as_bytes()));
    let identity_bytes = std::fs::read(&identity_file).unwrap();
    assert!(!archive.windows(identity_bytes.len()).any(|w| w == identity_bytes));

    // Restore into a NEW folder, then reopen the service there.
    let restored = tempfile::tempdir().unwrap();
    let out = run_helper(
        &json!({"mode": "restore", "target": restored.path().to_string_lossy(), "archive": dst.path().join("backup.age").to_string_lossy(), "identity_file": identity_file.to_string_lossy(), "entries": entries}),
    );
    assert!(out.status.success(), "restore failed: {}", String::from_utf8_lossy(&out.stderr));
    // The archive does not hold the vault key. The operator puts back the separate copy.
    assert!(!restored.path().join(VAULT_KEY).exists());
    std::fs::copy(db.with_file_name(VAULT_KEY), restored.path().join(VAULT_KEY)).unwrap();
    let new_mount = restored.path().join("new-canlii-mount");
    let flags2 = Arc::new(Flags::default());
    flags2.healthy.store(true, SeqCst);
    let f2 = Fixture {
        app: routes(Arc::new(Service::open_with_mount(&restored.path().join("plugins.sqlite"), Synthetic(flags2.clone()), &new_mount).unwrap())),
        flags: flags2,
        db: restored.path().join("plugins.sqlite"),
        _dir: restored,
    };
    assert_eq!(dump(&f2.db), before);
    f2.flags.active.store(true, SeqCst);
    assert_eq!(f2.call("GET", MANAGE, ADMIN, "", None).await.1, before_inventory);
    assert_eq!(f2.key_status().await["keys"][0]["status"], "configured");
    let other_keys = f2.call("GET", &format!("{MANAGE}/firm.other/keys"), ADMIN, "", None).await;
    assert_eq!((other_keys.0, &other_keys.1["keys"][0]["status"]), (200, &json!("configured")));
    assert_eq!(f2.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await.0, 200);
    assert_eq!(std::fs::read_to_string(new_mount.join("canlii")).unwrap(), CANLII_KEY);

    // The restored receipt verifies with the real verify_module; tampering
    // or another deployment ID does not.
    let receipt = std::fs::read_to_string(f2.db.with_file_name("module-receipt")).unwrap();
    let trusted = |key: &str| (key == "lm1-test-1").then_some(public_key);
    assert!(verify_module(&receipt, DEPLOYMENT, now + 60, trusted).is_ok());
    let tampered = format!("{}.{}", &receipt[..receipt.len() - 2], "AA");
    assert!(verify_module(&tampered, DEPLOYMENT, now + 60, trusted).is_err());
    assert!(verify_module(&receipt, "44444444-4444-4444-8444-444444444444", now + 60, trusted).is_err());

    // Negatives: wrong identity, damaged archive, missing key file.
    let wrong_identity = tempfile::tempdir().unwrap();
    let wrong_file = wrong_identity.path().join("identity");
    assert!(run_helper(&json!({"mode": "generate", "identity_file": wrong_file.to_string_lossy()})).status.success());
    let target = tempfile::tempdir().unwrap();
    std::fs::write(target.path().join("sentinel"), "live").unwrap();
    let out = run_helper(
        &json!({"mode": "restore", "target": target.path().to_string_lossy(), "archive": dst.path().join("backup.age").to_string_lossy(), "identity_file": wrong_file.to_string_lossy(), "entries": entries}),
    );
    assert!(!out.status.success());
    assert_eq!(std::fs::read_to_string(target.path().join("sentinel")).unwrap(), "live");
    let damaged = tempfile::tempdir().unwrap();
    let mut bytes = archive.clone();
    let mid = bytes.len() / 2;
    bytes[mid] ^= 1;
    std::fs::write(damaged.path().join("backup.age"), &bytes).unwrap();
    let target2 = tempfile::tempdir().unwrap();
    let out = run_helper(
        &json!({"mode": "restore", "target": target2.path().to_string_lossy(), "archive": damaged.path().join("backup.age").to_string_lossy(), "identity_file": identity_file.to_string_lossy(), "entries": entries}),
    );
    assert!(!out.status.success());
    assert_eq!(std::fs::read_dir(target2.path()).unwrap().count(), 0);
    let mut short_entries = entries.clone();
    short_entries.pop();
    let target3 = tempfile::tempdir().unwrap();
    let out = run_helper(
        &json!({"mode": "restore", "target": target3.path().to_string_lossy(), "archive": dst.path().join("backup.age").to_string_lossy(), "identity_file": identity_file.to_string_lossy(), "entries": short_entries}),
    );
    assert!(!out.status.success());
    assert_eq!(std::fs::read_dir(target3.path()).unwrap().count(), 0);
}

#[tokio::test]
async fn package_detail_and_access_are_read_only_inspect_routes() {
    let f = Fixture::new();
    let (digest, _) = f.staged_ready(false).await;
    // Staff tokens are refused on management routes.
    assert_eq!(f.call("GET", &format!("{MANAGE}/{PACKAGE}/{digest}"), STAFF_TOKEN, "", None).await.0, 403);
    assert_eq!(f.call("GET", &format!("{MANAGE}/{PACKAGE}/access"), STAFF_TOKEN, "", None).await.0, 403);
    // Unknown package is 404.
    assert_eq!(f.call("GET", &format!("{MANAGE}/firm.unknown/{digest}"), ADMIN, "", None).await.0, 404);
    assert_eq!(f.call("GET", &format!("{MANAGE}/firm.unknown/access"), ADMIN, "", None).await.0, 404);
    // Detail returns manifest, destination and state, never a key.
    let (status, detail) = f.call("GET", &format!("{MANAGE}/{PACKAGE}/{digest}"), ADMIN, "", None).await;
    assert_eq!(status, 200);
    assert_eq!(detail["package"], PACKAGE);
    assert_eq!(detail["digest"], digest);
    assert_eq!(detail["state"], "ready");
    assert_eq!(detail["approval_current"], true);
    assert_eq!(detail["uninstall_pending"], false);
    let (unapproved, _) = f.stage(false, true).await;
    let next = f.call("GET", &format!("{MANAGE}/{PACKAGE}/{unapproved}"), ADMIN, "", None).await.1;
    assert_eq!((next["state"].as_str(), next["approval_current"].as_bool()), (Some("uploaded"), Some(false)));
    assert!(detail["manifest"].is_object());
    assert!(detail["destination"].is_string());
    let rendered = serde_json::to_string(&detail).unwrap();
    assert!(!rendered.contains("synthetic-key-value"), "key must never appear in detail");
    // Access lists granted staff.
    let (status, access) = f.call("GET", &format!("{MANAGE}/{PACKAGE}/access"), ADMIN, "", None).await;
    assert_eq!(status, 200);
    assert_eq!(access["package"], PACKAGE);
    assert_eq!(access["staff"], json!([STAFF]));
    // Both work when the module is inactive.
    f.flags.active.store(false, SeqCst);
    assert_eq!(f.call("GET", &format!("{MANAGE}/{PACKAGE}/{digest}"), ADMIN, "", None).await.0, 200);
    assert_eq!(f.call("GET", &format!("{MANAGE}/{PACKAGE}/access"), ADMIN, "", None).await.0, 200);
}

/// Criterion 4. The approval of the installed version is valid for nothing else.
#[tokio::test]
async fn each_changed_part_needs_a_new_approval() {
    type Change = fn(&mut Value);
    // Each change to the manifest, with the same change to a new approval.
    let cases: [(&str, Change, Change); 5] = [
        ("one byte", |m| m["label"] = json!("CanLII researcH"), |_| {}),
        (
            "link host",
            |m| m["link_hosts"] = json!(["www.canlii.org", "other.example"]),
            |a| a["link_hosts"] = json!(["www.canlii.org", "other.example"]),
        ),
        ("operation", |m| m["actions"][0]["operation"] = json!("canlii.other"), |a| a["grants"][0]["operation"] = json!("canlii.other")),
        ("effect", |m| m["actions"][0]["effect"] = json!("write"), |a| a["grants"][0]["effect"] = json!("write")),
        (
            "action",
            |m| {
                m["actions"][0]["id"] = json!("find");
                m["pane"][2]["action"] = json!("find");
                m["pane"][3]["action"] = json!("find");
            },
            |a| a["grants"][0]["action"] = json!("find"),
        ),
    ];
    let fixtures: Value = serde_json::from_str(APPROVALS).unwrap();
    for (name, change_manifest, change_approval) in cases {
        let f = Fixture::new();
        let (digest, approval) = f.staged_ready(false).await;
        let mut manifest: Value = serde_json::from_str(fixtures["manifests"]["existing_read"].as_str().unwrap()).unwrap();
        change_manifest(&mut manifest);
        let (status, uploaded) = f.call("POST", MANAGE, ADMIN, &manifest.to_string(), None).await;
        assert_eq!(status, 201, "{name}: {uploaded}");
        let changed = uploaded["digest"].as_str().unwrap().to_owned();
        assert_ne!(changed, digest, "{name}");
        // The old approval is refused, also with only its digest corrected.
        assert_ne!(f.approve(&changed, &approval).await, 204, "{name}");
        let mut new = approval.clone();
        new["manifest_sha256"] = json!(changed);
        if name != "one byte" {
            assert_ne!(f.approve(&changed, &new).await, 204, "{name}: approval of the old values");
        }
        assert_ne!(f.enable(&changed).await, 204, "{name}: enabled without an approval");
        // The approved version stays in service.
        assert_eq!(f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await.0, 200, "{name}");
        // Only the missing approval stopped the change.
        change_approval(&mut new);
        assert_eq!(f.approve(&changed, &new).await, 204, "{name}");
        assert_eq!(f.enable(&changed).await, 204, "{name}");
    }
}

#[tokio::test]
async fn a_changed_destination_stops_calls_until_a_new_approval() {
    let f = Fixture::new();
    let (digest, mut approval) = f.staged_ready(false).await;
    let detail = format!("{MANAGE}/{PACKAGE}/{digest}");
    f.flags.moved.store(true, SeqCst);
    assert_eq!(f.call("GET", &detail, ADMIN, "", None).await.1["approval_current"], false);
    assert_eq!(f.call("GET", DISCOVER, STAFF_TOKEN, "", None).await.1, json!({"packages": []}));
    assert_eq!(f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await.0, 403);
    assert_ne!(f.enable(&digest).await, 204);
    assert_ne!(f.approve(&digest, &approval).await, 204);
    assert_eq!(f.flags.calls.load(SeqCst), 0);
    approval["backend"]["destination"] = json!(MOVED);
    assert_eq!(f.approve(&digest, &approval).await, 204);
    assert_eq!(f.enable(&digest).await, 204);
    assert_eq!(f.call("POST", ACTION, STAFF_TOKEN, REQUEST, None).await.0, 200);
}

/// This service does not run containers yet, so it approves and enables no image digest at all.
/// The contract crate tests that an approval of one image digest does not match another.
#[tokio::test]
async fn a_container_package_cannot_be_approved_or_enabled_yet() {
    let f = Fixture::new();
    f.flags.active.store(true, SeqCst);
    let fixtures: Value = serde_json::from_str(APPROVALS).unwrap();
    let raw = fixtures["manifests"]["container_read"].as_str().unwrap();
    let approval = &fixtures["reference_approvals"]["container_read"];
    let digest = f.call("POST", MANAGE, ADMIN, raw, None).await.1["digest"].as_str().unwrap().to_owned();
    assert_eq!(approval["manifest_sha256"], json!(digest));
    assert_eq!(f.approve(&digest, approval).await, 404);
    assert_eq!(f.enable(&digest).await, 404);
}

/// Criterion 5. A change after the read, and before the reply, stops the disclosure.
#[tokio::test]
async fn discovery_rechecks_everything_before_disclosure() {
    let view = format!("{DISCOVER}/{PACKAGE}");
    let sql = |db: &PathBuf, statement: &'static str| -> BeforeDisclosure {
        let db = db.clone();
        Box::new(move |_| {
            assert_eq!(rusqlite::Connection::open(db).unwrap().execute(statement, []).unwrap(), 1);
            Ok(())
        })
    };
    // Each change, then the expected status of the list and of the details.
    for (name, list, detail) in [
        ("signed out", 403, 403),
        ("module expired", 503, 503),
        ("access removed", 200, 403),
        ("disabled", 200, 403),
        ("other version enabled", 200, 404),
        ("destination changed", 200, 403),
    ] {
        for (path, expected) in [(DISCOVER, list), (view.as_str(), detail)] {
            let f = Fixture::new();
            f.staged_ready(false).await;
            let (status, before) = f.call("GET", path, STAFF_TOKEN, "", None).await;
            assert!(status == 200 && before.to_string().contains("CanLII research"), "{name}: {before}");
            let change: BeforeDisclosure = match name {
                "signed out" => Box::new(|_| Err(Failure::Denied)),
                "module expired" => Box::new(|flags| {
                    flags.active.store(false, SeqCst);
                    Ok(())
                }),
                "access removed" => sql(&f.db, "DELETE FROM access_grants"),
                "disabled" => sql(&f.db, "UPDATE installs SET state='disabled'"),
                "other version enabled" => sql(&f.db, "UPDATE installs SET epoch=epoch+1"),
                _ => Box::new(|flags| {
                    flags.moved.store(true, SeqCst);
                    Ok(())
                }),
            };
            *f.flags.before_disclosure.lock().unwrap() = Some(change);
            let (status, body) = f.call("GET", path, STAFF_TOKEN, "", None).await;
            assert!(f.flags.before_disclosure.lock().unwrap().is_none(), "{name}: no check before disclosure");
            assert_eq!(status, expected, "{name}: {path}: {body}");
            if status == 200 {
                assert_eq!(body, json!({"packages": []}), "{name}");
            }
            assert!(!body.to_string().contains("CanLII research") && !body.to_string().contains("internal.example"), "{name}: {body}");
        }
    }
}

#[tokio::test]
async fn the_list_leaves_out_only_the_plugin_that_changed() {
    let f = Fixture::new();
    let (_, mut approval) = f.staged_ready(false).await;
    let fixtures: Value = serde_json::from_str(APPROVALS).unwrap();
    let mut other: Value = serde_json::from_str(fixtures["manifests"]["existing_read"].as_str().unwrap()).unwrap();
    other["id"] = json!("firm.other");
    other["apps"] = json!(["share", "sign"]);
    let digest = f.call("POST", MANAGE, ADMIN, &other.to_string(), None).await.1["digest"].as_str().unwrap().to_owned();
    approval["package_id"] = json!("firm.other");
    approval["manifest_sha256"] = json!(digest);
    approval["backend"]["destination"] = json!(Synthetic(f.flags.clone()).destination("firm.other"));
    let path = format!("{MANAGE}/firm.other/{digest}");
    assert_eq!(f.call("PUT", &format!("{path}/approval"), ADMIN, &approval.to_string(), None).await.0, 204);
    assert_eq!(f.call("POST", &format!("{path}/enable"), ADMIN, "", None).await.0, 204);
    assert_eq!(f.call("PUT", &format!("{MANAGE}/firm.other/access/{STAFF}"), ADMIN, r#"{"allow":true}"#, None).await.0, 204);
    assert_eq!(f.call("GET", DISCOVER, STAFF_TOKEN, "", None).await.1["packages"].as_array().unwrap().len(), 2);

    let db = f.db.clone();
    *f.flags.before_disclosure.lock().unwrap() = Some(Box::new(move |_| {
        let changed = rusqlite::Connection::open(db).unwrap().execute("DELETE FROM access_grants WHERE package='firm.canlii'", []);
        assert_eq!(changed.unwrap(), 1);
        Ok(())
    }));
    let (status, body) = f.call("GET", DISCOVER, STAFF_TOKEN, "", None).await;
    assert_eq!((status, body), (200, json!({"packages": [{"package": "firm.other", "label": "CanLII research", "apps": ["share", "sign"]}]})));
}

#[tokio::test]
async fn an_empty_list_also_checks_the_module_again() {
    let f = Fixture::new();
    f.flags.active.store(true, SeqCst);
    assert_eq!(f.call("GET", DISCOVER, STAFF_TOKEN, "", None).await, (200, json!({"packages": []})));
    *f.flags.before_disclosure.lock().unwrap() = Some(Box::new(|flags| {
        flags.active.store(false, SeqCst);
        Ok(())
    }));
    assert_eq!(f.call("GET", DISCOVER, STAFF_TOKEN, "", None).await.0, 503);
}

/// An unusable body gets no different answer until the caller passes each access check.
#[tokio::test]
async fn staff_actions_check_access_before_the_body() {
    let f = Fixture::new();
    f.staged_ready(false).await;
    let confirm = format!("{ACTION}/confirm");
    let large = "x".repeat(2 * 1024 * 1024);
    for path in [ACTION, confirm.as_str()] {
        for (kind, data) in [("text/plain", REQUEST), ("application/json", large.as_str())] {
            for (token, active, expected) in [("unknown", true, 403), (OTHER_TOKEN, true, 403), (STAFF_TOKEN, false, 503), (STAFF_TOKEN, true, 400)] {
                f.flags.active.store(active, SeqCst);
                let request = Request::builder()
                    .method("POST")
                    .uri(path)
                    .header("authorization", format!("Bearer {token}"))
                    .header("content-type", kind)
                    .header("linchpin-plugin-revision", "none")
                    .body(Body::from(data.to_owned()))
                    .unwrap();
                let status = f.app.clone().oneshot(request).await.unwrap().status().as_u16();
                assert_eq!(status, expected, "{path} {kind} {token} {active}");
            }
        }
    }
    assert_eq!(f.flags.calls.load(SeqCst), 0);
    // The refused action is audited, without its contents.
    let audit = f.call("GET", "/management/v1/audit", ADMIN, "", None).await.1;
    let refused = audit["events"].as_array().unwrap().iter().filter(|event| event["decision"] == "refused_or_unavailable" && event["actor"] == STAFF);
    assert_eq!(refused.count(), 2, "{audit}");
    assert!(!audit.to_string().contains("synthetic-private-input") && !audit.to_string().contains("xxxx"));
}
