//! Draft on the External Plugins pages: the real plugin service and its real receipt files, with synthetic keys only.
use super::*;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use linchpin_app::licence::Module;
use linchpin_plugin_contract::app::AppPlugin;
use linchpin_plugins_service::{AppState as ServiceApp, receipt::ReceiptFile};
use ring::signature::{Ed25519KeyPair, KeyPair};
use std::path::{Path, PathBuf};

const HOME: &str = "/app/admin/plugins";
const AVAILABLE: &str = "/app/admin/plugins/available";
const DRAFT: &str = "/app/admin/plugins/packages/linchpin.draft";
const DRAFT_API: &str = "/management/v1/packages/linchpin.draft";
const CODE: &str = "SYNTHETIC-DRAFT-CODE";
const DEPLOYMENT: &str = "33333333-3333-4333-8333-333333333333";
const PLUGINS_LINK: &str = "href=\"/app/plugins\"";

fn key() -> Ed25519KeyPair {
    Ed25519KeyPair::from_seed_unchecked(&[73; 32]).unwrap()
}
fn public() -> [u8; 32] {
    key().public_key().as_ref().try_into().unwrap()
}
fn receipt(module: &str, revision: u64, days: i64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let payload = json!({"installation_id": DEPLOYMENT, "module": module, "revision": revision,
        "issued_at": now - 90 * 86400, "expires_at": now + days * 86400});
    let signed = format!("LM1.lm1-test.{}", URL_SAFE_NO_PAD.encode(payload.to_string()));
    format!("{signed}.{}", URL_SAFE_NO_PAD.encode(key().sign(signed.as_bytes())))
}
fn draft_manifest(version: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({"schema": 2, "type": "app", "id": "linchpin.draft", "version": version, "label": "Draft <i>", "app": "draft"}))
        .unwrap()
}
fn served_manifest(app: AppPlugin, label: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({"schema": 2, "type": "app", "id": app.package_id(), "version": "1.0.0", "label": label, "app": app.name()})).unwrap()
}
fn finance_manifest() -> Vec<u8> {
    served_manifest(AppPlugin::Finance, "Finance")
}
fn digest(version: &str) -> String {
    sha256_hex(&draft_manifest(version))
}
fn version_page(version: &str) -> String {
    format!("{DRAFT}/versions/{}", digest(version))
}

struct DraftFirm {
    external: ReceiptFile,
    draft: ReceiptFile,
    /// The version in this release; `None` when this server does not have Draft.
    shipped: Option<&'static str>,
    /// Finance or Time, when this server has it.
    served: Option<(AppPlugin, ReceiptFile)>,
}
impl DraftFirm {
    fn receipts(&self, module: ModuleId) -> &ReceiptFile {
        match module {
            ModuleId::Draft => &self.draft,
            ModuleId::Finance | ModuleId::Time => &self.served.as_ref().unwrap().1,
            _ => &self.external,
        }
    }
}
impl Boundary for DraftFirm {
    fn authenticate(&self, bearer: &str, operation: PluginOperation, _: Phase) -> Outcome<String> {
        match (operation, bearer) {
            (PluginOperation::Manage | PluginOperation::Inspect, DELEGATED) => Ok("administrator".into()),
            (PluginOperation::List | PluginOperation::Run, STAFF) => Ok(ADA.into()),
            _ => Err(Failure::Denied),
        }
    }
    fn require_active_module(&self, module: ModuleId) -> Outcome<()> {
        self.receipts(module).require_active()
    }
    fn install_receipt(&self, module: ModuleId, raw: &str) -> Outcome<()> {
        self.receipts(module).install(raw)
    }
    fn destination(&self, package: &str) -> Option<&str> {
        (package == PACKAGE).then_some(DESTINATION)
    }
    fn healthy(&self, _: &str) -> Outcome<()> {
        Ok(())
    }
    fn post(&self, _: &str, _: &[u8]) -> Outcome<(u16, Vec<u8>)> {
        panic!("no plugin call in these tests")
    }
    fn app(&self, app: AppPlugin) -> Option<ServiceApp> {
        let (raw, file) = match app {
            AppPlugin::Draft => (draft_manifest(self.shipped?), &self.draft),
            AppPlugin::Finance | AppPlugin::Time => {
                let (_, file) = self.served.as_ref().filter(|(served, _)| *served == app)?;
                (served_manifest(app, if app == AppPlugin::Time { "Time" } else { "Finance" }), file)
            }
            AppPlugin::Assistant => return None,
        };
        let signature = key().sign(&[b"linchpin-app-plugin-v1\0", raw.as_slice()].concat()).as_ref().try_into().unwrap();
        let (receipt, expires_at) = file.state_and_expiry();
        Some(ServiceApp { shipped: Some((raw, signature)), available: true, receipt, expires_at, credential: None })
    }
}

