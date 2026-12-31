//! Criterion 21: one synthetic run from activation to a CanLII lookup.
//! Browser routes only, real plugin service with a mount, real CanLII
//! adapter reading the projected key file, and a loopback fake CanLII.
//! No live CanLII call; all keys, codes and receipts are synthetic.

use super::plugins::real::InProcess;
use super::plugins::{ADA, DELEGATED, Seen, encode, hidden, logs, send};
use super::*;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use linchpin_app::licence::{HttpLicenceAuthority, LicenceError, Receipt, load_credential};
use linchpin_app::router::LicenceState;
use linchpin_auth_client::admission::{Phase, PluginOperation};
use linchpin_auth_client::entitlement::ModuleId;
use linchpin_canlii_plugin::{Admission, AdmissionGate, CanliiService, MANIFEST};
use linchpin_plugin_contract::sha256_hex;
use linchpin_plugins_service::receipt::ReceiptFile;
use linchpin_plugins_service::{Boundary, Failure, Outcome};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

const HOME: &str = "/app/admin/plugins";
const PAGE: &str = "/app/plugins/firm.canlii";
const ADMIN: &str = "/app/admin/plugins/packages/firm.canlii";
const DESTINATION: &str = "https://canlii.internal.example/v2/action";
const FAKE_KEY: &str = "FULL-RUN-FAKE-KEY";
const CASE: &str = "2024onsc1";
const CODE: &str = "FULL-RUN-SYNTHETIC-CODE";
const CREDENTIAL: &str = "FULL-RUN-SYNTHETIC-CREDENTIAL";

fn vectors() -> Value {
    serde_json::from_str(include_str!("plugin-activation-receipts.json")).unwrap()
}
fn token(name: &str) -> String {
    vectors()[name].as_str().unwrap().to_owned()
}

struct AllowAll;
impl AdmissionGate for AllowAll {
    fn check(&self, _: &str, _: &str) -> Admission {
        Admission::Allowed
    }
}

/// The first code gives the first receipt. The next one gives the renewed receipt.
struct FullAuthority {
    receipts: Mutex<Vec<String>>,
}
impl LicenceAuthority for FullAuthority {
    fn activate_code(&self, _: &str) -> Result<Receipt, LicenceError> {
        panic!("bundle route called")
    }
    fn fetch(&self) -> Result<Receipt, LicenceError> {
        panic!("bundle route called")
    }
    fn activate_module(&self, _: Module, code: &str) -> Result<Receipt, LicenceError> {
        assert_eq!(code, CODE);
        Ok(Receipt { receipt: self.receipts.lock().unwrap().remove(0), revision: 1, expires_at: 1924992000 })
    }
    fn fetch_module(&self, _: Module) -> Result<Receipt, LicenceError> {
        panic!("not part of this run")
    }
}

struct CanliiFirm {
    receipt: Arc<ReceiptFile>,
    svc: Arc<CanliiService<AllowAll>>,
}
impl Boundary for CanliiFirm {
    fn authenticate(&self, bearer: &str, operation: PluginOperation, _: Phase) -> Outcome<String> {
        match (operation, bearer) {
            (PluginOperation::Manage | PluginOperation::Inspect, DELEGATED) => Ok("administrator".into()),
            (PluginOperation::List | PluginOperation::Run, STAFF) => Ok(ADA.into()),
            _ => Err(Failure::Denied),
        }
    }
    fn install_receipt(&self, _: ModuleId, raw: &str) -> Outcome<()> {
        self.receipt.install(raw)
    }
    fn require_active_module(&self, _: ModuleId) -> Outcome<()> {
        self.receipt.require_active()
    }
    fn destination(&self, package: &str) -> Option<&str> {
        (package == "firm.canlii").then_some(DESTINATION)
    }
    fn healthy(&self, _: &str) -> Outcome<()> {
        Ok(())
    }
    fn post(&self, _: &str, raw: &[u8]) -> Outcome<(u16, Vec<u8>)> {
        let (status, body) = self.svc.handle(raw, "agent", "staff");
        Ok((status, serde_json::to_vec(&body).unwrap()))
    }
}

