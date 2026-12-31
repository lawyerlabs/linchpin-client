//! Activation through the real service and its real receipt file, with synthetic authority and Auth.
use super::*;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use linchpin_app::licence::{Credential, HttpLicenceAuthority, load_or_create_credential};
use linchpin_plugins_service::receipt::ReceiptFile;
use std::sync::atomic::AtomicUsize;

const HOME: &str = "/app/admin/plugins";
const CODE: &str = "SYNTHETIC-ACTIVATION-CODE";
const CREDENTIAL: &str = "SYNTHETIC-LICENCE-CREDENTIAL";
const RECEIPT: &str = "SYNTHETIC-PRIVATE-RECEIPT";

fn vectors() -> Value {
    serde_json::from_str(include_str!("plugin-activation-receipts.json")).unwrap()
}
fn token(name: &str) -> String {
    vectors()[name].as_str().unwrap().to_owned()
}

struct Authority {
    receipt: Mutex<String>,
    calls: AtomicUsize,
    error: Mutex<Option<LicenceError>>,
    wire: Arc<Wire>,
}
impl Authority {
    fn answer(&self) -> Result<Receipt, LicenceError> {
        self.calls.fetch_add(1, SeqCst);
        // Licensing is always after a real management read with the admitted session.
        assert!(self.wire.calls.lock().unwrap().iter().any(|(method, path)| *method == Method::Get && path == "/management/v1/packages"));
        if let Some(error) = *self.error.lock().unwrap() {
            return Err(error);
        }
        Ok(Receipt { receipt: self.receipt.lock().unwrap().clone(), revision: 1, expires_at: 1924992000 })
    }
}
impl LicenceAuthority for Authority {
    fn activate_code(&self, _: &str) -> Result<Receipt, LicenceError> {
        panic!("bundle route called")
    }
    fn fetch(&self) -> Result<Receipt, LicenceError> {
        panic!("bundle route called")
    }
    fn activate_module(&self, _: Module, code: &str) -> Result<Receipt, LicenceError> {
        assert_eq!(code, CODE);
        self.answer()
    }
    fn fetch_module(&self, _: Module) -> Result<Receipt, LicenceError> {
        self.answer()
    }
}

struct Activation {
    desk: Desk,
    state: AppState,
    authority: Arc<Authority>,
    path: std::path::PathBuf,
}
impl Activation {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("module-receipt");
        let data = vectors();
        let public: [u8; 32] = URL_SAFE_NO_PAD.decode(data["public_key"].as_str().unwrap()).unwrap().try_into().unwrap();
        let receipt =
            ReceiptFile::new(path.clone(), data["deployment"].as_str().unwrap().into(), [(data["key_id"].as_str().unwrap().into(), public)].into());
        let backend = Arc::new(Backend {
            active: AtomicBool::new(true),
            manage: AtomicBool::new(true),
            destination: Mutex::new(Some(DESTINATION)),
            reply: Mutex::new(Some((200, card().to_string()))),
            requests: Mutex::default(),
        });
        let service =
            linchpin_plugins_service::Service::open(&dir.path().join("plugins.sqlite"), Firm(backend.clone(), Some(Arc::new(receipt)))).unwrap();
        let service = InProcess(linchpin_plugins_service::routes(Arc::new(service)), tokio::runtime::Handle::current());
        let desk = Desk {
            _dir: dir,
            backend,
            wire: Arc::new(Wire { service, calls: Mutex::default(), tamper: Mutex::default(), old_view: Mutex::default() }),
        };
        let authority =
            Arc::new(Authority { receipt: Mutex::new(token("first")), calls: AtomicUsize::new(0), error: Mutex::new(None), wire: desk.wire.clone() });
        let mut state = desk.state(make_state(true));
        state.licence = Some(Arc::new(LicenceState { authority: authority.clone(), fingerprint: CREDENTIAL.into(), installer: None }));
        Self { desk, state, authority, path }
    }
    async fn post(&self, action: &str, body: &str) -> Seen {
        let seen = send(self.state.clone(), "POST", &format!("{HOME}/{action}"), body, Some(&format!("https://{HOST}"))).await;
        self.no_secrets(&seen);
        seen
    }
    async fn activate(&self) -> Seen {
        self.post("activate", &format!("code={}", encode(CODE))).await
    }
    async fn staff(&self, path: &str) -> Seen {
        let mut state = self.state.clone();
        state.bridge = Arc::new(StaffStub);
        send(state, "GET", path, "", None).await
    }
    fn no_secrets(&self, seen: &Seen) {
        let logs = logs().lock().unwrap();
        for secret in [CODE, CREDENTIAL, RECEIPT, DELEGATED, STAFF, token("first").as_str(), token("renewed").as_str()] {
            assert!(!seen.body.contains(secret) && !seen.headers.contains(secret) && !logs.contains(secret), "secret disclosed");
        }
    }
}