/// Records each request with its body. It can also act as a plugin service from before Draft.
struct Line {
    service: InProcess,
    old_service: bool,
    calls: Mutex<Vec<(Method, String, String)>>,
}
impl PluginForward for Line {
    fn forward(&self, request: Upstream) -> Result<Reply, ForwardError> {
        self.calls.lock().unwrap().push((request.method, request.path.clone(), String::from_utf8(request.body.to_vec()).unwrap()));
        let inventory = request.method == Method::Get && request.path == "/management/v1/packages";
        let mut reply = self.service.forward(request)?;
        if self.old_service && inventory {
            let mut body: Value = serde_json::from_slice(&reply.body).unwrap();
            body.as_object_mut().unwrap().remove("apps").unwrap();
            reply.body = body.to_string().into_bytes();
        }
        Ok(reply)
    }
}

struct Licensing(Mutex<Vec<(Module, bool)>>, Mutex<Result<String, LicenceError>>);
impl Licensing {
    fn answer(&self, module: Module, code: bool) -> Result<Receipt, LicenceError> {
        self.0.lock().unwrap().push((module, code));
        self.1.lock().unwrap().clone().map(|receipt| Receipt { receipt, revision: 1, expires_at: 1924992000 })
    }
}
impl LicenceAuthority for Licensing {
    fn activate_code(&self, _: &str) -> Result<Receipt, LicenceError> {
        panic!("bundle route called")
    }
    fn fetch(&self) -> Result<Receipt, LicenceError> {
        panic!("bundle route called")
    }
    fn activate_module(&self, module: Module, code: &str) -> Result<Receipt, LicenceError> {
        assert_eq!(code, CODE);
        self.answer(module, true)
    }
    fn fetch_module(&self, module: Module) -> Result<Receipt, LicenceError> {
        self.answer(module, false)
    }
}