struct FakeCanlii {
    base: String,
    seen: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    handle: Mutex<Option<std::thread::JoinHandle<()>>>,
}
fn fake_canlii() -> FakeCanlii {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let (seen2, stop2) = (seen.clone(), stop.clone());
    let handle = std::thread::spawn(move || {
        while !stop2.load(SeqCst) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    stream.set_nonblocking(false).ok();
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 8192];
                    if let Ok(n) = stream.read(&mut chunk) {
                        buf.extend_from_slice(&chunk[..n]);
                    }
                    let request = String::from_utf8_lossy(&buf).to_string();
                    let line = request.lines().next().unwrap_or("").to_string();
                    seen2.lock().unwrap().push(line.clone());
                    let body = if line.contains("caseCitator") {
                        let rel = if line.contains("citedCases") {
                            (
                                "citedCases",
                                r#"[{"citation":"2020 ONSC 9","url":"https://www.canlii.org/en/on/onsc/doc/2020/2020onsc9/2020onsc9.html"}]"#,
                            )
                        } else if line.contains("citingCases") {
                            (
                                "citingCases",
                                r#"[{"citation":"2025 ONSC 2","url":"https://www.canlii.org/en/on/onsc/doc/2025/2025onsc2/2025onsc2.html"}]"#,
                            )
                        } else {
                            (
                                "citedLegislations",
                                r#"[{"citation":"R.S.O. 1990, c. A1","url":"https://www.canlii.org/en/on/laws/rso/1990/c-a1/latest/1990c-a1.html"}]"#,
                            )
                        };
                        format!(r#"{{"{rel}": {arr}}}"#, rel = rel.0, arr = rel.1)
                    } else if line.contains("legislationBrowse") {
                        r#"{"url":"https://www.canlii.org/en/on/laws/rso/1990/c-a1/latest/1990c-a1.html","title":"Synthetic Statute","citation":"R.S.O. 1990, c. A1"}"#.to_owned()
                    } else {
                        r#"{"url":"https://www.canlii.org/en/on/onsc/doc/2024/2024onsc1/2024onsc1.html","title":"Synthetic Case","citation":"2024 ONSC 1 (CanLII)","decisionDate":"2024-01-02","type":"Decision"}"#.to_owned()
                    };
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
    FakeCanlii { base: format!("http://{addr}/v1"), seen, stop, handle: Mutex::new(Some(handle)) }
}

struct FullRun {
    _dir: tempfile::TempDir,
    _wire: Arc<Wire>,
    state: AppState,
    path: std::path::PathBuf,
    upstream: FakeCanlii,
    secrets: Vec<String>,
    /// Each receipt that was installed during the run.
    receipts: Mutex<Vec<String>>,
}

/// Removes the fake key from the query of each `http://127.0.0.1:<port>/v1/…` address, and nothing else.
fn without_address_key(log: &str) -> String {
    let mut parts = log.split("http://127.0.0.1:");
    let mut kept = parts.next().unwrap_or("").to_owned();
    for part in parts {
        let end = part.find(|c: char| c.is_whitespace() || c == '"' || c == ',').unwrap_or(part.len());
        let (address, rest) = part.split_at(end);
        let allowed = address
            .strip_suffix(&format!("?api_key={FAKE_KEY}"))
            .filter(|before| !before.contains('?') && before.split_once('/').is_some_and(|(_, path)| path.starts_with("v1/")));
        kept.push_str(allowed.unwrap_or(address));
        kept.push_str(rest);
    }
    kept
}

impl FullRun {
    fn new(authority: Arc<dyn LicenceAuthority>, deployment: String, keys: Vec<(String, [u8; 32])>, secrets: Vec<String>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let receipt = ReceiptFile::new(dir.path().join("module-receipt"), deployment, keys.into_iter().collect());
        let mount = dir.path().join("canlii-mount");
        let upstream = fake_canlii();
        let svc = Arc::new(CanliiService::with_secret_file(AllowAll, upstream.base.clone(), mount.join("canlii"), std::time::Duration::from_secs(5)));
        let path = dir.path().join("module-receipt");
        let service = linchpin_plugins_service::Service::open_with_mount(
            &dir.path().join("plugins.sqlite"),
            CanliiFirm { receipt: Arc::new(receipt), svc },
            &mount,
        )
        .unwrap();
        let service = InProcess(linchpin_plugins_service::routes(Arc::new(service)), tokio::runtime::Handle::current());
        let wire = Arc::new(Wire { service, calls: Mutex::default(), tamper: Mutex::default(), old_view: Mutex::default() });
        let mut state = make_state(true);
        state.plugins = Some(Arc::new(PluginState {
            catalogue: None,
            not_activated: Default::default(),
            exchange: Arc::new(super::plugins::Exchange),
            staff: Some(Arc::new(StaffExchange)),
            forward: wire.clone(),
        }));
        state.members = Some(Arc::new(super::plugins::Directory));
        state.licence = Some(Arc::new(LicenceState { authority, fingerprint: CREDENTIAL.into(), installer: None }));
        Self { _dir: dir, _wire: wire, state, path, upstream, secrets, receipts: Mutex::default() }
    }

    fn synthetic() -> Self {
        let data = vectors();
        let public: [u8; 32] = URL_SAFE_NO_PAD.decode(data["public_key"].as_str().unwrap()).unwrap().try_into().unwrap();
        let authority: Arc<dyn LicenceAuthority> = Arc::new(FullAuthority { receipts: Mutex::new(vec![token("first"), token("renewed")]) });
        Self::new(
            authority,
            data["deployment"].as_str().unwrap().into(),
            vec![(data["key_id"].as_str().unwrap().into(), public)],
            vec![CODE.into(), CREDENTIAL.into(), token("first"), token("renewed")],
        )
    }

    fn no_secrets(&self, seen: &Seen) {
        // The CanLII backend is a separate program without a logger. Here it shares this process, and `ureq`
        // writes a full request address at trace level. Remove only the key in an address of a fake server.
        // The two tests share this log, so the address can be from the other one.
        let logged = without_address_key(&logs().lock().unwrap());
        let mut receipts = self.receipts.lock().unwrap();
        if let Ok(installed) = std::fs::read_to_string(&self.path)
            && !receipts.contains(&installed)
        {
            receipts.push(installed);
        }
        for secret in self.secrets.iter().map(String::as_str).chain([FAKE_KEY, DELEGATED, STAFF]).chain(receipts.iter().map(String::as_str)) {
            let places = [("body", &seen.body), ("headers", &seen.headers), ("logs", &logged)];
            for (place, text) in places {
                // Names the synthetic value by its start only, because the receipt can be a real test receipt.
                assert!(!text.contains(secret), "the secret that starts with {:.6} is in the {place}", secret);
            }
        }
    }
    async fn admin(&self, uri: &str, body: &str) -> Seen {
        let seen = send(self.state.clone(), "POST", uri, body, Some(&format!("https://{HOST}"))).await;
        self.no_secrets(&seen);
        seen
    }
    fn requests(&self) -> Vec<String> {
        self.upstream.seen.lock().unwrap().clone()
    }
    async fn admin_get(&self, uri: &str) -> Seen {
        let seen = send(self.state.clone(), "GET", uri, "", None).await;
        self.no_secrets(&seen);
        seen
    }
    async fn staff_get(&self, uri: &str) -> Seen {
        let mut state = self.state.clone();
        state.bridge = Arc::new(StaffStub);
        let seen = send(state, "GET", uri, "", None).await;
        self.no_secrets(&seen);
        seen
    }
    async fn staff_post(&self, body: &str) -> Seen {
        let mut state = self.state.clone();
        state.bridge = Arc::new(StaffStub);
        let seen = send(state, "POST", PAGE, body, Some(&format!("https://{HOST}"))).await;
        self.no_secrets(&seen);
        seen
    }
    async fn activate(&self, code: &str) -> Seen {
        self.admin(&format!("{HOME}/activate"), &format!("code={}", encode(code))).await
    }
    async fn install_canlii(&self) {
        let version = format!("{ADMIN}/versions/{}", sha256_hex(MANIFEST.as_bytes()));
        assert_eq!(self.admin("/app/admin/plugins/upload", &format!("manifest={}", encode(MANIFEST))).await.status, StatusCode::SEE_OTHER);
        let review = self.admin_get(&version).await.body;
        for shown in [
            sha256_hex(MANIFEST.as_bytes()).as_str(),
            DESTINATION,
            "research_case<div>Operation: canlii.research_case</div><div>Inputs: database_id, case_id</div></th><td role=\"cell\" class=\"cell-fact\">Reads data</td>",
            "graph_case<div>Operation: canlii.graph_case</div><div>Inputs: database_id, case_id</div></th><td role=\"cell\" class=\"cell-fact\">Reads data</td>",
            "research_statute<div>Operation: canlii.research_statute</div><div>Inputs: database_id, statute_id</div></th><td role=\"cell\" class=\"cell-fact\">Reads data</td>",
            "www.canlii.org",
            "canlii.ca",
            "CanLII API key (api_key), required",
            "Not approved.",
        ] {
            assert!(review.contains(shown), "the review does not show {shown}: {review}");
        }
        assert_ne!(self.admin(&format!("{version}/enable"), "").await.status, StatusCode::OK, "enabled without an approval");
        let form = format!("confirm={}&destination={}", encode(&hidden(&review, "confirm")), encode(DESTINATION));
        assert_eq!(self.admin(&format!("{version}/install"), &form).await.status, StatusCode::OK);
    }
    async fn submit(&self, fields: &[(&str, &str)]) -> Seen {
        let revision = hidden(&self.staff_get(PAGE).await.body, "revision");
        self.staff_post(&form(&[&[("revision", revision.as_str())], fields].concat())).await
    }
    fn stop(&self) {
        self.upstream.stop.store(true, SeqCst);
        self.upstream.handle.lock().unwrap().take().unwrap().join().unwrap();
    }
}

/// The full run that both tests share. `codes[0]` activates and `codes[1]` renews.
/// With `expired`, that receipt replaces the installed one before the renewal.
async fn full_run(run: &FullRun, codes: &[String], expired: Option<String>) {
    not_activated(run).await;
    assert_eq!(run.activate(&codes[0]).await.status, StatusCode::OK);
    run.install_canlii().await;
    give_access_and_key(run).await;
    look_up_everything(run).await;
    if let Some(expired) = expired {
        expire(run, expired).await;
    }
    renew(run, &codes[1]).await;
    audit_has_steps_without_input(run).await;
}

async fn not_activated(run: &FullRun) {
    assert!(run.admin_get(HOME).await.body.contains("Not activated"));
    for path in ["/app/plugins", PAGE] {
        let seen = run.staff_get(path).await;
        assert_eq!(seen.status, StatusCode::NOT_FOUND);
        assert!(seen.body.contains("Page not found") && !seen.body.contains("href=\"/app/plugins\""));
    }
}

async fn give_access_and_key(run: &FullRun) {
    // Staff without access do not see the plugin and cannot use it.
    assert!(!run.staff_get("/app/plugins").await.body.contains("CanLII research"));
    assert_eq!(run.staff_get(PAGE).await.status, StatusCode::FORBIDDEN);
    let direct = [("revision", "none"), ("f:database_id", "onsc"), ("f:case_id", CASE), ("run", "research_case")];
    assert_eq!(run.staff_post(&form(&direct)).await.status, StatusCode::FORBIDDEN);
    // The administrator gives access and adds the key.
    assert_eq!(run.admin(&format!("{ADMIN}/access"), &format!("staff={ADA}&allow=true")).await.status, StatusCode::OK);
    assert!(run.staff_get(PAGE).await.body.contains("Key missing."));
    assert_eq!(run.admin(&format!("{ADMIN}/keys/api_key"), &format!("value={FAKE_KEY}")).await.status, StatusCode::OK);
}

async fn look_up_everything(run: &FullRun) {
    // The staff member opens the plugin. Nothing goes to CanLII before the button.
    assert!(run.staff_get("/app/plugins").await.body.contains("CanLII research"));
    let page = run.staff_get(PAGE).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains(DESTINATION) && !page.body.contains("Key missing."));
    assert_eq!(run.requests(), Vec::<String>::new());

    look_up_case(run).await;
    assert_eq!(run.requests(), [canlii_request("caseBrowse/en/onsc/2024onsc1/")]);
    let seen = run.submit(&[("f:database_id", "ons"), ("f:statute_id", "rso-1990-c-a1"), ("run", "research_statute")]).await;
    assert_eq!(seen.status, StatusCode::OK, "{}", seen.body);
    assert!(seen.body.contains("Synthetic Statute") && seen.body.contains("Source: CanLII. Operation: canlii.research_statute."));
    assert_eq!(run.requests()[1..], [canlii_request("legislationBrowse/en/ons/rso-1990-c-a1/")]);
    let seen = run.submit(&[("f:database_id", "onsc"), ("f:case_id", CASE), ("run", "graph_case")]).await;
    assert_eq!(seen.status, StatusCode::OK, "{}", seen.body);
    for shown in ["Source: CanLII. Operation: canlii.graph_case.", "Cited cases", "2020 ONSC 9", "Citing cases", "2025 ONSC 2", "Cited legislation"] {
        assert!(seen.body.contains(shown), "{shown}: {}", seen.body);
    }
    let graph = [
        "caseBrowse/en/onsc/2024onsc1/",
        "caseCitator/en/onsc/2024onsc1/citedCases",
        "caseCitator/en/onsc/2024onsc1/citingCases",
        "caseCitator/en/onsc/2024onsc1/citedLegislations",
    ];
    assert_eq!(run.requests()[2..], graph.map(canlii_request));
}

async fn expire(run: &FullRun, expired: String) {
    // The staff member opened the page before the module expired.
    let open = hidden(&run.staff_get(PAGE).await.body, "revision");
    let before = run.requests();
    std::fs::write(&run.path, expired).unwrap();
    let late = [("revision", open.as_str()), ("f:database_id", "onsc"), ("f:case_id", CASE), ("run", "research_case")];
    let refused = run.staff_post(&form(&late)).await;
    assert_eq!(refused.status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(!refused.body.contains("Synthetic Case"));
    assert_eq!(run.requests(), before, "a call after the expiry");
    let paused = run.staff_get(PAGE).await;
    assert_eq!(paused.status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(paused.body.contains("Plugins are paused. Contact your administrator."));
    assert!(run.admin_get(HOME).await.body.contains("Expired: External Plugins activation has expired."));
}

/// The key, the approval and the access stay.
async fn renew(run: &FullRun, code: &str) {
    let before = std::fs::read(&run.path).unwrap();
    assert_eq!(run.activate(code).await.status, StatusCode::OK);
    assert_ne!(std::fs::read(&run.path).unwrap(), before, "the renewal installs a new receipt");
    let earlier = run.requests().len();
    look_up_case(run).await;
    assert_eq!(run.requests()[earlier..], [canlii_request("caseBrowse/en/onsc/2024onsc1/")]);
}

/// `admin_get` checks for secrets.
async fn audit_has_steps_without_input(run: &FullRun) {
    let audit = run.admin_get("/app/admin/plugins/audit").await;
    assert_eq!(audit.status, StatusCode::OK);
    let list: Value = serde_json::from_str(&audit.body).unwrap();
    let mut events = list["events"].as_array().unwrap().iter().map(|event| event["decision"].as_str().unwrap()).collect::<Vec<_>>();
    events.reverse();
    let mut expected = vec!["receipt_install_requested", "receipt_installed", "uploaded", "approved", "ready", "access_granted"];
    expected.extend(["key_set_requested", "key_set"]);
    expected.extend(["dispatching", "result"].repeat(3));
    expected.extend(["receipt_install_requested", "receipt_installed", "dispatching", "result"]);
    assert_eq!(events, expected);
    for input in [CASE, "rso-1990-c-a1"] {
        assert!(!audit.body.contains(input));
    }
}

fn canlii_request(path: &str) -> String {
    format!("GET /v1/{path}?api_key={FAKE_KEY} HTTP/1.1")
}

async fn look_up_case(run: &FullRun) {
    let seen = run.submit(&[("f:database_id", "onsc"), ("f:case_id", CASE), ("run", "research_case")]).await;
    assert_eq!(seen.status, StatusCode::OK, "{}", seen.body);
    for shown in [
        "<h3>Synthetic Case</h3>",
        "<dt>Citation</dt><dd>2024 ONSC 1 (CanLII)</dd>",
        "Source: CanLII. Operation: canlii.research_case. Time: <time datetime=\"",
        "<a href=\"https://www.canlii.org/en/on/onsc/doc/2024/2024onsc1/2024onsc1.html\" target=\"_blank\" rel=\"noopener noreferrer\">",
    ] {
        assert!(seen.body.contains(shown), "{shown}: {}", seen.body);
    }
}

#[tokio::test]
async fn full_run_from_activation_to_a_canlii_lookup() {
    let run = FullRun::synthetic();
    full_run(&run, &[CODE.into(), CODE.into()], Some(token("expired"))).await;
    run.stop();
}

#[test]
fn the_log_check_permits_the_key_only_in_a_fake_server_address() {
    let address = format!("http://127.0.0.1:9/v1/caseBrowse/en/onsc/1/?api_key={FAKE_KEY}");
    assert!(!without_address_key(&format!("GET {address} sent")).contains(FAKE_KEY));
    for leak in [
        format!("GET {address} body api_key={FAKE_KEY}"),
        format!("?api_key={FAKE_KEY}"),
        format!("http://127.0.0.1:9/other?api_key={FAKE_KEY}"),
        format!("http://127.0.0.1:9/other?return=/v1/?api_key={FAKE_KEY}"),
        format!("http://127.0.0.1:9/v1/x?q=1?api_key={FAKE_KEY}"),
    ] {
        assert!(without_address_key(&leak).contains(FAKE_KEY), "{leak}");
    }
}

#[tokio::test]
#[ignore = "needs a real licensing service; see docs/progress/external-plugins-full-run.md"]
async fn full_run_with_the_real_licensing_service() {
    let env = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
    let origin = env("FULL_RUN_LICENCE_ORIGIN");
    let deployment = env("FULL_RUN_DEPLOYMENT");
    let credential = load_credential(std::path::Path::new(&env("FULL_RUN_CREDENTIAL_FILE"))).unwrap();
    let mut secrets = vec![std::fs::read_to_string(env("FULL_RUN_CREDENTIAL_FILE")).unwrap().trim().to_owned()];
    let codes: Vec<String> = std::fs::read_to_string(env("FULL_RUN_CODE_FILE")).unwrap().lines().map(str::to_owned).collect();
    assert_eq!(codes.len(), 2, "code file holds one code per line: first, then renewal");
    secrets.extend(codes.iter().cloned());
    let public: [u8; 32] = URL_SAFE_NO_PAD.decode(env("FULL_RUN_LM1_PUBLIC_KEY")).unwrap().try_into().unwrap();
    let authority: Arc<dyn LicenceAuthority> = Arc::new(HttpLicenceAuthority::new(origin, deployment.clone(), credential));
    let run = FullRun::new(authority, deployment, vec![(env("FULL_RUN_LM1_KEY_ID"), public)], secrets);
    // This service cannot issue an expired receipt, so the renewal runs while the module is active.
    full_run(&run, &codes, None).await;
    run.stop();
}