#[tokio::test]
async fn activation_then_upload_works_without_restart() {
    let f = Activation::new();
    let page = send(f.state.clone(), "GET", HOME, "", None).await;
    assert!(page.body.contains("Not activated") && page.body.contains("autocomplete=\"off\""));
    assert!(!f.path.exists());
    assert_eq!(f.activate().await.status, StatusCode::OK);
    assert_eq!(std::fs::read_to_string(&f.path).unwrap(), token("first"));
    f.desk.install(&manifest()).await;
    assert!(f.desk.backend.requests().is_empty());
    let page = send(f.state.clone(), "GET", HOME, "", None).await;
    assert!(page.body.contains("Activate or renew") && page.body.contains("Get the current receipt"));
    f.no_secrets(&page);
}

#[tokio::test]
async fn expiry_then_renewal_keeps_keys_approvals_and_staff_access() {
    let f = Activation::new();
    assert_eq!(f.activate().await.status, StatusCode::OK);
    f.desk.install(&manifest()).await;
    assert_eq!(f.desk.admin(&format!("{ADMIN}/keys/api_key"), &format!("value={KEY}")).await.status, StatusCode::OK);
    assert_eq!(f.desk.admin(&format!("{ADMIN}/access"), &format!("staff={ADA}&allow=true")).await.status, StatusCode::OK);
    assert!(f.staff(PAGE).await.body.contains("Find result"));
    let keys = || {
        let mut files = std::fs::read_dir(f.desk._dir.path().join("plugin-keys"))
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                (entry.file_name(), std::fs::read(entry.path()).unwrap())
            })
            .collect::<Vec<_>>();
        files.sort();
        files
    };
    let saved_keys = keys();
    assert!(!saved_keys.is_empty());
    std::fs::write(&f.path, token("expired")).unwrap();
    let paused = f.staff(PAGE).await;
    assert_eq!(paused.status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(paused.body.contains("Plugins are paused"));
    *f.authority.receipt.lock().unwrap() = token("renewed");
    assert_eq!(f.activate().await.status, StatusCode::OK);
    assert_eq!(keys(), saved_keys);
    let package = send(f.state.clone(), "GET", ADMIN, "", None).await;
    assert!(package.body.contains("</svg>Ready</span></dd>") && package.body.contains("Remove access for Ada"));
    assert!(f.staff(PAGE).await.body.contains("Find result"));
    assert_eq!(f.desk.submit(&FIND).await.status, StatusCode::OK);
    assert_eq!(f.desk.backend.requests().len(), 1);
}

#[tokio::test]
async fn not_activated_hides_staff_pages_and_navigation_without_extra_calls() {
    let f = Activation::new();
    // Unknown after restart still offers Plugins. Other pages never probe the service.
    assert!(f.staff("/app/").await.body.contains("href=\"/app/plugins\""));
    assert!(f.desk.wire.calls.lock().unwrap().is_empty());
    for path in ["/app/plugins", PAGE] {
        let seen = f.staff(path).await;
        assert_eq!(seen.status, StatusCode::NOT_FOUND);
        assert!(seen.body.contains("Page not found") && !seen.body.contains("href=\"/app/plugins\""));
    }
    let before = f.desk.wire.calls.lock().unwrap().len();
    for path in ["/app/", "/app/profile", "/app/settings"] {
        assert!(!f.staff(path).await.body.contains("href=\"/app/plugins\""));
    }
    assert_eq!(f.desk.wire.calls.lock().unwrap().len(), before);
    assert_eq!(f.activate().await.status, StatusCode::OK);
    assert!(f.staff("/app/").await.body.contains("href=\"/app/plugins\""));
    // An admin inventory also learns missing, and expired restores the entry.
    std::fs::remove_file(&f.path).unwrap();
    send(f.state.clone(), "GET", HOME, "", None).await;
    assert!(!f.staff("/app/").await.body.contains("href=\"/app/plugins\""));
    std::fs::write(&f.path, token("expired")).unwrap();
    send(f.state.clone(), "GET", HOME, "", None).await;
    assert!(f.staff("/app/").await.body.contains("href=\"/app/plugins\""));
}