struct Office {
    dir: tempfile::TempDir,
    state: AppState,
    line: Arc<Line>,
    licensing: Arc<Licensing>,
}
impl Office {
    fn new(shipped: Option<&'static str>) -> Self {
        Self::open(tempfile::tempdir().unwrap(), shipped, false)
    }
    /// A server with Finance or Time, and without Draft.
    fn served(app: AppPlugin) -> Self {
        Self::with(tempfile::tempdir().unwrap(), None, Some(app), false)
    }
    /// Starts the service on this folder, as a release update does.
    fn open(dir: tempfile::TempDir, shipped: Option<&'static str>, old_service: bool) -> Self {
        Self::with(dir, shipped, None, old_service)
    }
    fn with(dir: tempfile::TempDir, shipped: Option<&'static str>, served: Option<AppPlugin>, old_service: bool) -> Self {
        let file =
            |name: &str, module| ReceiptFile::with_module(dir.path().join(name), DEPLOYMENT.into(), [("lm1-test".into(), public())].into(), module);
        let firm = DraftFirm {
            external: file("external", ModuleId::ExternalPlugins),
            draft: file("draft", ModuleId::Draft),
            shipped,
            served: served.map(|app| (app, file(app.name(), if app == AppPlugin::Time { ModuleId::Time } else { ModuleId::Finance }))),
        };
        let service = linchpin_plugins_service::Service::open_with_app_keys(&dir.path().join("plugins.sqlite"), firm, vec![public()]).unwrap();
        let service = InProcess(linchpin_plugins_service::routes(Arc::new(service)), tokio::runtime::Handle::current());
        let line = Arc::new(Line { service, old_service, calls: Mutex::default() });
        let licensing = Arc::new(Licensing(Mutex::default(), Mutex::new(Ok(receipt("draft", 1, 300)))));
        let mut state = make_state(true);
        state.plugins = Some(Arc::new(PluginState {
            catalogue: None,
            not_activated: Default::default(),
            exchange: Arc::new(Exchange),
            staff: Some(Arc::new(StaffExchange)),
            forward: line.clone(),
        }));
        state.members = Some(Arc::new(Directory));
        state.licence = Some(Arc::new(LicenceState { authority: licensing.clone(), fingerprint: "synthetic".into(), installer: None }));
        Self { dir, state, line, licensing }
    }
    /// An active Draft that Ada can use, without External Plugins.
    async fn ready() -> Self {
        let office = Self::new(Some("1.0.0"));
        office.licence("draft", 1, 300);
        office.install("1.0.0").await;
        office.ok(&format!("{DRAFT}/access"), &format!("staff={ADA}&allow=true")).await;
        office
    }
    fn licence(&self, module: &str, revision: u64, days: i64) {
        std::fs::write(self.receipt_path(module), receipt(if module == "external" { "external_plugins" } else { module }, revision, days)).unwrap();
    }
    fn receipt_path(&self, module: &str) -> PathBuf {
        Path::new(self.dir.path()).join(module)
    }
    async fn get(&self, uri: &str) -> Seen {
        send(self.state.clone(), "GET", uri, "", None).await
    }
    async fn post(&self, uri: &str, body: &str) -> Seen {
        send(self.state.clone(), "POST", uri, body, Some(&format!("https://{HOST}"))).await
    }
    async fn ok(&self, uri: &str, body: &str) -> Seen {
        let seen = self.post(uri, body).await;
        assert_eq!(seen.status, StatusCode::OK, "{uri}: {}", seen.body);
        seen
    }
    async fn staff(&self, uri: &str) -> Seen {
        let mut state = self.state.clone();
        state.bridge = Arc::new(StaffStub);
        send(state, "GET", uri, "", None).await
    }
    async fn plugins_shown(&self) -> bool {
        self.staff("/app/profile").await.body.contains(PLUGINS_LINK)
    }
    async fn install(&self, version: &str) {
        let page = version_page(version);
        let form = approve_form(&self.get(&page).await.body);
        self.ok(&format!("{page}/install"), &form).await;
    }
    async fn draft(&self) -> String {
        let seen = self.get(DRAFT).await;
        assert_eq!(seen.status, StatusCode::OK, "{}", seen.body);
        main(&seen).to_owned()
    }
    /// The changes that the app sent to the service for Draft.
    fn changes(&self) -> usize {
        self.line.calls.lock().unwrap().iter().filter(|(method, path, _)| *method != Method::Get && path.starts_with(DRAFT_API)).count()
    }
}
fn approve_form(page: &str) -> String {
    format!("confirm={}&destination={}", encode(&hidden(page, "confirm")), encode(&hidden(page, "destination")))
}
fn main(seen: &Seen) -> &str {
    seen.body.split_once("<main").unwrap().1
}
fn contains_all(page: &str, texts: &[&str]) {
    for text in texts {
        assert!(page.contains(text), "missing {text:?} in {page}");
    }
}
fn contains_none(page: &str, texts: &[&str]) {
    for text in texts {
        assert!(!page.contains(text), "unexpected {text:?} in {page}");
    }
}

