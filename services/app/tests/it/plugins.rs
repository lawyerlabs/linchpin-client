//! External Plugins admin pages. No network; synthetic keys and data only.

use super::*;
use axum::body::to_bytes;
use linchpin_app::people::Members;
use linchpin_app::plugins::{PluginExchange, PluginForward, Upstream};
use linchpin_app::router::PluginState;
use linchpin_app::share::{ForwardError, Method, Reply};
use linchpin_auth_client::members::{Member, MemberLink, MemberPasskey};
use linchpin_plugin_contract::{approval::check_approval, sha256_hex};
use serde_json::{Value, json};
use std::sync::Mutex;

const VECTORS: &str = include_str!("../../../../linchpin/contracts/firm-apps/fixtures/external-plugins/approval-vectors.json");
pub const KEY: &str = "FAKE-KEY-12345";
/// The plugin service accepts only 64 lowercase hex characters.
pub const DELEGATED: &str = "abababababababababababababababababababababababababababababababab";
const PACKAGE: &str = "firm.canlii";
const DESTINATION: &str = "https://canlii.internal.example/v1/action";
pub const ADA: &str = "11111111111111111111111111111111";
const BO: &str = "22222222222222222222222222222222";
const GONE: &str = "33333333333333333333333333333333";
const BASE: &str = "/app/admin/plugins/packages/firm.canlii";
const NOT_OFFERED: &str = "Install, enable, key changes and new access are not offered.";

fn low() -> String {
    "1".repeat(64)
}
fn high() -> String {
    "f".repeat(64)
}
fn raw(name: &str) -> String {
    serde_json::from_str::<Value>(VECTORS).unwrap()["manifests"][name].as_str().unwrap().to_owned()
}
/// The words of the status on the page of a package.
pub fn status_of(page: &str) -> &str {
    let (_, rest) = page.split_once("<dt>Status</dt><dd><span class=\"state\"").expect("a status");
    rest.split_once("</svg>").unwrap().1.split_once("</span></dd>").unwrap().0
}

/// The end of a status label in a list: an icon, and then exactly these words.
pub fn label(words: &str) -> String {
    format!("</svg>{words}</span></td>")
}

fn manifest() -> Value {
    serde_json::from_str(&raw("existing_read")).unwrap()
}

pub struct Exchange;
impl PluginExchange for Exchange {
    fn delegate(&self, session: Secret) -> AuthResult<Secret> {
        assert_eq!(session.expose(), SESSION);
        Ok(Secret::from_string(DELEGATED.into()))
    }
}

/// Answers with the service's shapes. Each field is one condition a test can change.
struct Fake {
    activation: &'static str,
    /// `(digest, state)` for `PACKAGE`, in the service's order.
    versions: Vec<(String, &'static str)>,
    manifest: Value,
    destination: Option<&'static str>,
    approval_current: bool,
    uninstall_pending: bool,
    key: &'static str,
    access: Vec<&'static str>,
    /// Reads whose path ends with one of these fail.
    unreadable: Vec<&'static str>,
    /// Error code for every change.
    refuse: Option<(u16, &'static str)>,
    lost: Option<fn() -> ForwardError>,
}

impl Default for Fake {
    fn default() -> Self {
        Self {
            activation: "active",
            versions: vec![(low(), "ready")],
            manifest: manifest(),
            destination: Some(DESTINATION),
            approval_current: true,
            uninstall_pending: false,
            key: "configured",
            access: vec![ADA],
            unreadable: vec![],
            refuse: None,
            lost: None,
        }
    }
}

/// Everything that this test process logs, at every level.
pub fn logs() -> &'static Mutex<String> {
    struct Capture;
    static TEXT: Mutex<String> = Mutex::new(String::new());
    static INSTALL: std::sync::Once = std::sync::Once::new();
    impl log::Log for Capture {
        fn enabled(&self, _: &log::Metadata) -> bool {
            true
        }
        fn log(&self, record: &log::Record) {
            TEXT.lock().unwrap().push_str(&format!("{}\n", record.args()));
        }
        fn flush(&self) {}
    }
    INSTALL.call_once(|| {
        log::set_logger(&Capture).unwrap();
        log::set_max_level(log::LevelFilter::Trace);
    });
    &TEXT
}

#[derive(Default)]
struct Service {
    fake: Mutex<Fake>,
    calls: Mutex<Vec<(Method, String, String)>>,
}

impl Service {
    fn new(fake: Fake) -> Arc<Self> {
        Arc::new(Self { fake: Mutex::new(fake), calls: Mutex::default() })
    }
    fn calls(&self) -> usize {
        self.calls.lock().unwrap().len()
    }
    fn changes(&self) -> Vec<(Method, String, String)> {
        self.calls.lock().unwrap().iter().filter(|(method, ..)| *method != Method::Get).cloned().collect()
    }
}

impl PluginForward for Service {
    fn forward(&self, request: Upstream) -> Result<Reply, ForwardError> {
        assert_eq!(request.bearer, DELEGATED);
        assert_eq!(request.content_type, "application/json");
        self.calls.lock().unwrap().push((request.method, request.path.clone(), String::from_utf8(request.body.to_vec()).unwrap()));
        let fake = self.fake.lock().unwrap();
        let reply = |status: u16, value: Value| Ok(Reply { status, body: value.to_string().into_bytes() });
        let error = |status: u16, code: &str| reply(status, json!({"version": 2, "error": {"code": code}}));
        if request.method != Method::Get {
            if let Some(lost) = fake.lost {
                return Err(lost());
            }
            return match fake.refuse {
                Some((status, code)) => error(status, code),
                None if request.path == "/management/v1/packages" => reply(201, json!({"package": PACKAGE, "digest": sha256_hex(&request.body)})),
                None => Ok(Reply { status: 204, body: vec![] }),
            };
        }
        if fake.unreadable.iter().any(|end| request.path.ends_with(end)) {
            return error(503, "unavailable");
        }
        if request.path == "/management/v1/audit" {
            return reply(200, json!({"events": [{"time": 1, "actor": ADA, "package": PACKAGE, "digest": low(), "decision": "ready"}]}));
        }
        if request.path == "/staff/v1/plugins" {
            return reply(200, json!({"packages": [{"package": PACKAGE, "label": "Synthetic staff plugin"}]}));
        }
        let rest = request.path.strip_prefix("/management/v1/packages").unwrap();
        match rest.strip_prefix("/firm.canlii/") {
            None if rest.is_empty() => {
                let packages = fake.versions.iter().map(|(digest, state)| json!({"package": PACKAGE, "digest": digest, "state": state}));
                reply(200, json!({"activation": fake.activation, "packages": packages.collect::<Vec<_>>()}))
            }
            Some("keys") => reply(200, json!({"package": PACKAGE, "keys": [{"id": "api_key", "status": fake.key}]})),
            Some("access") => reply(200, json!({"package": PACKAGE, "staff": fake.access})),
            Some(digest) => match fake.versions.iter().find(|(known, _)| known == digest) {
                Some((_, state)) => reply(
                    200,
                    json!({"package": PACKAGE, "digest": digest, "manifest": fake.manifest, "destination": fake.destination,
                           "state": state, "approval_current": fake.approval_current, "uninstall_pending": fake.uninstall_pending}),
                ),
                None => error(404, "not_found"),
            },
            None => error(404, "not_found"),
        }
    }
}

pub struct Directory;
impl Members for Directory {
    fn list(&self, _: &Secret) -> AuthResult<Vec<Member>> {
        let member = |id: &str, name: &str| Member {
            id: id.into(),
            email: format!("{}@example.invalid", &id[..1]),
            display_name: name.into(),
            is_admin: false,
            active: true,
            created_at: 0,
        };
        Ok(vec![member(ADA, "Ada <b>"), member(BO, "Bo")])
    }
    fn add(&self, _: &Secret, _: &str, _: &str, _: bool) -> AuthResult<String> {
        unreachable!()
    }
    fn set_active(&self, _: &Secret, _: &str, _: bool) -> AuthResult<()> {
        unreachable!()
    }
    fn set_admin(&self, _: &Secret, _: &str, _: bool) -> AuthResult<()> {
        unreachable!()
    }
    fn recovery(&self, _: &Secret, _: &str) -> AuthResult<Secret> {
        unreachable!()
    }
    fn links(&self, _: &Secret, _: &str) -> AuthResult<Vec<MemberLink>> {
        unreachable!()
    }
    fn grant_link(&self, _: &Secret, _: &str, _: &str) -> AuthResult<()> {
        unreachable!()
    }
    fn revoke_link(&self, _: &Secret, _: &str, _: &str) -> AuthResult<()> {
        unreachable!()
    }
    fn draft_links(&self, _: &Secret, _: &str) -> AuthResult<Vec<MemberLink>> {
        unreachable!()
    }
    fn grant_draft_link(&self, _: &Secret, _: &str, _: &str) -> AuthResult<()> {
        unreachable!()
    }
    fn revoke_draft_link(&self, _: &Secret, _: &str, _: &str) -> AuthResult<()> {
        unreachable!()
    }
    fn passkeys(&self, _: &Secret, _: &str) -> AuthResult<Vec<MemberPasskey>> {
        unreachable!()
    }
    fn remove_passkey(&self, _: &Secret, _: &str) -> AuthResult<()> {
        unreachable!()
    }
    fn strict_new_device(&self, _: &Secret) -> AuthResult<bool> {
        unreachable!()
    }
    fn set_strict_new_device(&self, _: &Secret, _: bool) -> AuthResult<()> {
        unreachable!()
    }
}

fn app(forward: Arc<dyn PluginForward>) -> AppState {
    let mut state = make_state(true);
    state.plugins =
        Some(Arc::new(PluginState { catalogue: None, not_activated: Default::default(), exchange: Arc::new(Exchange), staff: None, forward }));
    state.members = Some(Arc::new(Directory));
    state
}

pub struct Seen {
    pub status: StatusCode,
    pub body: String,
    pub headers: String,
}

pub async fn send(state: AppState, method: &str, uri: &str, body: &str, origin: Option<&str>) -> Seen {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::HOST, HOST)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::COOKIE, format!("__Host-auth-session={SESSION}"));
    if let Some(origin) = origin {
        request = request.header(header::ORIGIN, origin);
    }
    let response = routes(state).oneshot(request.body(Body::from(body.to_owned())).unwrap()).await.unwrap();
    let (status, headers) = (response.status(), format!("{:?}", response.headers()));
    let body = String::from_utf8(to_bytes(response.into_body(), 1 << 20).await.unwrap().to_vec()).unwrap();
    Seen { status, body, headers }
}