#[tokio::test]
async fn staff_and_cross_origin_activation_never_contact_either_service() {
    let f = Activation::new();
    for action in ["activate", "receipt"] {
        let path = format!("{HOME}/{action}");
        let mut staff = f.state.clone();
        staff.bridge = Arc::new(StaffStub);
        let seen = send(staff, "POST", &path, &format!("code={CODE}"), Some(&format!("https://{HOST}"))).await;
        assert_eq!(seen.status, StatusCode::FORBIDDEN);
        f.no_secrets(&seen);
        for origin in [None, Some("https://evil.invalid"), Some("null"), Some("http://firm.example.ts.net")] {
            let seen = send(f.state.clone(), "POST", &path, &format!("code={CODE}"), origin).await;
            assert_eq!(seen.status, StatusCode::FORBIDDEN);
            f.no_secrets(&seen);
        }
    }
    assert_eq!(f.authority.calls.load(SeqCst), 0);
    assert!(f.desk.wire.calls.lock().unwrap().is_empty());
}

struct RefusedExchange;
impl PluginExchange for RefusedExchange {
    fn delegate(&self, _: Secret) -> AuthResult<Secret> {
        Err(AuthError::Rejected)
    }
}
struct Unreachable;
impl PluginForward for Unreachable {
    fn forward(&self, _: Upstream) -> Result<Reply, ForwardError> {
        Err(ForwardError::NotSent)
    }
}
#[tokio::test]
async fn refused_sessions_and_unreachable_plugin_service_never_spend_a_code() {
    let f = Activation::new();
    for action in ["activate", "receipt"] {
        for failure in 0..4 {
            let mut state = f.state.clone();
            let plugins = state.plugins.as_ref().unwrap();
            match failure {
                0 => state.bridge = Arc::new(Stub(false)),
                1 => {
                    state.plugins = Some(Arc::new(PluginState {
                        catalogue: None,
                        not_activated: Default::default(),
                        exchange: Arc::new(RefusedExchange),
                        staff: None,
                        forward: plugins.forward.clone(),
                    }))
                }
                2 => {
                    state.plugins = Some(Arc::new(PluginState {
                        catalogue: None,
                        not_activated: Default::default(),
                        exchange: plugins.exchange.clone(),
                        staff: None,
                        forward: Arc::new(Unreachable),
                    }))
                }
                _ => {
                    state.plugins = Some(Arc::new(PluginState {
                        catalogue: None,
                        not_activated: Default::default(),
                        exchange: Arc::new(StaffExchange),
                        staff: None,
                        forward: plugins.forward.clone(),
                    }))
                }
            }
            let body = if action == "activate" { format!("code={CODE}") } else { String::new() };
            let seen = send(state, "POST", &format!("{HOME}/{action}"), &body, Some(&format!("https://{HOST}"))).await;
            assert!(seen.status.is_client_error() || seen.status.is_server_error());
            f.no_secrets(&seen);
        }
    }
    assert_eq!(f.authority.calls.load(SeqCst), 0);
}

#[tokio::test]
async fn an_administrator_without_the_manage_right_never_spends_a_code() {
    let f = Activation::new();
    f.desk.backend.manage.store(false, SeqCst);
    assert_eq!(send(f.state.clone(), "GET", HOME, "", None).await.status, StatusCode::OK, "reads still work");
    assert_eq!(f.activate().await.status, StatusCode::FORBIDDEN);
    assert_eq!(f.post("receipt", "").await.status, StatusCode::FORBIDDEN);
    assert_eq!(f.authority.calls.load(SeqCst), 0);
    assert!(!f.path.exists());
}