/// Points 1, 2, 3 and 4 in one run through the browser routes.
#[tokio::test]
async fn activate_review_approve_enable_give_access_disable_and_uninstall() {
    let f = Office::new(Some("1.0.0"));
    let home = f.get(HOME).await;
    contains_all(
        main(&home),
        &["Draft is not activated.", "Activate or renew Draft", "Not activated: enter an activation code to use External Plugins."],
    );
    let review = f.get(&version_page("1.0.0")).await;
    contains_all(main(&review), &["Draft is not activated.", "Not approved."]);
    contains_none(main(&review), &["Approve and install"]);

    let active = f.ok(&format!("{HOME}/draft/activate"), &format!("code={CODE}")).await;
    contains_all(
        main(&active),
        &["The current receipt was installed. Draft is active.", "Not activated: enter an activation code to use External Plugins."],
    );
    contains_none(&active.body, &[CODE, &receipt("draft", 1, 300)]);
    assert_eq!(*f.licensing.0.lock().unwrap(), [(Module::Draft, true)]);
    assert!(f.receipt_path("draft").exists() && !f.receipt_path("external").exists());

    let available = f.get(AVAILABLE).await;
    contains_all(
        main(&available),
        &[&version_page("1.0.0"), "Draft &lt;i&gt;</a>", "<div>Version 1.0.0</div>", "Needs approval", "No uploaded versions are waiting."],
    );
    let review = f.get(&version_page("1.0.0")).await;
    contains_all(
        main(&review),
        &[
            "Draft &lt;i&gt;",
            "<dt>Version</dt><dd>1.0.0</dd>",
            &digest("1.0.0"),
            "made and signed by Linchpin",
            "Staff use Draft to prepare court documents in the browser.",
            "No staff have access by default.",
        ],
    );
    contains_none(main(&review), &["<i>", "Destination", "<dt>Keys", "h-actions", "hosts", "private upload"]);

    let form = approve_form(&review.body);
    let install = format!("{}/install", version_page("1.0.0"));
    contains_all(main(&f.ok(&install, &form).await), &["Draft &lt;i&gt; is installed.", "</svg>Ready</span></dd>"]);
    let sent = f.line.calls.lock().unwrap().iter().find(|(method, path, _)| *method == Method::Put && path.ends_with("/approval")).unwrap().2.clone();
    assert_eq!(
        serde_json::from_str::<Value>(&sent).unwrap(),
        json!({"schema": 1, "type": "app", "package_id": "linchpin.draft", "manifest_sha256": digest("1.0.0")})
    );
    assert_eq!(f.post(&install, &form).await.status, StatusCode::FORBIDDEN, "a confirmation works once");

    let page = f.draft().await;
    contains_all(&page, &["</svg>Ready</span></dd>", "Give access to Ada &lt;b&gt;", "Disable", "Uninstall"]);
    contains_none(&page, &["Remove access for", "h-keys", "Destination", "Status not available"]);
    f.ok(&format!("{DRAFT}/access"), &format!("staff={ADA}&allow=true")).await;
    contains_all(&f.draft().await, &["Remove access for Ada &lt;b&gt;", "Give access to Bo"]);
    contains_all(main(&f.get(HOME).await), &["Draft &lt;i&gt;</a><div>Version 1.0.0</div>", "</svg>Ready</span></td>"]);
    contains_all(main(&f.get(AVAILABLE).await), &["Draft is installed.", "Open Draft"]);

    contains_all(main(&f.ok(&format!("{DRAFT}/disable"), "").await), &["Drafts, approval and staff access are kept."]);
    contains_all(&f.draft().await, &["</svg>Disabled</span></dd>", "Enable this version", "Remove access for Ada"]);
    f.ok(&format!("{}/enable", version_page("1.0.0")), "").await;

    let question = f.ok(&format!("{DRAFT}/uninstall"), "").await;
    contains_all(main(&question), &["The drafts stay saved on your server.", "This removes all staff access"]);
    contains_none(main(&question), &["saved keys"]);
    let done = f.ok(&format!("{DRAFT}/uninstall/confirm"), &format!("confirm={}", hidden(&question.body, "confirm"))).await;
    contains_all(main(&done), &["Uninstalled Draft.", "The drafts stay saved on your server."]);
    // Installing it again gives nobody access.
    f.ok(&format!("{}/enable", version_page("1.0.0")), "").await;
    contains_none(&f.draft().await, &["Remove access for"]);
}

#[tokio::test]
async fn draft_admin_can_grant_and_revoke_template_publishing_separately() {
    let f = Office::ready().await;
    let path = format!("{DRAFT}/publishers");
    let grant = format!("staff={ADA}&allow=true");
    let revoke = format!("staff={ADA}");
    let page = f.draft().await;
    assert_eq!(page.matches("name=\"allow\" value=\"true\" aria-label=\"Publishes templates").count(), 1, "{page}");
    contains_all(&page, &["Publishes templates: Ada &lt;b&gt;"]);
    contains_none(&page, &["name=\"allow\" value=\"true\" aria-label=\"Publishes templates: Bo"]);

    let changes = f.changes();
    let mut staff = f.state.clone();
    staff.bridge = Arc::new(StaffStub);
    let origin = format!("https://{HOST}");
    assert_eq!(send(staff, "POST", &path, &grant, Some(&origin)).await.status, StatusCode::FORBIDDEN);
    assert_eq!(send(f.state.clone(), "POST", &path, &grant, Some("https://evil.invalid")).await.status, StatusCode::FORBIDDEN);
    assert_eq!(f.post("/app/admin/plugins/packages/linchpin.finance/publishers", &grant).await.status, StatusCode::NOT_FOUND);
    assert_eq!(f.changes(), changes);

    let checked = " checked> Publishes templates";
    contains_none(&page, &[checked]);
    let given = f.ok(&path, &grant).await;
    contains_all(main(&given), &["Template publishing access given.", checked, "Remove access for Ada"]);
    let removed = f.ok(&path, &revoke).await;
    contains_all(main(&removed), &["Template publishing access removed.", "Remove access for Ada"]);
    contains_none(main(&removed), &[checked]);
}