async fn get_page(service: &Arc<Service>, uri: &str) -> Seen {
    send(app(service.clone()), "GET", uri, "", None).await
}

async fn submit(service: &Arc<Service>, uri: &str, body: &str) -> Seen {
    send(app(service.clone()), "POST", uri, body, Some(&format!("https://{HOST}"))).await
}

pub fn encode(value: &str) -> String {
    value.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

pub fn hidden(body: &str, name: &str) -> String {
    let start = format!("name=\"{name}\" value=\"");
    let rest = &body[body.find(&start).unwrap_or_else(|| panic!("no {name} in {body}")) + start.len()..];
    rest[..rest.find('"').unwrap()].to_owned()
}

fn version(digest: &str) -> String {
    format!("{BASE}/versions/{digest}")
}

/// Every route: method, path with the given values, and a valid body.
fn every_route(package: &str, digest: &str, secret: &str) -> Vec<(&'static str, String, String)> {
    let base = format!("/app/admin/plugins/packages/{package}");
    let post = |path: String, body: String| ("POST", path, body);
    vec![
        ("GET", "/app/admin/plugins".into(), String::new()),
        ("GET", "/app/admin/plugins/available".into(), String::new()),
        ("GET", "/app/admin/plugins/upload".into(), String::new()),
        ("GET", "/app/admin/plugins/audit".into(), String::new()),
        post("/app/admin/plugins/activate".into(), "code=synthetic".into()),
        post("/app/admin/plugins/receipt".into(), String::new()),
        post("/app/admin/plugins/draft/activate".into(), "code=synthetic".into()),
        post("/app/admin/plugins/draft/receipt".into(), String::new()),
        post("/app/admin/plugins/upload".into(), format!("manifest={}", encode(&raw("existing_read")))),
        post("/app/admin/plugins/catalogue/add".into(), format!("digest={}", low())),
        ("GET", base.clone(), String::new()),
        ("GET", format!("{base}/versions/{digest}"), String::new()),
        post(format!("{base}/versions/{digest}/install"), format!("confirm=x&destination={}", encode(DESTINATION))),
        post(format!("{base}/versions/{digest}/enable"), String::new()),
        post(format!("{base}/versions/{digest}/revoke"), String::new()),
        post(format!("{base}/versions/{digest}/revoke/confirm"), "confirm=x".into()),
        post(format!("{base}/disable"), String::new()),
        post(format!("{base}/uninstall"), String::new()),
        post(format!("{base}/uninstall/confirm"), "confirm=x".into()),
        post(format!("{base}/access"), format!("staff={ADA}&allow=true")),
        post(format!("{base}/keys/{secret}"), format!("value={KEY}")),
        post(format!("{base}/keys/{secret}/delete"), String::new()),
        post(format!("{base}/keys/{secret}/delete/confirm"), "confirm=x".into()),
    ]
}

#[tokio::test]
async fn every_route_needs_an_administrator() {
    let service = Service::new(Fake::default());
    let same = format!("https://{HOST}");
    // Bad path values too: the administrator check is first.
    for digest in [low(), "bad".into()] {
        for (method, path, body) in every_route(PACKAGE, &digest, "api_key") {
            let mut state = make_staff_state();
            state.plugins = app(service.clone()).plugins;
            let seen = send(state, method, &path, &body, Some(&same)).await;
            assert_eq!(seen.status, StatusCode::FORBIDDEN, "{method} {path}");
            assert!(seen.body.contains("Administrators only"), "{method} {path}");
        }
    }
    assert_eq!(service.calls(), 0);
}

/// The directory shows local configuration only: no service call and no key value.
#[tokio::test]
async fn the_settings_directory_links_external_plugins_for_administrators_only() {
    for path in ["/app/admin", "/app/settings"] {
        let service = Service::new(Fake::default());
        let seen = send(app(service.clone()), "GET", path, "", None).await;
        assert_eq!(seen.status, StatusCode::OK, "{path}");
        assert!(
            seen.body.contains(
                "<li><a href=\"/app/admin/plugins\" data-settings-destination>Manage plugins</a> <span class=\"status\">Open to see status</span></li>"
            ),
            "{path}"
        );
        assert!(!seen.body.contains(KEY), "{path}");

        let mut staff = make_staff_state();
        staff.plugins = app(service.clone()).plugins;
        let seen = send(staff, "GET", path, "", None).await;
        assert!(!seen.body.contains("/app/admin/plugins"), "staff on {path}");
        assert_eq!(service.calls(), 0, "{path}");
    }
}

#[tokio::test]
async fn every_change_needs_the_exact_origin() {
    let service = Service::new(Fake::default());
    for (method, path, body) in every_route(PACKAGE, &low(), "api_key").into_iter().filter(|(method, ..)| *method == "POST") {
        for origin in [None, Some("https://evil.invalid"), Some("null")] {
            let seen = send(app(service.clone()), method, &path, &body, origin).await;
            assert_eq!(seen.status, StatusCode::FORBIDDEN, "{path} {origin:?}");
            assert!(seen.body.contains("Cross-origin requests are not accepted"), "{path} {origin:?}");
        }
    }
    assert_eq!(service.calls(), 0);
}

#[tokio::test]
async fn bad_path_values_never_reach_the_service() {
    let service = Service::new(Fake::default());
    let long = "a".repeat(65);
    let same = format!("https://{HOST}");
    let mut checked = 0;
    for bad in ["..%2Fx", "a%2Fb", "a%3Fb", "a%23b", "Firm", "1a", ".a", long.as_str()] {
        let mut paths = every_route(bad, &low(), "api_key");
        paths.extend(every_route(PACKAGE, bad, "api_key"));
        paths.extend(every_route(PACKAGE, &low(), bad));
        for (method, path, body) in paths.into_iter().filter(|(_, path, _)| path.contains(&format!("/{bad}"))) {
            let seen = send(app(service.clone()), method, &path, &body, Some(&same)).await;
            assert_eq!(seen.status, StatusCode::NOT_FOUND, "{method} {path}");
            checked += 1;
        }
    }
    // Each bad value: 11 routes with a package, 5 with a digest, 5 with a key.
    assert_eq!(checked, 8 * 21);
    let seen = submit(&service, &format!("{BASE}/access"), "staff=..%2Fkeys&allow=true").await;
    assert_eq!(seen.status, StatusCode::NOT_FOUND);
    assert_eq!(service.calls(), 0);
}

#[tokio::test]
async fn unconfigured_deployment_says_so_on_every_plugin_page() {
    for (method, path, body) in every_route(PACKAGE, &low(), "api_key") {
        let seen = send(make_state(true), method, &path, &body, Some(&format!("https://{HOST}"))).await;
        assert_eq!(seen.status, if method == "GET" { StatusCode::OK } else { StatusCode::SERVICE_UNAVAILABLE }, "{method} {path}");
        assert!(seen.body.contains("External Plugins is not configured for this deployment."), "{path}");
    }
}

#[tokio::test]
async fn pages_only_read_and_have_no_inline_style_or_verified_claim() {
    let service = Service::new(Fake { versions: vec![(low(), "ready"), (high(), "uploaded")], approval_current: false, ..Fake::default() });
    for (_, path, _) in every_route(PACKAGE, &high(), "api_key").into_iter().filter(|(method, ..)| *method == "GET") {
        let seen = get_page(&service, &path).await;
        assert_eq!(seen.status, StatusCode::OK, "{path}");
        assert!(!seen.body.contains("style="), "{path}");
        assert!(!seen.body.contains("Verified"), "{path}");
        assert!(!seen.body.contains(DELEGATED) && !seen.headers.contains(DELEGATED), "{path}");
    }
    assert!(service.changes().is_empty());
}

#[tokio::test]
async fn review_shows_everything_before_approval_and_escapes_manifest_text() {
    let mut manifest = manifest();
    manifest["label"] = json!("Label <script>");
    manifest["backend"]["secrets"][0]["label"] = json!("Key \"<b>");
    let service = Service::new(Fake { versions: vec![(low(), "uploaded")], approval_current: false, manifest, ..Fake::default() });
    let seen = get_page(&service, &version(&low())).await;
    for want in [
        "private upload. Not reviewed by Linchpin.",
        "<dt>Version</dt><dd>0.3.0</dd><dt>Package</dt><dd>firm.canlii</dd>",
        low().as_str(),
        "<dt>Destination</dt><dd>https://canlii.internal.example/v1/action</dd>",
        "research_case<div>Operation: canlii.research_case</div><div>Inputs: database_id, case_id</div></th><td role=\"cell\" class=\"cell-fact\">Reads data</td>",
        "<dt>Internet hosts</dt><dd>None</dd>",
        "<dt>Link hosts</dt><dd><div>www.canlii.org</div></dd>",
        "Key &quot;&lt;b&gt; (api_key), required",
        "Label &lt;script&gt;",
        "Not installed. Not approved.",
        "Approve and install",
    ] {
        assert!(seen.body.contains(want), "missing {want}: {}", seen.body);
    }
    assert!(!seen.body.contains("Label <script>") && !seen.body.contains("Enable this version"));
}

#[tokio::test]
async fn approval_matches_the_contract_and_works_once() {
    // Schema 2 vectors with an existing backend, including a write action and no keys.
    let mut write = manifest();
    write["actions"][0]["effect"] = json!("write");
    write["backend"]["secrets"] = json!([]);
    for raw in [raw("existing_read"), write.to_string()] {
        let digest = sha256_hex(raw.as_bytes());
        let service = Service::new(Fake {
            versions: vec![(digest.clone(), "uploaded")],
            approval_current: false,
            manifest: serde_json::from_str(&raw).unwrap(),
            ..Fake::default()
        });
        let page = get_page(&service, &version(&digest)).await.body;
        let form = format!("confirm={}&destination={}", encode(&hidden(&page, "confirm")), encode(&hidden(&page, "destination")));
        let seen = submit(&service, &format!("{}/install", version(&digest)), &form).await;
        assert_eq!(seen.status, StatusCode::OK, "{}", seen.body);
        let changes = service.changes();
        assert_eq!((changes[0].0, changes[0].1.as_str()), (Method::Put, format!("/management/v1/packages/{PACKAGE}/{digest}/approval").as_str()));
        check_approval(raw.as_bytes(), changes[0].2.as_bytes(), Some(DESTINATION)).unwrap();
        assert_eq!((changes[1].0, changes[1].1.as_str()), (Method::Post, format!("/management/v1/packages/{PACKAGE}/{digest}/enable").as_str()));

        let seen = submit(&service, &format!("{}/install", version(&digest)), &form).await;
        assert_eq!(seen.status, StatusCode::FORBIDDEN);
        assert_eq!(service.changes().len(), 2, "without a key or staff, nothing more is sent");
    }
}

fn install_form(page: &str, more: &str) -> String {
    format!("confirm={}&destination={}{more}", encode(&hidden(page, "confirm")), encode(DESTINATION))
}

#[tokio::test]
async fn an_install_sends_the_approval_the_keys_and_the_access_in_order() {
    let service = Service::new(Fake { versions: vec![(low(), "uploaded")], approval_current: false, ..Fake::default() });
    let page = get_page(&service, &version(&low())).await.body;
    assert!(page.contains("name=\"key.api_key\" type=\"password\""), "{page}");
    assert!(page.contains(&format!("name=\"staff\" value=\"{ADA}\"> Ada &lt;b&gt;")) && !page.contains("checked"), "{page}");
    let form = install_form(&page, &format!("&key.api_key={KEY}&staff={ADA}&staff={BO}"));
    let seen = submit(&service, &format!("{}/install", version(&low())), &form).await;
    assert_eq!(seen.status, StatusCode::OK, "{}", seen.body);
    assert!(!seen.body.contains(KEY) && !seen.headers.contains(KEY));
    let sent: Vec<_> = service.changes().into_iter().map(|(_, path, _)| path.replace("/management/v1/packages/firm.canlii/", "")).collect();
    assert_eq!(
        sent,
        [format!("{}/approval", low()), format!("{}/enable", low()), "keys/api_key".into(), format!("access/{ADA}"), format!("access/{BO}")]
    );
}

#[tokio::test]
async fn an_install_with_an_unknown_field_key_or_person_sends_nothing() {
    let service = Service::new(Fake { versions: vec![(low(), "uploaded")], approval_current: false, ..Fake::default() });
    let page = get_page(&service, &version(&low())).await.body;
    for more in ["&key.other=x", "&key...=x", "&staff=..%2Fkeys", "&extra=1"] {
        let seen = submit(&service, &format!("{}/install", version(&low())), &install_form(&page, more)).await;
        assert_eq!(seen.status, StatusCode::BAD_REQUEST, "{more}");
        assert!(service.changes().is_empty(), "{more}");
    }
}

/// Refuses the change whose path ends with the text.
struct RefuseAt(Arc<Service>, &'static str);
impl PluginForward for RefuseAt {
    fn forward(&self, request: Upstream) -> Result<Reply, ForwardError> {
        let refuse = request.method != Method::Get && request.path.ends_with(self.1);
        let reply = self.0.forward(request)?;
        let body = br#"{"version":2,"error":{"code":"unavailable"}}"#.to_vec();
        Ok(if refuse { Reply { status: 503, body } } else { reply })
    }
}

#[tokio::test]
async fn an_install_stops_at_the_first_refusal_and_says_what_is_done() {
    for (at, sent, message) in [
        ("/approval", 1, "The plugin service could not make this change."),
        ("/enable", 2, "The approval was saved, but the install did not finish."),
        ("/api_key", 3, "is installed, but the setup stopped at this step: save"),
        (BO, 5, "give staff access, 1 of 2 done"),
    ] {
        let service =
            Service::new(Fake { versions: vec![(low(), "disabled")], approval_current: false, key: "missing", access: vec![], ..Fake::default() });
        let state = app(Arc::new(RefuseAt(service.clone(), at)));
        let page = send(state.clone(), "GET", &version(&low()), "", None).await.body;
        let form = install_form(&page, &format!("&key.api_key={KEY}&staff={ADA}&staff={BO}"));
        let seen = send(state, "POST", &format!("{}/install", version(&low())), &form, Some(&format!("https://{HOST}"))).await;
        assert_eq!(seen.status, StatusCode::SERVICE_UNAVAILABLE, "{at}");
        assert!(seen.body.contains(message) && !seen.body.contains(KEY), "{at}: {}", seen.body);
        assert_eq!(service.changes().len(), sent, "{at}");
    }
}

/// Auth refuses the 33rd live administrator token, so an install for many staff must not take one for each request.
#[tokio::test]
async fn an_install_for_many_staff_takes_one_token() {
    #[derive(Default)]
    struct Counted(std::sync::atomic::AtomicUsize);
    impl PluginExchange for Counted {
        fn delegate(&self, session: Secret) -> AuthResult<Secret> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Exchange.delegate(session)
        }
    }
    let service = Service::new(Fake { versions: vec![(low(), "uploaded")], approval_current: false, ..Fake::default() });
    let page = get_page(&service, &version(&low())).await.body;
    let staff: String = (0..200).map(|n| format!("&staff={n:032x}")).collect();
    let counted = Arc::new(Counted::default());
    let mut state = app(service.clone());
    state.plugins = Some(Arc::new(PluginState {
        catalogue: None,
        not_activated: Default::default(),
        exchange: counted.clone(),
        staff: None,
        forward: service.clone(),
    }));
    let form = install_form(&page, &staff);
    let seen = send(state, "POST", &format!("{}/install", version(&low())), &form, Some(&format!("https://{HOST}"))).await;
    assert_eq!(seen.status, StatusCode::OK, "{}", seen.body);
    assert_eq!(service.changes().len(), 202);
    assert_eq!(counted.0.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[tokio::test]
async fn approval_is_refused_when_the_configuration_changes_after_the_review() {
    type Change = fn(&mut Fake);
    let cases: [(Change, StatusCode, &str); 5] = [
        (
            |fake| fake.destination = Some("https://other.internal.example/v1"),
            StatusCode::CONFLICT,
            "The destination changed after you opened the review.",
        ),
        (|fake| fake.destination = None, StatusCode::CONFLICT, "No destination is configured for this package."),
        (|fake| fake.activation = "inactive", StatusCode::SERVICE_UNAVAILABLE, "External Plugins activation has expired"),
        (|fake| fake.activation = "unavailable", StatusCode::SERVICE_UNAVAILABLE, "Unavailable: the activation receipt"),
        (|fake| fake.versions.clear(), StatusCode::NOT_FOUND, "That package was not found."),
    ];
    for (change, status, message) in cases {
        let service = Service::new(Fake { versions: vec![(low(), "uploaded")], approval_current: false, ..Fake::default() });
        let page = get_page(&service, &version(&low())).await.body;
        let form = format!("confirm={}&destination={}", encode(&hidden(&page, "confirm")), encode(&hidden(&page, "destination")));
        change(&mut service.fake.lock().unwrap());
        let seen = submit(&service, &format!("{}/install", version(&low())), &form).await;
        assert_eq!(seen.status, status, "{message}");
        assert!(seen.body.contains(message), "{message}: {}", seen.body);
        assert!(service.changes().is_empty(), "{message}");
    }
    // A token for one version does not approve another version.
    let service = Service::new(Fake { versions: vec![(low(), "uploaded"), (high(), "uploaded")], approval_current: false, ..Fake::default() });
    let page = get_page(&service, &version(&low())).await.body;
    let form = format!("confirm={}&destination={}", encode(&hidden(&page, "confirm")), encode(DESTINATION));
    assert_eq!(submit(&service, &format!("{}/install", version(&high())), &form).await.status, StatusCode::FORBIDDEN);
    assert!(service.changes().is_empty());
}

#[tokio::test]
async fn review_does_not_offer_what_cannot_work() {
    let container: Value = serde_json::from_str(&raw("container_read")).unwrap();
    let base = || Fake { versions: vec![(low(), "uploaded")], approval_current: false, ..Fake::default() };
    for (fake, reason) in [
        (Fake { destination: None, ..base() }, "The person who installed Linchpin must configure it"),
        (Fake { destination: None, manifest: container, ..base() }, "This server cannot run plugin containers yet"),
        (Fake { activation: "inactive", ..base() }, NOT_OFFERED),
        (Fake { activation: "unavailable", ..base() }, NOT_OFFERED),
        (Fake { activation: "inactive", versions: vec![(low(), "approved")], approval_current: true, ..base() }, NOT_OFFERED),
    ] {
        let seen = get_page(&Service::new(fake), &version(&low())).await;
        assert_eq!(seen.status, StatusCode::OK);
        assert!(seen.body.contains(reason), "{reason}: {}", seen.body);
        assert!(!seen.body.contains("/install\"") && !seen.body.contains("/enable\""), "{reason}");
    }
}

#[tokio::test]
async fn an_unfinished_uninstall_blocks_approval_of_every_version() {
    for (next, approval_current) in [("uploaded", false), ("approved", true)] {
        let versions = vec![(low(), "ready"), (high(), next)];
        let service = Service::new(Fake { versions, approval_current, uninstall_pending: true, ..Fake::default() });
        for digest in [low(), high()] {
            let page = get_page(&service, &version(&digest)).await.body;
            assert!(page.contains("An uninstall of this package started and did not finish."), "{page}");
            assert!(page.contains(&format!("href=\"{BASE}\"")) && !page.contains("Installed and enabled"), "{page}");
            assert!(!page.contains("/install\"") && !page.contains("/enable\""), "{page}");
        }
    }
    // The uninstall can also start after the review page was opened.
    let service = Service::new(Fake { versions: vec![(low(), "ready"), (high(), "uploaded")], approval_current: false, ..Fake::default() });
    let page = get_page(&service, &version(&high())).await.body;
    let form = format!("confirm={}&destination={}", encode(&hidden(&page, "confirm")), encode(DESTINATION));
    service.fake.lock().unwrap().uninstall_pending = true;
    assert_eq!(submit(&service, &format!("{}/install", version(&high())), &form).await.status, StatusCode::CONFLICT);
    assert!(service.changes().is_empty());
}

#[tokio::test]
async fn the_installed_version_is_used_in_either_digest_order() {
    for (installed, next) in [(low(), high()), (high(), low())] {
        let mut versions = vec![(installed.clone(), "ready"), (next.clone(), "approved")];
        versions.sort();
        let service = Service::new(Fake { versions, ..Fake::default() });
        let page = get_page(&service, BASE).await.body;
        assert!(page.contains(&format!("<dt>Digest</dt><dd><code>{installed}</code></dd>")) && !page.contains(&next), "{page}");
        // The install names the exact version and says what it replaces.
        let review = get_page(&service, &version(&next)).await.body;
        assert!(review.contains(&format!("Another version is installed, digest <code>{installed}</code>. This version replaces it.")), "{review}");
        assert!(review.contains(&format!("action=\"{}/install\"", version(&next))));
        assert_eq!(submit(&service, &format!("{}/enable", version(&next)), "").await.status, StatusCode::OK);
        assert_eq!(service.changes()[0].1, format!("/management/v1/packages/{PACKAGE}/{next}/enable"));
        // Available lists the other version only, and tells versions apart.
        let available = get_page(&service, "/app/admin/plugins/available").await.body;
        assert!(available.contains(&next) && available.contains("Approved, not enabled") && !available.contains(&installed), "{available}");
    }
}

#[tokio::test]
async fn installed_status_names_the_specific_problem() {
    let base = Fake::default;
    let optional = {
        let mut manifest = manifest();
        manifest["backend"]["secrets"][0]["required"] = json!(false);
        manifest
    };
    for (fake, want) in [
        (base(), "Ready"),
        (Fake { key: "missing", ..base() }, "Key missing"),
        (Fake { key: "missing", manifest: optional, ..base() }, "Ready"),
        (Fake { key: "incomplete", ..base() }, "Key change not finished"),
        (Fake { approval_current: false, ..base() }, "Needs approval"),
        (Fake { unreadable: vec!["/keys"], ..base() }, "Status not available"),
        (Fake { unreadable: vec!["1"], ..base() }, "Status not available"),
        (Fake { key: "surprise", ..base() }, "Status not available"),
        (Fake { versions: vec![(low(), "disabled")], ..base() }, "Disabled"),
        (Fake { activation: "inactive", ..base() }, "Paused: activation expired"),
        (Fake { uninstall_pending: true, ..base() }, "Uninstall not finished"),
        (Fake { uninstall_pending: true, activation: "inactive", ..base() }, "Uninstall not finished"),
        (Fake { activation: "unavailable", ..base() }, "Unavailable"),
        (Fake { activation: "surprise", ..base() }, "Unavailable"),
    ] {
        let service = Service::new(fake);
        let list = get_page(&service, "/app/admin/plugins").await.body;
        assert!(list.contains(&label(want)), "{want}: {list}");
        assert!(list.contains(&format!("<a href=\"{BASE}\">")), "{want}");
        let page = get_page(&service, BASE).await.body;
        assert_eq!(status_of(&page), want);
    }
}

#[tokio::test]
async fn available_labels_each_state() {
    for (state, want) in
        [("uploaded", "Needs approval"), ("approved", "Approved, not enabled"), ("removed", "Uninstalled"), ("surprise", "Unknown state")]
    {
        let service = Service::new(Fake { versions: vec![(low(), state)], ..Fake::default() });
        let page = get_page(&service, "/app/admin/plugins/available").await.body;
        assert!(page.contains(&label(want)) && page.contains(&version(&low())), "{state}: {page}");
        assert!(get_page(&service, "/app/admin/plugins").await.body.contains("No plugins are installed."), "{state}");
        // The package page is for an installed package.
        let seen = get_page(&service, BASE).await;
        assert_eq!(seen.status, StatusCode::NOT_FOUND, "{state}");
        assert!(seen.body.contains("/app/admin/plugins/available\">See the uploaded versions"), "{state}");
    }
}

#[tokio::test]
async fn package_page_offers_only_what_applies() {
    let enable = format!("{}/enable\"", version(&low()));
    let (disable, uninstall) = (format!("{BASE}/disable\""), format!("{BASE}/uninstall\""));
    let revoke = format!("{}/revoke\"", version(&low()));
    let (save, delete) = (format!("{BASE}/keys/api_key\""), format!("{BASE}/keys/api_key/delete\""));
    let base = Fake::default;
    let disabled = || vec![(low(), "disabled")];
    // Present and absent forms for each condition.
    for (name, fake, present, absent) in [
        ("ready", base(), vec![&disable, &uninstall, &save, &delete, &revoke], vec![&enable]),
        ("disabled", Fake { versions: disabled(), ..base() }, vec![&enable, &uninstall, &save, &revoke], vec![&disable]),
        (
            "disabled, not approved",
            Fake { versions: disabled(), approval_current: false, ..base() },
            vec![&uninstall],
            vec![&enable, &disable, &revoke],
        ),
        ("key missing", Fake { key: "missing", ..base() }, vec![&save], vec![&delete]),
        ("expired", Fake { activation: "inactive", ..base() }, vec![&disable, &uninstall, &delete, &revoke], vec![&enable, &save]),
        ("unavailable", Fake { activation: "unavailable", ..base() }, vec![&disable, &uninstall, &delete, &revoke], vec![&enable, &save]),
        (
            "expired, disabled",
            Fake { activation: "inactive", versions: disabled(), ..base() },
            vec![&uninstall, &delete],
            vec![&enable, &disable, &save],
        ),
    ] {
        let page = get_page(&Service::new(fake), BASE).await.body;
        present.iter().for_each(|form| assert!(page.contains(form.as_str()), "{name}: missing {form}"));
        absent.iter().for_each(|form| assert!(!page.contains(form.as_str()), "{name}: unexpected {form}"));
        let paused = name.starts_with("expired") || name == "unavailable";
        // Ada has access and Bo does not. Removal is always possible; new access is not.
        assert!(page.contains("Remove access for Ada &lt;b&gt;"), "{name}: {page}");
        assert_eq!(page.contains("Give access to Bo"), !paused, "{name}");
        assert_eq!(page.contains(NOT_OFFERED), paused, "{name}");
    }
    let page = get_page(&Service::new(Fake { key: "incomplete", ..base() }), BASE).await.body;
    assert!(page.contains("Not finished") && page.contains("Save or delete the key again, or uninstall the plugin."), "{page}");
}

#[tokio::test]
async fn the_audit_list_downloads_without_an_active_module() {
    let service = Service::new(Fake { activation: "inactive", ..Fake::default() });
    assert!(get_page(&service, "/app/admin/plugins").await.body.contains("href=\"/app/admin/plugins/audit\" download"));
    let seen = get_page(&service, "/app/admin/plugins/audit").await;
    assert_eq!(seen.status, StatusCode::OK);
    assert!(seen.headers.contains("attachment; filename=") && seen.headers.contains("application/json") && seen.headers.contains("no-store"));
    assert_eq!(serde_json::from_str::<Value>(&seen.body).unwrap()["events"][0]["decision"], "ready");
}

#[tokio::test]
async fn a_failed_read_is_never_shown_as_an_empty_list() {
    for (end, message) in [
        ("/keys", "The key status could not be read."),
        ("/access", "The staff access list could not be read."),
        ("1", "The package details could not be read."),
    ] {
        let page = get_page(&Service::new(Fake { unreadable: vec![end], ..Fake::default() }), BASE).await;
        assert_eq!(page.status, StatusCode::OK);
        assert!(page.body.contains(message), "{end}: {}", page.body);
        assert!(page.body.contains(&format!("{BASE}/uninstall\"")), "{end}");
    }
    // The inventory is required, so its failure is an error page.
    let seen = get_page(&Service::new(Fake { unreadable: vec!["/packages"], ..Fake::default() }), "/app/admin/plugins").await;
    assert_eq!(seen.status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(!seen.body.contains("No plugins are installed."));
    // A removed member stays visible, with or without the member list.
    let service = Service::new(Fake { access: vec![GONE], ..Fake::default() });
    assert!(get_page(&service, BASE).await.body.contains(&format!("Remove access for staff ID {GONE}")));
    let mut state = app(service);
    state.members = None;
    let page = send(state, "GET", BASE, "", None).await.body;
    assert!(page.contains("The member list could not be read.") && page.contains(&format!("Remove access for staff ID {GONE}")), "{page}");
}

#[tokio::test]
async fn upload_keeps_the_digest_of_the_pasted_text() {
    let service = Service::new(Fake::default());
    let pretty = serde_json::to_string_pretty(&manifest()).unwrap();
    let seen = submit(&service, "/app/admin/plugins/upload", &format!("manifest={}", encode(&pretty.replace('\n', "\r\n")))).await;
    assert_eq!(seen.status, StatusCode::SEE_OTHER, "{}", seen.body);
    assert_eq!(service.changes()[0].2, pretty);
    assert!(seen.headers.contains(&version(&sha256_hex(pretty.as_bytes()))), "{}", seen.headers);

    // 32 KiB passes even when each character takes six form bytes. One more byte does not.
    let line_ends = |count: usize| format!("manifest={}", "%0D%0A".repeat(count));
    assert_eq!(submit(&service, "/app/admin/plugins/upload", &line_ends(32 * 1024)).await.status, StatusCode::SEE_OTHER);
    let before = service.calls();
    for (count, message) in [(32 * 1024 + 1, "larger than 32 KiB"), (40 * 1024, "The form is too large.")] {
        let seen = submit(&service, "/app/admin/plugins/upload", &line_ends(count)).await;
        assert_eq!(seen.status, StatusCode::PAYLOAD_TOO_LARGE);
        assert!(seen.body.contains(message), "{}", seen.body);
    }
    assert_eq!(submit(&service, "/app/admin/plugins/upload", "other=1").await.status, StatusCode::BAD_REQUEST);
    assert_eq!(service.calls(), before);
}

#[tokio::test]
async fn deletion_needs_a_confirmation_that_works_once_for_one_target() {
    for (path, question, service_path) in [
        (format!("{BASE}/uninstall"), "Uninstall firm.canlii? This deletes its saved keys", "/management/v1/packages/firm.canlii/uninstall"),
        (format!("{BASE}/keys/api_key/delete"), "Delete the key api_key of firm.canlii?", "/management/v1/packages/firm.canlii/keys/api_key"),
    ] {
        let service = Service::new(Fake::default());
        let asked = submit(&service, &path, "").await;
        assert_eq!(asked.status, StatusCode::OK);
        assert!(asked.body.contains(question), "{}", asked.body);
        assert_eq!(service.calls(), 0);
        let form = format!("confirm={}", encode(&hidden(&asked.body, "confirm")));
        assert_eq!(submit(&service, &format!("{path}/confirm"), &form).await.status, StatusCode::OK);
        assert_eq!(service.changes().len(), 1);
        assert_eq!(service.changes()[0].1, service_path);
        for body in [form.as_str(), "", "confirm=wrong"] {
            assert_eq!(submit(&service, &format!("{path}/confirm"), body).await.status, StatusCode::FORBIDDEN);
        }
        // A token for one package does not work for another.
        let form = format!("confirm={}", encode(&hidden(&submit(&service, &path, "").await.body, "confirm")));
        let other = path.replace(PACKAGE, "firm.other");
        assert_eq!(submit(&service, &format!("{other}/confirm"), &form).await.status, StatusCode::FORBIDDEN);
        assert_eq!(service.changes().len(), 1);
    }
}

#[tokio::test]
async fn revoke_needs_a_confirmation_that_works_once_and_refuses_cross_origin() {
    let service = Service::new(Fake::default());
    let path = format!("{}/revoke", version(&low()));
    let asked = submit(&service, &path, "").await;
    assert_eq!(asked.status, StatusCode::OK);
    assert!(asked.body.contains("Revoke approval of firm.canlii"), "{}", asked.body);
    assert_eq!(service.calls(), 0);
    // A cross-origin confirm request is refused before the service is called.
    assert_eq!(
        send(app(service.clone()), "POST", &format!("{path}/confirm"), "confirm=x", Some("https://other.example")).await.status,
        StatusCode::FORBIDDEN
    );
    let form = format!("confirm={}", encode(&hidden(&asked.body, "confirm")));
    let seen = submit(&service, &format!("{path}/confirm"), &form).await;
    assert_eq!(seen.status, StatusCode::OK);
    assert_eq!(service.changes(), vec![(Method::Delete, format!("/management/v1/packages/{PACKAGE}/{}/approval", low()), String::new())]);
    assert_eq!(submit(&service, &format!("{path}/confirm"), &form).await.status, StatusCode::FORBIDDEN);
    assert_eq!(service.changes().len(), 1);
}

#[tokio::test]
async fn each_error_code_has_its_status_and_message_and_never_the_key() {
    let logged = logs();
    let changes = [
        (format!("{BASE}/keys/api_key"), format!("value={KEY}")),
        (format!("{}/enable", version(&low())), String::new()),
        (format!("{BASE}/disable"), String::new()),
        (format!("{BASE}/access"), format!("staff={ADA}&allow=true")),
        ("/app/admin/plugins/upload".into(), "manifest=%7B%7D".into()),
    ];
    // The message is for a key save; `None` means the same status for every change is enough.
    for (service_status, code, status, key_message) in [
        (400, "invalid_input", 400, "A key has 1 to 4096 visible ASCII characters"),
        (403, "not_authorized", 403, "The plugin service refused this request."),
        (404, "not_found", 404, "That key was not found, or the package is not installed."),
        (404, "operation_unavailable", 404, "This operation is not available"),
        (409, "rejected", 409, "The plugin service rejected this change."),
        (503, "module_inactive", 503, "External Plugins has no current activation. Nothing was changed."),
        (503, "setup_required", 503, "A required key is missing"),
        (503, "outcome_unknown", 503, "The result is not known. Check the key status"),
        (503, "unavailable", 503, "The key change did not finish. Check the key status"),
        (500, "surprise <b>", 502, "returned an unexpected response"),
    ] {
        let service = Service::new(Fake { refuse: Some((service_status, code)), ..Fake::default() });
        for (path, body) in &changes {
            let seen = submit(&service, path, body).await;
            assert_eq!(seen.status.as_u16(), status, "{code} {path}");
            assert!(seen.body.contains("role=\"alert\""), "{code} {path}");
            assert!(!seen.body.contains(KEY) && !seen.headers.contains(KEY), "{code} {path}");
            // The text of a service reply is never shown.
            assert!(!seen.body.contains("surprise"), "{path}");
        }
        let seen = submit(&service, &changes[0].0, &changes[0].1).await;
        assert!(seen.body.contains(key_message), "{code}: {}", seen.body);
    }
    for (lost, status, message) in [
        ((|| ForwardError::NotSent) as fn() -> ForwardError, 503, "The plugin service cannot be reached. Nothing was changed."),
        (|| ForwardError::Unknown, 503, "The result is not known."),
        (|| ForwardError::TooLarge, 502, "returned an unexpected response"),
    ] {
        let service = Service::new(Fake { lost: Some(lost), ..Fake::default() });
        for (path, body) in &changes {
            let seen = submit(&service, path, body).await;
            assert_eq!(seen.status.as_u16(), status, "{path}");
            assert!(seen.body.contains(message) && !seen.body.contains(KEY), "{path}: {}", seen.body);
        }
    }
    let service = Service::new(Fake { refuse: Some((409, "rejected")), ..Fake::default() });
    let seen = submit(&service, &changes[1].0, "").await;
    assert!(seen.body.contains("a saved key is not declared by this version"), "{}", seen.body);
    // Confirmed deletions that stop after the first step.
    let service = Service::new(Fake { refuse: Some((503, "unavailable")), ..Fake::default() });
    for (path, message) in [("uninstall", "The uninstall did not finish."), ("keys/api_key/delete", "The key change did not finish.")] {
        let asked = submit(&service, &format!("{BASE}/{path}"), "").await.body;
        let seen = submit(&service, &format!("{BASE}/{path}/confirm"), &format!("confirm={}", encode(&hidden(&asked, "confirm")))).await;
        assert_eq!(seen.status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(seen.body.contains(message), "{path}: {}", seen.body);
    }
    log::info!("log capture works");
    let text = logged.lock().unwrap().clone();
    assert!(text.contains("log capture works") && !text.contains(KEY) && !text.contains(DELEGATED));
}

#[tokio::test]
async fn a_maximum_length_key_is_accepted_and_never_returned() {
    let service = Service::new(Fake::default());
    let key = "%".repeat(4096);
    let seen = submit(&service, &format!("{BASE}/keys/api_key"), &format!("value={}", encode(&key))).await;
    assert_eq!(seen.status, StatusCode::OK, "{}", seen.body);
    assert!(!seen.body.contains("%%") && !seen.headers.contains("%%"));
    assert_eq!(service.changes()[0].2, json!({"value": key}).to_string());
}

// ── the real plugin service ──────────────────────────────────────────────────

pub mod real {
    use super::*;
    use linchpin_auth_client::{
        admission::{Phase, PluginOperation},
        entitlement::ModuleId,
    };
    use linchpin_plugins_service::{Boundary, Failure, Outcome};
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

    struct Firm(Arc<AtomicBool>);
    impl Boundary for Firm {
        fn authenticate(&self, bearer: &str, operation: PluginOperation, _: Phase) -> Outcome<String> {
            match operation {
                PluginOperation::Manage | PluginOperation::Inspect if bearer == DELEGATED => Ok("administrator".into()),
                _ => Err(Failure::Denied),
            }
        }
        fn install_receipt(&self, _: ModuleId, _: &str) -> Outcome<()> {
            Err(Failure::Unavailable)
        }
        fn require_active_module(&self, _: ModuleId) -> Outcome<()> {
            if self.0.load(SeqCst) { Ok(()) } else { Err(Failure::Inactive) }
        }
        fn destination(&self, package: &str) -> Option<&str> {
            (package == PACKAGE).then_some(DESTINATION)
        }
        fn healthy(&self, _: &str) -> Outcome<()> {
            Ok(())
        }
        fn post(&self, _: &str, _: &[u8]) -> Outcome<(u16, Vec<u8>)> {
            Err(Failure::Unavailable)
        }
    }

    /// Sends the app's requests to the service's own router.
    pub struct InProcess(pub axum::Router, pub tokio::runtime::Handle);
    impl PluginForward for InProcess {
        fn forward(&self, request: Upstream) -> Result<Reply, ForwardError> {
            let method = match request.method {
                Method::Get => "GET",
                Method::Post => "POST",
                Method::Put => "PUT",
                Method::Delete => "DELETE",
            };
            let mut built = Request::builder()
                .method(method)
                .uri(&request.path)
                .header("authorization", format!("Bearer {}", request.bearer))
                .header("content-type", request.content_type);
            for (name, value) in request.headers {
                built = built.header(name, value);
            }
            let built = built.body(Body::from(request.body)).unwrap();
            self.1.block_on(async {
                let response = self.0.clone().oneshot(built).await.unwrap();
                let status = response.status().as_u16();
                Ok(Reply { status, body: to_bytes(response.into_body(), 1 << 20).await.unwrap().to_vec() })
            })
        }
    }

    fn firm() -> (tempfile::TempDir, Arc<AtomicBool>, Arc<dyn PluginForward>) {
        let dir = tempfile::tempdir().unwrap();
        let active = Arc::new(AtomicBool::new(true));
        let service = linchpin_plugins_service::Service::open(&dir.path().join("plugins.sqlite"), Firm(active.clone())).unwrap();
        let router = linchpin_plugins_service::routes(Arc::new(service));
        (dir, active, Arc::new(InProcess(router, tokio::runtime::Handle::current())))
    }

    #[tokio::test]
    async fn an_administrator_completes_the_whole_lifecycle() {
        let (dir, active, forward) = firm();
        let logged = logs();
        let page = async |uri: &str| send(app(forward.clone()), "GET", uri, "", None).await;
        let post = async |uri: &str, body: &str| {
            let seen = send(app(forward.clone()), "POST", uri, body, Some(&format!("https://{HOST}"))).await;
            assert!(!seen.body.contains(KEY) && !seen.headers.contains(KEY), "{uri}");
            seen
        };
        let confirm = async |uri: &str| {
            let asked = post(uri, "").await;
            post(&format!("{uri}/confirm"), &format!("confirm={}", encode(&hidden(&asked.body, "confirm")))).await
        };
        let install = async |digest: &str, more: &str| {
            let review = page(&version(digest)).await.body;
            let form = format!("confirm={}&destination={}{more}", encode(&hidden(&review, "confirm")), encode(&hidden(&review, "destination")));
            post(&format!("{}/install", version(digest)), &form).await
        };
        let raw = raw("existing_read");
        let (first, second) = (sha256_hex(raw.as_bytes()), sha256_hex(format!("{raw} ").as_bytes()));

        for text in [raw.clone(), format!("{raw} ")] {
            assert_eq!(post("/app/admin/plugins/upload", &format!("manifest={}", encode(&text))).await.status, StatusCode::SEE_OTHER);
        }
        assert_eq!(post("/app/admin/plugins/upload", "manifest=%7B%7D").await.status, StatusCode::BAD_REQUEST);
        assert_eq!(post(&format!("{}/enable", version(&first)), "").await.status, StatusCode::NOT_FOUND);
        // The service refuses the key after the install. The page shows what is there and what is not.
        let seen = install(&first, &format!("&key.api_key=two+words&staff={BO}")).await;
        assert_eq!(seen.status, StatusCode::BAD_REQUEST);
        assert!(seen.body.contains("is installed, but the setup stopped at this step: save"), "{}", seen.body);
        assert!(status_of(&seen.body) == "Key missing" && seen.body.contains("Give access to Bo"), "{}", seen.body);
        assert_eq!(post(&format!("{BASE}/keys/api_key"), "value=two+words").await.status, StatusCode::BAD_REQUEST);
        assert_eq!(post(&format!("{BASE}/keys/unknown"), &format!("value={KEY}")).await.status, StatusCode::NOT_FOUND);
        assert_eq!(post(&format!("{BASE}/keys/api_key"), &format!("value={KEY}")).await.status, StatusCode::OK);
        assert_eq!(post(&format!("{BASE}/access"), &format!("staff={BO}&allow=true")).await.status, StatusCode::OK);
        let seen = page(BASE).await.body;
        assert!(status_of(&seen) == "Ready" && seen.contains("Remove access for Bo") && !seen.contains(KEY), "{seen}");

        // Uploading the installed version again changes nothing and claims nothing.
        assert_eq!(post("/app/admin/plugins/upload", &format!("manifest={}", encode(&raw))).await.status, StatusCode::SEE_OTHER);
        assert!(!page(&version(&first)).await.body.contains("/install\""));
        assert_eq!(status_of(&page(BASE).await.body), "Ready");

        // The next version replaces the first and keeps the key and access.
        let review = page(&version(&second)).await.body;
        assert!(!review.contains("name=\"key.api_key\"") && !review.contains(&format!("value=\"{BO}\"")), "only what is new: {review}");
        assert!(review.contains(&format!("value=\"{ADA}\"")), "{review}");
        assert_eq!(install(&second, "").await.status, StatusCode::OK);
        let seen = page(BASE).await.body;
        assert!(seen.contains(&second) && status_of(&seen) == "Ready" && seen.contains("Remove access for Bo"), "{seen}");

        // After expiry: only the changes that stop or remove something.
        active.store(false, SeqCst);
        assert!(page("/app/admin/plugins").await.body.contains("Paused: activation expired"));
        assert_eq!(post(&format!("{BASE}/keys/api_key"), &format!("value={KEY}")).await.status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(post(&format!("{}/enable", version(&first)), "").await.status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(post(&format!("{BASE}/access"), &format!("staff={ADA}&allow=true")).await.status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(post(&format!("{BASE}/access"), &format!("staff={BO}&allow=false")).await.status, StatusCode::OK);
        assert_eq!(confirm(&format!("{BASE}/keys/api_key/delete")).await.status, StatusCode::OK);
        assert_eq!(post(&format!("{BASE}/disable"), "").await.status, StatusCode::OK);
        // An uninstall that stops after its first step says so and offers only a repeat.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            active.store(true, SeqCst);
            assert_eq!(post(&format!("{BASE}/keys/api_key"), &format!("value={KEY}")).await.status, StatusCode::OK);
            let vault = dir.path().join("plugin-keys");
            std::fs::set_permissions(&vault, std::fs::Permissions::from_mode(0o500)).unwrap();
            assert_eq!(confirm(&format!("{BASE}/uninstall")).await.status, StatusCode::SERVICE_UNAVAILABLE);
            std::fs::set_permissions(&vault, std::fs::Permissions::from_mode(0o700)).unwrap();
            let seen = page(BASE).await.body;
            assert!(status_of(&seen) == "Uninstall not finished" && seen.contains(&format!("{BASE}/uninstall\"")), "{seen}");
            for absent in ["/keys/api_key", "/enable\"", "Give access to"] {
                assert!(!seen.contains(absent), "{absent}: {seen}");
            }
        }
        assert_eq!(confirm(&format!("{BASE}/uninstall")).await.status, StatusCode::OK);
        assert_eq!(page(BASE).await.status, StatusCode::NOT_FOUND);
        let audit = page("/app/admin/plugins/audit").await.body;
        assert!(audit.contains("removed") && !audit.contains(KEY), "{audit}");
        let logged = logged.lock().unwrap().clone();
        assert!(!logged.contains(KEY) && !logged.contains(DELEGATED));

        // The approval of an uninstalled version stays, but its keys and access do not.
        active.store(true, SeqCst);
        let review = page(&version(&second)).await.body;
        assert!(review.contains("Uninstalled. Approved for the destination on this page."), "{review}");
        let seen = install(&second, "&key.api_key=").await.body;
        assert!(status_of(&seen) == "Key missing" && !seen.contains("Remove access for Bo"), "{seen}");
        // One form does the full setup.
        assert_eq!(confirm(&format!("{BASE}/uninstall")).await.status, StatusCode::OK);
        let seen = install(&second, &format!("&key.api_key={KEY}&staff={ADA}&staff={BO}")).await;
        assert_eq!(seen.status, StatusCode::OK, "{}", seen.body);
        for want in ["is installed.", "</svg>Ready</span></dd>", "Remove access for Ada", "Remove access for Bo"] {
            assert!(seen.body.contains(want), "{want}: {}", seen.body);
        }
    }
}

#[path = "catalogue.rs"]
mod catalogue;