/// Holds the first reply for this path until the test releases it.
struct LateReply(&'static str, Arc<Wire>, std::sync::mpsc::SyncSender<()>, Mutex<Option<std::sync::mpsc::Receiver<()>>>);
impl PluginForward for LateReply {
    fn forward(&self, request: Upstream) -> Result<Reply, ForwardError> {
        let hold = request.path == self.0;
        let reply = self.1.forward(request);
        if hold && let Some(release) = self.3.lock().unwrap().take() {
            self.2.send(()).unwrap();
            release.recv().unwrap();
        }
        reply
    }
}
#[tokio::test]
async fn a_late_missing_reply_does_not_hide_plugins_after_an_install() {
    let mut f = Activation::new();
    let ((held, is_held), (release, released)) = (std::sync::mpsc::sync_channel(1), std::sync::mpsc::channel());
    let plugins = f.state.plugins.as_ref().unwrap();
    f.state.plugins = Some(Arc::new(PluginState {
        catalogue: None,
        not_activated: Default::default(),
        exchange: plugins.exchange.clone(),
        staff: plugins.staff.clone(),
        forward: Arc::new(LateReply("/staff/v1/plugins", f.desk.wire.clone(), held, Mutex::new(Some(released)))),
    }));
    let mut state = f.state.clone();
    state.bridge = Arc::new(StaffStub);
    let late = tokio::spawn(async move { send(state, "GET", "/app/plugins", "", None).await });
    tokio::task::spawn_blocking(move || is_held.recv().unwrap()).await.unwrap();
    assert_eq!(f.activate().await.status, StatusCode::OK);
    release.send(()).unwrap();
    assert_eq!(late.await.unwrap().status, StatusCode::NOT_FOUND);
    assert!(f.staff("/app/").await.body.contains("href=\"/app/plugins\""));
}

#[tokio::test]
async fn a_write_result_stays_visible_when_the_receipt_disappears() {
    let mut f = Activation::new();
    assert_eq!(f.activate().await.status, StatusCode::OK);
    f.desk.install(&manifest()).await;
    assert_eq!(f.desk.admin(&format!("{ADMIN}/keys/api_key"), &format!("value={KEY}")).await.status, StatusCode::OK);
    assert_eq!(f.desk.admin(&format!("{ADMIN}/access"), &format!("staff={ADA}&allow=true")).await.status, StatusCode::OK);
    let confirm = hidden_fields(&f.desk.submit(&write_fields()).await.body);
    let ((held, is_held), (release, released)) = (std::sync::mpsc::sync_channel(1), std::sync::mpsc::channel());
    let plugins = f.state.plugins.as_ref().unwrap();
    f.state.plugins = Some(Arc::new(PluginState {
        catalogue: None,
        not_activated: Default::default(),
        exchange: plugins.exchange.clone(),
        staff: plugins.staff.clone(),
        forward: Arc::new(LateReply("/staff/v1/plugins/firm.demo/actions/file", f.desk.wire.clone(), held, Mutex::new(Some(released)))),
    }));
    let mut state = f.state.clone();
    state.bridge = Arc::new(StaffStub);
    let body = submit_body(&confirm, ("confirm", "file"));
    let origin = format!("https://{HOST}");
    // The backend's answer is not usable, so the outcome of the write is unknown.
    f.desk.backend.answer(200, &json!("unusable"));
    let write = tokio::spawn(async move { send(state, "POST", PAGE, &body, Some(&origin)).await });
    tokio::task::spawn_blocking(move || is_held.recv().unwrap()).await.unwrap();
    std::fs::remove_file(&f.path).unwrap();
    assert_eq!(f.staff("/app/plugins").await.status, StatusCode::NOT_FOUND);
    release.send(()).unwrap();
    let seen = write.await.unwrap();
    assert_eq!(f.desk.backend.requests().len(), 1, "the write was sent");
    assert!(seen.body.contains("Outcome unknown") && !seen.body.contains("Page not found"), "{}", seen.body);
}

#[tokio::test]
async fn a_generic_failure_does_not_show_plugins_before_activation() {
    struct Fails(Arc<Wire>, AtomicBool);
    impl PluginForward for Fails {
        fn forward(&self, request: Upstream) -> Result<Reply, ForwardError> {
            if self.1.load(SeqCst) {
                return Ok(Reply { status: 503, body: br#"{"version":2,"error":{"code":"unavailable"}}"#.to_vec() });
            }
            self.0.forward(request)
        }
    }
    let mut f = Activation::new();
    let plugins = f.state.plugins.as_ref().unwrap();
    let wire = Arc::new(Fails(f.desk.wire.clone(), AtomicBool::new(false)));
    f.state.plugins = Some(Arc::new(PluginState {
        catalogue: None,
        not_activated: Default::default(),
        exchange: plugins.exchange.clone(),
        staff: plugins.staff.clone(),
        forward: wire.clone(),
    }));
    assert_eq!(f.staff("/app/plugins").await.status, StatusCode::NOT_FOUND);
    wire.1.store(true, SeqCst);
    assert_eq!(f.staff("/app/plugins").await.status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(!f.staff("/app/").await.body.contains("href=\"/app/plugins\""));
}

#[tokio::test]
async fn form_validation_and_configuration_precede_the_management_read() {
    let f = Activation::new();
    for (action, body, status) in [
        ("activate", "code=", StatusCode::BAD_REQUEST),
        ("activate", "code=%3Cprivate%3E", StatusCode::BAD_REQUEST),
        ("activate", "code=one&code=two", StatusCode::BAD_REQUEST),
        ("activate", "code=one&extra=private", StatusCode::BAD_REQUEST),
        ("receipt", "code=private", StatusCode::BAD_REQUEST),
        ("activate", &format!("code={}", "a".repeat(300)), StatusCode::BAD_REQUEST),
        ("activate", &format!("code={}", "a".repeat(5000)), StatusCode::PAYLOAD_TOO_LARGE),
    ] {
        assert_eq!(f.post(action, body).await.status, status);
    }
    let mut state = f.state.clone();
    state.licence = None;
    let seen = send(state, "POST", &format!("{HOME}/activate"), "code=", Some(&format!("https://{HOST}"))).await;
    assert_eq!(seen.status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(seen.body.contains("The person who installed Linchpin must connect the licence"));
    assert_eq!(f.authority.calls.load(SeqCst), 0);
    assert!(f.desk.wire.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn module_errors_are_specific_and_never_echo_private_values() {
    let f = Activation::new();
    for (error, words, status) in [
        (LicenceError::CodeRefused, "activation code or the deployment credential was refused", StatusCode::FORBIDDEN),
        (LicenceError::NotLinked, "no linked receipt", StatusCode::FORBIDDEN),
        (LicenceError::CredentialMismatch, "credential was refused", StatusCode::FORBIDDEN),
        (LicenceError::NotRenewable, "five-year term limit", StatusCode::CONFLICT),
        (LicenceError::RateLimited, "Too many requests", StatusCode::TOO_MANY_REQUESTS),
        (LicenceError::Unavailable, "code may already be used", StatusCode::SERVICE_UNAVAILABLE),
    ] {
        *f.authority.error.lock().unwrap() = Some(error);
        let seen = f.activate().await;
        assert_eq!(seen.status, status);
        assert!(seen.body.contains(words));
        assert!(seen.body.contains("Get the current receipt"));
        assert!(!seen.body.contains("Nothing was changed"));
    }
    let secret = Receipt { receipt: RECEIPT.into(), revision: 1, expires_at: 0 };
    assert!(!format!("{secret:?}").contains(RECEIPT));
}

/// An accepted install whose response is lost; the browser must use receipt fetch.
struct LostInstall(Arc<Wire>, AtomicBool);
impl PluginForward for LostInstall {
    fn forward(&self, request: Upstream) -> Result<Reply, ForwardError> {
        let install = request.method == Method::Put && request.path == "/management/v1/receipt";
        let reply = self.0.forward(request)?;
        if install && self.1.swap(false, SeqCst) { Err(ForwardError::Unknown) } else { Ok(reply) }
    }
}
#[tokio::test]
async fn lost_install_after_an_accepted_code_recovers_by_fetching_the_current_receipt() {
    let mut f = Activation::new();
    let plugins = f.state.plugins.as_ref().unwrap();
    f.state.plugins = Some(Arc::new(PluginState {
        catalogue: None,
        not_activated: Default::default(),
        exchange: plugins.exchange.clone(),
        staff: plugins.staff.clone(),
        forward: Arc::new(LostInstall(f.desk.wire.clone(), AtomicBool::new(true))),
    }));
    let lost = f.activate().await;
    assert_eq!(lost.status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(lost.body.contains("install is not confirmed") && lost.body.contains("Use Get the current receipt"));
    assert!(!lost.body.contains("Nothing was changed"));
    let first = std::fs::read(&f.path).unwrap();
    assert_eq!(f.post("receipt", "").await.status, StatusCode::OK);
    assert_eq!(std::fs::read(&f.path).unwrap(), first);
    assert_eq!(f.authority.calls.load(SeqCst), 2);
    let audit = send(f.state.clone(), "GET", "/app/admin/plugins/audit", "", None).await;
    f.no_secrets(&audit);
    assert!(audit.body.contains("receipt_installed"));
}

#[tokio::test]
async fn lost_licensing_answer_can_recover_without_reusing_the_code() {
    let f = Activation::new();
    *f.authority.error.lock().unwrap() = Some(LicenceError::Unavailable);
    assert!(f.activate().await.body.contains("code may already be used"));
    assert!(!f.path.exists());
    *f.authority.error.lock().unwrap() = None;
    assert_eq!(f.post("receipt", "").await.status, StatusCode::OK);
    assert_eq!(std::fs::read_to_string(&f.path).unwrap(), token("first"));
}

#[tokio::test]
async fn activation_forms_remain_available_in_every_module_state() {
    let f = Activation::new();
    for state in [None, Some(token("first")), Some(token("expired")), Some("unverifiable".into())] {
        if let Some(state) = state {
            std::fs::write(&f.path, state).unwrap();
        }
        let seen = send(f.state.clone(), "GET", HOME, "", None).await;
        assert_eq!(seen.status, StatusCode::OK);
        assert!(seen.body.contains("Activation code</label>") && seen.body.contains("Get the current receipt</button>"));
        assert!(!seen.body.contains("<script") || !seen.body.contains("activation-code.value"));
        f.no_secrets(&seen);
    }
}

// The real HTTP client is exercised only against loopback. Capture the exact JSON bodies.
fn http_authority(status: u16, response: String) -> (HttpLicenceAuthority, std::thread::JoinHandle<(String, Value)>, tempfile::TempDir) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
        let mut raw = Vec::new();
        let mut buffer = [0; 4096];
        loop {
            let n = stream.read(&mut buffer).unwrap();
            assert!(n > 0);
            raw.extend_from_slice(&buffer[..n]);
            if let Some(end) = raw.windows(4).position(|x| x == b"\r\n\r\n") {
                let head = String::from_utf8(raw[..end].to_vec()).unwrap();
                let length: usize = head
                    .lines()
                    .find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap()))
                    .unwrap();
                if raw.len() >= end + 4 + length {
                    let body = serde_json::from_slice(&raw[end + 4..end + 4 + length]).unwrap();
                    write!(
                        stream,
                        "HTTP/1.1 {status} Answer\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
                        response.len()
                    )
                    .unwrap();
                    return (head.lines().next().unwrap().into(), body);
                }
            }
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let credential: Credential = load_or_create_credential(&dir.path().join("credential")).unwrap();
    let client = HttpLicenceAuthority::new(format!("http://{address}"), vectors()["deployment"].as_str().unwrap().into(), credential);
    (client, handle, dir)
}

#[test]
fn module_http_request_bodies_use_the_credential_not_its_hash() {
    let logged = logs();
    for (activate, module, name) in [
        (true, Module::ExternalPlugins, "external_plugins"),
        (false, Module::ExternalPlugins, "external_plugins"),
        (true, Module::Draft, "draft"),
        (false, Module::Draft, "draft"),
        (true, Module::Finance, "finance"),
        (false, Module::Finance, "finance"),
        (true, Module::Chat, "chat"),
        (false, Module::Chat, "chat"),
        (true, Module::Time, "time"),
        (false, Module::Time, "time"),
    ] {
        let response = json!({"receipt": RECEIPT, "revision": 1, "expires_at": 1924992000}).to_string();
        let (client, handle, dir) = http_authority(200, response);
        let raw = std::fs::read_to_string(dir.path().join("credential")).unwrap();
        let receipt = if activate { client.activate_module(module, CODE) } else { client.fetch_module(module) }.unwrap();
        assert_eq!(receipt.receipt, RECEIPT);
        let (request, body) = handle.join().unwrap();
        let action = if activate { "activate" } else { "receipt" };
        assert_eq!(request, format!("POST /v1/module/{name}/{action} HTTP/1.1"));
        let mut expected = json!({"deployment": vectors()["deployment"], "credential": raw});
        if activate {
            expected["code"] = json!(CODE);
        }
        assert_eq!(body, expected);
        let text = logged.lock().unwrap();
        for secret in [CODE, &raw, RECEIPT] {
            assert!(!text.contains(secret));
        }
    }
}

#[test]
fn module_http_failures_are_redacted_and_map_the_authority_statuses() {
    for activate in [true, false] {
        for (status, expected) in [
            (403, if activate { LicenceError::CodeRefused } else { LicenceError::NotLinked }),
            (409, LicenceError::NotRenewable),
            (429, LicenceError::RateLimited),
            (503, LicenceError::Unavailable),
            (200, LicenceError::Unavailable),
        ] {
            let logged = logs();
            let (client, handle, dir) = http_authority(status, format!("{CODE} {CREDENTIAL} {RECEIPT}"));
            let raw = std::fs::read_to_string(dir.path().join("credential")).unwrap();
            let module = Module::Draft;
            let error = if activate { client.activate_module(module, CODE) } else { client.fetch_module(module) }.unwrap_err();
            handle.join().unwrap();
            assert_eq!(error, expected);
            let error = format!("{error:?}");
            let text = logged.lock().unwrap();
            for secret in [CODE, CREDENTIAL, RECEIPT, &raw] {
                assert!(!error.contains(secret) && !text.contains(secret));
            }
        }
    }
}

#[tokio::test]
async fn a_refused_receipt_keeps_the_installed_file_and_offers_fetch_recovery() {
    let f = Activation::new();
    assert_eq!(f.activate().await.status, StatusCode::OK);
    let installed = std::fs::read(&f.path).unwrap();
    for raw in [token("expired"), format!("{RECEIPT}-{CODE}-{CREDENTIAL}")] {
        *f.authority.receipt.lock().unwrap() = raw;
        let seen = f.activate().await;
        assert_eq!(seen.status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(seen.body.contains("accepted the code") && seen.body.contains("Use Get the current receipt"));
        assert!(seen.body.contains("refused the receipt") && !seen.body.contains("not confirmed"));
        assert!(!seen.body.contains("Nothing was changed"));
        let fetched = f.post("receipt", "").await;
        assert!(fetched.body.contains("refused the receipt") && !fetched.body.contains("not confirmed"));
        assert_eq!(std::fs::read(&f.path).unwrap(), installed);
    }
    let audit = send(f.state.clone(), "GET", "/app/admin/plugins/audit", "", None).await;
    f.no_secrets(&audit);
    assert!(audit.body.contains("receipt_install_refused"));
}

#[tokio::test]
async fn failed_install_before_delivery_recovers_by_fetching_the_current_receipt() {
    struct FailedInstall(Arc<Wire>, AtomicBool);
    impl PluginForward for FailedInstall {
        fn forward(&self, request: Upstream) -> Result<Reply, ForwardError> {
            if request.method == Method::Put && request.path == "/management/v1/receipt" && self.1.swap(false, SeqCst) {
                Err(ForwardError::NotSent)
            } else {
                self.0.forward(request)
            }
        }
    }
    let mut f = Activation::new();
    let plugins = f.state.plugins.as_ref().unwrap();
    f.state.plugins = Some(Arc::new(PluginState {
        catalogue: None,
        not_activated: Default::default(),
        exchange: plugins.exchange.clone(),
        staff: plugins.staff.clone(),
        forward: Arc::new(FailedInstall(f.desk.wire.clone(), AtomicBool::new(true))),
    }));
    let seen = f.activate().await;
    assert_eq!(seen.status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(seen.body.contains("accepted the code") && seen.body.contains("Use Get the current receipt"));
    assert!(!f.path.exists());
    assert_eq!(f.post("receipt", "").await.status, StatusCode::OK);
    assert!(f.path.exists());
}