/// Points 1 and 3: the new routes have the same checks as the others.
#[tokio::test]
async fn draft_activation_checks_the_person_origin_form_and_service_first() {
    let f = Office::new(Some("1.0.0"));
    for action in ["activate", "receipt"] {
        let path = format!("{HOME}/draft/{action}");
        let mut staff = f.state.clone();
        staff.bridge = Arc::new(StaffStub);
        let body = if action == "activate" { format!("code={CODE}") } else { String::new() };
        assert_eq!(send(staff, "POST", &path, &body, Some(&format!("https://{HOST}"))).await.status, StatusCode::FORBIDDEN);
        for origin in [None, Some("https://evil.invalid"), Some("null")] {
            assert_eq!(send(f.state.clone(), "POST", &path, &body, origin).await.status, StatusCode::FORBIDDEN);
        }
        assert!(f.line.calls.lock().unwrap().is_empty());
        assert_eq!(f.post(&path, "code=a&extra=b").await.status, StatusCode::BAD_REQUEST);
    }
    assert!(f.licensing.0.lock().unwrap().is_empty());
    // A lost licensing answer keeps the state, and a fetch recovers it.
    *f.licensing.1.lock().unwrap() = Err(LicenceError::Unavailable);
    let lost = f.post(&format!("{HOME}/draft/activate"), &format!("code={CODE}")).await;
    contains_all(main(&lost), &["The code may already be used."]);
    // The service refuses the receipt of the other module.
    *f.licensing.1.lock().unwrap() = Ok(receipt("external_plugins", 1, 300));
    let wrong = f.post(&format!("{HOME}/draft/receipt"), "").await;
    assert_eq!(wrong.status, StatusCode::SERVICE_UNAVAILABLE);
    contains_all(main(&wrong), &["The plugin service refused the receipt."]);
    assert!(!f.receipt_path("draft").exists() && !f.receipt_path("external").exists());
    *f.licensing.1.lock().unwrap() = Ok(receipt("draft", 1, 300));
    f.ok(&format!("{HOME}/draft/receipt"), "").await;
    assert_eq!(*f.licensing.0.lock().unwrap().last().unwrap(), (Module::Draft, false));
    assert!(f.receipt_path("draft").exists());
}

/// Point 5: each licence changes its own part only.
#[tokio::test]
async fn draft_replies_do_not_change_the_navigation_for_other_plugins() {
    // External Plugins is active and Draft has no licence.
    let f = Office::new(Some("1.0.0"));
    f.licence("external", 1, 300);
    f.get(HOME).await;
    assert!(f.plugins_shown().await);
    let refused = f.post(&format!("{}/enable", version_page("1.0.0")), "").await;
    assert_eq!(refused.status, StatusCode::SERVICE_UNAVAILABLE);
    contains_all(main(&refused), &["Draft has no current licence. Nothing was changed."]);
    contains_none(main(&refused), &["External Plugins has no current activation"]);
    assert!(f.plugins_shown().await, "a Draft refusal must not hide Plugins");

    // The reverse: Draft is active and External Plugins has no licence.
    let f = Office::ready().await;
    f.get(HOME).await;
    assert!(!f.plugins_shown().await);
    f.licence("draft", 1, -1);
    // Expired: the service refuses new access with `module_inactive`.
    let refused = f.post(&format!("{DRAFT}/access"), &format!("staff={}&allow=true", "b".repeat(32))).await;
    contains_all(main(&refused), &["Draft has no current licence."]);
    assert!(!f.plugins_shown().await, "a Draft refusal must not show Plugins");
    *f.licensing.1.lock().unwrap() = Ok(receipt("draft", 2, 300));
    let calls = f.line.calls.lock().unwrap().len();
    f.ok(&format!("{HOME}/draft/activate"), &format!("code={CODE}")).await;
    assert!(f.line.calls.lock().unwrap().len() > calls);
    assert!(!f.plugins_shown().await, "a Draft receipt must not show Plugins");
    // A plugin refusal does not change the Draft page.
    assert_eq!(
        f.post(&format!("{HOME}/upload"), &format!("manifest={}", encode(&manifest().to_string()))).await.status,
        StatusCode::SERVICE_UNAVAILABLE
    );
    contains_all(&f.draft().await, &["</svg>Ready</span></dd>"]);
}

/// A receipt install without an inventory read after it, so only the install itself can change the navigation.
struct NoInventoryAfterInstall(Arc<Line>, AtomicBool);
impl PluginForward for NoInventoryAfterInstall {
    fn forward(&self, request: Upstream) -> Result<Reply, ForwardError> {
        if self.1.load(SeqCst) {
            return Err(ForwardError::NotSent);
        }
        if request.method == Method::Put {
            self.1.store(true, SeqCst);
        }
        self.0.forward(request)
    }
}

#[tokio::test]
async fn a_draft_receipt_install_says_nothing_about_external_plugins() {
    let mut f = Office::new(Some("1.0.0"));
    let plugins = f.state.plugins.as_ref().unwrap();
    f.state.plugins = Some(Arc::new(PluginState {
        catalogue: None,
        not_activated: Default::default(),
        exchange: plugins.exchange.clone(),
        staff: plugins.staff.clone(),
        forward: Arc::new(NoInventoryAfterInstall(f.line.clone(), AtomicBool::new(false))),
    }));
    f.get(HOME).await;
    assert!(!f.plugins_shown().await);
    let installed = f.ok(&format!("{HOME}/draft/activate"), &format!("code={CODE}")).await;
    contains_all(main(&installed), &["Draft is active."]);
    assert!(!f.plugins_shown().await);
}

/// A service that lists Draft to staff by mistake.
struct ListsDraft(Arc<Line>);
impl PluginForward for ListsDraft {
    fn forward(&self, request: Upstream) -> Result<Reply, ForwardError> {
        if request.path != "/staff/v1/plugins" {
            return self.0.forward(request);
        }
        let body = json!({"packages": [{"package": "linchpin.draft", "label": "Draft"}, {"package": "firm.demo", "label": "Demo"}]});
        Ok(Reply { status: 200, body: body.to_string().into_bytes() })
    }
}

#[tokio::test]
async fn staff_do_not_get_draft_as_a_plugin_to_run() {
    let mut f = Office::ready().await;
    f.licence("external", 1, 300);
    contains_all(main(&f.staff("/app/plugins").await), &["You cannot use any plugins yet."]);
    let before = f.line.calls.lock().unwrap().len();
    assert_eq!(f.staff("/app/plugins/linchpin.draft").await.status, StatusCode::NOT_FOUND);
    assert_eq!(f.line.calls.lock().unwrap().len(), before);
    let plugins = f.state.plugins.as_ref().unwrap();
    f.state.plugins = Some(Arc::new(PluginState {
        catalogue: None,
        not_activated: Default::default(),
        exchange: plugins.exchange.clone(),
        staff: plugins.staff.clone(),
        forward: Arc::new(ListsDraft(f.line.clone())),
    }));
    let list = f.staff("/app/plugins").await;
    contains_all(main(&list), &["/app/plugins/firm.demo"]);
    contains_none(main(&list), &["linchpin.draft"]);
}

/// Point 6.
#[tokio::test]
async fn after_expiry_admin_explains_the_limits_and_can_disable_remove_access_and_renew() {
    let f = Office::ready().await;
    f.licence("draft", 1, -1);
    let limits =
        "The Draft licence has expired. Staff with access can still open, download, delete and recover drafts. They cannot create or change drafts.";
    contains_all(main(&f.get(HOME).await), &[limits, "Renew the Draft licence", "Limited: licence expired", "Activate or renew Draft"]);
    let page = f.draft().await;
    contains_all(&page, &[limits, "Remove access for Ada", "Disable", "Uninstall", "You need a current licence to enable or install Draft again."]);
    contains_none(&page, &["Give access to"]);
    f.ok(&format!("{DRAFT}/access"), &format!("staff={ADA}&allow=false")).await;
    contains_none(&f.draft().await, &["Remove access for Ada"]);
    f.ok(&format!("{DRAFT}/disable"), "").await;
    let page = f.draft().await;
    contains_all(&page, &["The Draft licence has expired.", "</svg>Disabled</span></dd>"]);
    contains_none(&page, &["can still open", "Enable this version"]);
    // Renewal with a new code.
    *f.licensing.1.lock().unwrap() = Ok(receipt("draft", 2, 300));
    f.ok(&format!("{HOME}/draft/activate"), &format!("code={CODE}")).await;
    contains_all(&f.draft().await, &["Enable this version", "Give access to Ada"]);
}

#[tokio::test]
async fn an_unreadable_draft_licence_does_not_promise_that_drafts_open() {
    let f = Office::ready().await;
    std::fs::write(f.receipt_path("draft"), "damaged").unwrap();
    let page = f.draft().await;
    contains_all(&page, &["The Draft licence could not be checked.", "Limited: licence not checked", "Staff cannot create or change drafts."]);
    contains_none(&page, &["can still open", "Give access to"]);
}

/// ADR 0026: a release update must not lock a firm out of its drafts, also after expiry.
#[tokio::test]
async fn a_new_release_asks_for_approval_and_keeps_staff_access_also_after_expiry() {
    let f = Office::ready().await;
    f.licence("draft", 1, -1);
    let Office { dir, .. } = f;
    let f = Office::open(dir, Some("1.1.0"), false);
    contains_all(main(&f.get(HOME).await), &["New version needs approval"]);
    let page = f.draft().await;
    contains_all(&page, &["Staff cannot open drafts until you approve and enable version 1.1.0.", &version_page("1.1.0")]);
    contains_none(&page, &["can still open", &version_page("1.0.0"), "could not be read"]);
    contains_all(main(&f.get(AVAILABLE).await), &["New version", &version_page("1.1.0")]);
    let review = f.get(&version_page("1.1.0")).await;
    contains_none(main(&review), &["can still open"]);
    let form = approve_form(&review.body);
    contains_all(main(&review), &["Drafts and staff access are kept."]);
    contains_none(main(&review), &["name=\"staff\""]);
    f.ok(&format!("{}/install", version_page("1.1.0")), &form).await;
    contains_all(&f.draft().await, &["<dt>Version</dt><dd>1.1.0</dd>", "can still open", "Remove access for Ada"]);
}

/// The service stopped during an uninstall. A new release must not offer its version before the uninstall is finished.
#[tokio::test]
async fn an_unfinished_uninstall_is_shown_also_after_a_new_release() {
    let f = Office::ready().await;
    std::fs::remove_dir_all(f.dir.path().join("plugin-keys")).unwrap();
    std::fs::write(f.dir.path().join("plugin-keys"), "not a folder").unwrap();
    let confirm = hidden(&f.ok(&format!("{DRAFT}/uninstall"), "").await.body, "confirm");
    let failed = f.post(&format!("{DRAFT}/uninstall/confirm"), &format!("confirm={confirm}")).await;
    assert_eq!(failed.status, StatusCode::SERVICE_UNAVAILABLE);
    contains_all(&f.draft().await, &["Uninstall not finished", "Uninstall it again to finish."]);
    let Office { dir, .. } = f;
    std::fs::remove_file(dir.path().join("plugin-keys")).unwrap();
    let f = Office::open(dir, Some("1.1.0"), false);
    contains_all(main(&f.get(HOME).await), &["Uninstall not finished"]);
    let page = f.draft().await;
    contains_all(&page, &["Uninstall not finished", "Uninstall it again to finish."]);
    contains_none(&page, &["until you approve and enable", "Give access to"]);
    contains_none(main(&f.get(&version_page("1.1.0")).await), &["Approve and install"]);
}

/// A first approval needs a current licence. The page sends nothing.
#[tokio::test]
async fn no_first_approval_without_a_current_licence() {
    let f = Office::new(Some("1.0.0"));
    f.licence("draft", 1, 300);
    let form = approve_form(&f.get(&version_page("1.0.0")).await.body);
    f.licence("draft", 1, -1);
    let refused = f.post(&format!("{}/install", version_page("1.0.0")), &form).await;
    assert_eq!(refused.status, StatusCode::SERVICE_UNAVAILABLE);
    contains_all(main(&refused), &["The Draft licence has expired."]);
    contains_none(main(&refused), &["can still open"]);
    assert_eq!(f.changes(), 0);
}

/// Point 7.
#[tokio::test]
async fn an_older_service_or_a_firm_without_draft_has_no_draft_part() {
    let older = Office::open(tempfile::tempdir().unwrap(), Some("1.0.0"), true);
    for f in [Office::new(None), older] {
        f.licence("external", 1, 300);
        for path in [HOME, AVAILABLE] {
            let seen = f.get(path).await;
            assert_eq!(seen.status, StatusCode::OK);
            contains_none(main(&seen), &["Draft", "linchpin.draft"]);
        }
        for path in [DRAFT.to_owned(), version_page("1.0.0")] {
            assert_eq!(f.get(&path).await.status, StatusCode::NOT_FOUND);
        }
        for (action, body) in [("activate", format!("code={CODE}")), ("receipt", String::new())] {
            let seen = f.post(&format!("{HOME}/draft/{action}"), &body).await;
            assert_eq!(seen.status, StatusCode::NOT_FOUND);
            contains_all(main(&seen), &["Draft is not set up on this server. Nothing was changed."]);
        }
        assert!(f.licensing.0.lock().unwrap().is_empty(), "no code is spent");
        // Ordinary plugins still work.
        let uploaded = f.post(&format!("{HOME}/upload"), &format!("manifest={}", encode(&manifest().to_string()))).await;
        assert_eq!(uploaded.status, StatusCode::SEE_OTHER, "{}", uploaded.body);
        contains_all(main(&f.get(AVAILABLE).await), &["firm.demo", "Needs approval"]);
        assert!(f.plugins_shown().await);
    }
}

/// Finance has the same pages as Draft, with its own licence and its own words.
#[tokio::test]
async fn finance_is_activated_approved_and_given_to_staff_like_draft() {
    let f = Office::served(AppPlugin::Finance);
    let package = "/app/admin/plugins/packages/linchpin.finance";
    let version = format!("{package}/versions/{}", sha256_hex(&finance_manifest()));
    let home = f.get(HOME).await;
    contains_all(main(&home), &["Finance is not activated.", "Activate or renew Finance", "Finance has its own licence."]);
    contains_none(main(&home), &["Draft"]);
    contains_all(
        main(&f.get(AVAILABLE).await),
        &["Finance is a separate download for a firm with a licence. Staff use it to keep the books of the firm.", &version],
    );

    // The service refuses the receipt of another module.
    *f.licensing.1.lock().unwrap() = Ok(receipt("draft", 1, 300));
    contains_all(main(&f.post(&format!("{HOME}/finance/receipt"), "").await), &["The plugin service refused the receipt."]);
    *f.licensing.1.lock().unwrap() = Ok(receipt("finance", 1, 300));
    let active = f.ok(&format!("{HOME}/finance/activate"), &format!("code={CODE}")).await;
    contains_all(main(&active), &["The current receipt was installed. Finance is active."]);
    assert_eq!(*f.licensing.0.lock().unwrap(), [(Module::Finance, false), (Module::Finance, true)]);
    assert!(f.receipt_path("finance").exists() && !f.receipt_path("draft").exists());

    let review = f.get(&version).await;
    contains_all(main(&review), &["Staff use Finance to keep the books of the firm in the browser.", "made and signed by Linchpin"]);
    let installed = f.ok(&format!("{version}/install"), &approve_form(&review.body)).await;
    contains_all(main(&installed), &["Finance is installed.", "</svg>Ready</span></dd>"]);
    f.ok(&format!("{package}/access"), &format!("staff={ADA}&allow=true")).await;
    contains_all(main(&f.get(package).await), &["</svg>Ready</span></dd>", "Remove access for Ada"]);

    // After the last day of the licence, staff can still read the books.
    f.licence("finance", 2, -1);
    let page = f.get(package).await;
    contains_all(
        main(&page),
        &[
            "The Finance licence has expired. Staff with access can still view and print the books. They cannot change them.",
            "If you disable or uninstall Finance now, staff cannot open the books.",
        ],
    );
    contains_none(main(&page), &["raft"]);
    contains_all(main(&f.ok(&format!("{package}/disable"), "").await), &["The books, approval and staff access are kept."]);
    let refused = f.post(&format!("{version}/enable"), "").await;
    contains_all(main(&refused), &["Finance has no current licence. Nothing was changed."]);
    let question = f.ok(&format!("{package}/uninstall"), "").await;
    contains_all(main(&question), &["so staff cannot open the books. The books stay saved on your server.", "Uninstall Finance"]);
    let done = f.ok(&format!("{package}/uninstall/confirm"), &format!("confirm={}", hidden(&question.body, "confirm"))).await;
    contains_all(main(&done), &["Uninstalled Finance. All staff access was removed. The books stay saved on your server."]);

    // A server without Finance does not know it.
    let none = Office::new(None);
    assert_eq!(none.post(&format!("{HOME}/finance/activate"), &format!("code={CODE}")).await.status, StatusCode::NOT_FOUND);
    assert_eq!(none.get(package).await.status, StatusCode::NOT_FOUND);
}

/// Time has its own licence, and staff can still finish a timer after its last day.
#[tokio::test]
async fn time_is_activated_approved_and_given_to_staff() {
    let f = Office::served(AppPlugin::Time);
    let package = "/app/admin/plugins/packages/linchpin.time";
    let version = format!("{package}/versions/{}", sha256_hex(&served_manifest(AppPlugin::Time, "Time")));
    *f.licensing.1.lock().unwrap() = Ok(receipt("time", 1, 300));
    f.ok(&format!("{HOME}/time/activate"), &format!("code={CODE}")).await;
    contains_all(main(&f.post(&format!("{HOME}/time/receipt"), "").await), &["Time is active."]);
    assert_eq!(*f.licensing.0.lock().unwrap(), [(Module::Time, true), (Module::Time, false)]);
    let review = f.get(&version).await;
    contains_all(main(&review), &["Each person sees only their own time.", "give them access to a company in Time."]);
    f.ok(&format!("{version}/install"), &approve_form(&review.body)).await;
    f.ok(&format!("{package}/access"), &format!("staff={ADA}&allow=true")).await;
    f.licence("time", 2, -1);
    contains_all(
        main(&f.get(package).await),
        &["The Time licence has expired. Staff with access can still view and export their time, and stop a timer."],
    );
}
