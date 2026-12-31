//! The installation of Finance and Time from the staff app: a pretend licensing service on a loopback port, a pretend
//! installer that reads the folder, and a plugin service that records what arrives.
use super::plugins::{Directory, Exchange, Seen, send};
use super::*;
use axum::{Router, extract::Path as UrlPath, http::HeaderMap, routing::get, routing::post};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use linchpin_app::installer::Installer;
use linchpin_app::plugins::{PluginForward, Upstream};
use linchpin_app::router::{LicenceState, PluginState};
use linchpin_app::share::{ForwardError, Method, Reply};
use linchpin_app_package::{
    request::{Installed, Request as Asked, State as Phase, Status},
    sha256_hex,
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

const APP: &str = "/app/admin/plugins/apps/finance";
const FINANCE: &str = "linchpin.finance";

fn key() -> ring::signature::Ed25519KeyPair {
    ring::signature::Ed25519KeyPair::from_seed_unchecked(&[42; 32]).unwrap()
}

fn keys() -> &'static [linchpin_app_package::Key] {
    use ring::signature::KeyPair as _;
    let public: [u8; 32] = key().public_key().as_ref().try_into().unwrap();
    Box::leak(Box::new([("synthetic-app-install", public)]))
}

fn manifest(app: &str, revision: u64) -> String {
    let label = match app {
        "time" => "Time",
        "draft" => "Draft",
        _ => "Finance",
    };
    json!({"schema": 2, "type": "app", "id": format!("linchpin.{app}"), "version": format!("{revision}.0.0"), "label": label, "app": app}).to_string()
}

fn archive(app: &str, revision: u64) -> Vec<u8> {
    format!("{app} image {revision}").into_bytes()
}

fn register_revision(app: &str) -> u64 {
    if app == "time" { 2 } else { 1 }
}

fn envelope(app: &str, revision: u64) -> String {
    let (archive, served) = (archive(app, revision), matches!(app, "finance" | "time" | "draft"));
    let package = json!({
        "schema": 1, "id": format!("linchpin.{app}"), "version": format!("{revision}.0.0"), "revision": revision, "state": "active",
        "host_contract": 1, "module": served.then_some(app),
        "app": served.then(|| json!({"manifest": manifest(app, revision), "signature": "A".repeat(86)})),
        "requires": if served && app != "draft" { json!([{"id": "linchpin.register", "revision": register_revision(app)}]) } else { json!([]) },
        "connections": if app=="draft" {json!(["auth","plugins"])} else if served { json!(["auth", "plugins", "register"]) } else { json!([]) },
        "service": {"image": format!("sha256:{}", sha256_hex(&archive)), "archive": {"sha256": sha256_hex(&archive), "bytes": archive.len()},
            "command": if app=="draft" {json!(["/opt/linchpin/bin/linchpin-draft-service","/instance/config/draft.json"])} else {json!([format!("/opt/linchpin/bin/linchpin-{app}")])},
            "folders": if app=="draft" {json!([])} else {json!(["companies"])}, "memory_mb": 512},
    })
    .to_string();
    let signature = STANDARD.encode(key().sign(&[b"linchpin-app-package-v1\0", package.as_bytes()].concat()));
    format!(r#"{{"key_id":"synthetic-app-install","package":{package},"signature":"{signature}"}}"#)
}

/// The plugin service. The app is not on this server until the installer says so.
struct Service {
    app: &'static str,
    folder: PathBuf,
    activation: Mutex<&'static str>,
    refuse_changes: Mutex<bool>,
    changes: Mutex<Vec<String>>,
}

impl PluginForward for Service {
    fn forward(&self, request: Upstream) -> Result<Reply, ForwardError> {
        let reply = |status: u16, value: Value| Ok(Reply { status, body: value.to_string().into_bytes() });
        if request.method != Method::Get {
            self.changes.lock().unwrap().push(request.path.clone());
            if *self.refuse_changes.lock().unwrap() {
                return reply(403, json!({"version": 2, "error": {"code": "not_authorized"}}));
            }
            return Ok(Reply { status: 204, body: vec![] });
        }
        let present = status(&self.folder).and_then(|status| status.installed.iter().find(|app| app.app == self.app).map(|app| app.revision));
        let package = format!("linchpin.{}", self.app);
        let entry = |revision| json!({"package": package, "digest": sha256_hex(manifest(self.app, revision).as_bytes()), "state": "uploaded"});
        match request.path.as_str() {
            "/management/v1/packages" => {
                let app = json!({"package": package, "activation": *self.activation.lock().unwrap(), "absent": present.is_none()});
                let packages: Vec<_> = present.map(entry).into_iter().collect();
                reply(200, json!({"activation": "not_activated", "packages": packages, "apps": [app]}))
            }
            path if path == format!("/management/v1/apps/{}/receipt", self.app) => reply(200, json!({})),
            path => {
                let revision = present.filter(|revision| path.ends_with(&sha256_hex(manifest(self.app, *revision).as_bytes())));
                let Some(revision) = revision else { return reply(404, json!({"version": 2, "error": {"code": "not_found"}})) };
                let manifest: Value = serde_json::from_str(&manifest(self.app, revision)).unwrap();
                let mut detail = entry(revision);
                detail["manifest"] = manifest;
                detail["approval_current"] = json!(false);
                detail["uninstall_pending"] = json!(false);
                reply(200, detail)
            }
        }
    }
}

fn status(folder: &Path) -> Option<Status> {
    Status::read(&std::fs::read(folder.join("status/status.json")).ok()?)
}

struct Desk {
    app: &'static str,
    _dir: tempfile::TempDir,
    folder: PathBuf,
    service: Arc<Service>,
    licensing: Arc<AtomicUsize>,
    offered: Arc<Mutex<u64>>,
    state: AppState,
}

impl Desk {
    async fn new() -> Self {
        Self::for_app("finance").await
    }

    async fn for_app(app: &'static str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().to_owned();
        for name in ["downloads", "status"] {
            std::fs::create_dir(folder.join(name)).unwrap();
        }
        let (licensing, offered) = (Arc::new(AtomicUsize::new(0)), Arc::new(Mutex::new(1)));
        let (calls, revision) = (licensing.clone(), offered.clone());
        let credential = linchpin_app::licence::load_or_create_credential(&folder.join("credential")).unwrap();
        let expected = credential.b64().to_owned();
        let routes = Router::new()
            .route(
                &format!("/v1/apps/{app}/download"),
                post(move |body: String| async move {
                    calls.fetch_add(1, SeqCst);
                    let body: Value = serde_json::from_str(&body).unwrap();
                    assert_eq!((&body["deployment"], &body["credential"]), (&json!("deployment"), &json!(expected)));
                    let revision = *revision.lock().unwrap();
                    let mut packages = vec![envelope(app, revision)];
                    if app != "draft" {
                        packages.insert(0, envelope("register", register_revision(app)));
                    }
                    json!({"packages": packages, "pass": "pass", "expires_at": 1}).to_string()
                }),
            )
            .route(
                "/v1/apps/archive/{digest}",
                get(|UrlPath(digest): UrlPath<String>, headers: HeaderMap| async move {
                    assert_eq!(headers["authorization"], "Bearer pass");
                    assert_eq!(headers["range"], "bytes=0-");
                    let known = [
                        archive("register", 1),
                        archive("register", 2),
                        archive("finance", 1),
                        archive("finance", 2),
                        archive("time", 1),
                        archive("time", 2),
                        archive("draft", 1),
                    ];
                    (StatusCode::PARTIAL_CONTENT, known.into_iter().find(|bytes| sha256_hex(bytes) == digest).unwrap())
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        let service = Arc::new(Service {
            app,
            folder: folder.clone(),
            activation: Mutex::new("active"),
            refuse_changes: Mutex::new(false),
            changes: Mutex::default(),
        });
        let mut state = make_state(true);
        state.plugins = Some(Arc::new(PluginState {
            catalogue: None,
            not_activated: Default::default(),
            exchange: Arc::new(Exchange),
            staff: None,
            forward: service.clone(),
        }));
        state.members = Some(Arc::new(Directory));
        let installer = Installer::new(folder.join("downloads"), folder.join("status"), origin, "deployment".into(), credential, keys());
        state.licence =
            Some(Arc::new(LicenceState { authority: Arc::new(NoAuthority), fingerprint: "synthetic".into(), installer: Some(Arc::new(installer)) }));
        let desk = Self { app, _dir: dir, folder, service, licensing, offered, state };
        desk.report(&Status { seen: linchpin_app::router::now_secs(), ..Status::default() });
        desk
    }

    fn report(&self, status: &Status) {
        linchpin_app_package::download::write(&self.folder.join("status"), "status.json", &serde_json::to_vec(status).unwrap()).unwrap();
    }

    async fn get(&self, path: &str) -> Seen {
        send(self.state.clone(), "GET", path, "", None).await
    }

    async fn post(&self, page: &Seen) -> Seen {
        let fields: Vec<_> = ["digest", "version", "confirm"].iter().map(|name| format!("{name}={}", hidden(&page.body, name))).collect();
        send(
            self.state.clone(),
            "POST",
            &format!("/app/admin/plugins/apps/{}/install", self.app),
            &fields.join("&"),
            Some(&format!("https://{HOST}")),
        )
        .await
    }

    /// The installer takes the next request and answers.
    async fn installer(&self, state: Phase, reason: &str) -> Asked {
        let path = self.folder.join("downloads/request.json");
        while !path.exists() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let asked: Asked = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        std::fs::remove_file(path).unwrap();
        let revision = *self.offered.lock().unwrap();
        let installed = |app: &str, revision: u64| Installed { app: app.into(), version: format!("{revision}.0.0"), revision };
        let installed = if state != Phase::Installed {
            vec![]
        } else if self.app == "draft" {
            vec![installed(self.app, revision)]
        } else {
            vec![installed("register", register_revision(self.app)), installed(self.app, revision)]
        };
        self.report(&Status { seen: linchpin_app::router::now_secs(), request: Some(asked.id.clone()), state, reason: reason.into(), installed });
        asked
    }

    async fn result(&self) -> Seen {
        for _ in 0..500 {
            let page = self.get(&format!("/app/admin/plugins/apps/{}/progress", self.app)).await;
            if !page.headers.contains("\"refresh\"") {
                return page;
            }
            assert!(page.body.contains("The installation continues if you leave this page."), "{}", page.body);
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("the installation did not end")
    }
}

struct NoAuthority;
impl linchpin_app::licence::LicenceAuthority for NoAuthority {
    fn activate_code(&self, _: &str) -> Result<linchpin_app::licence::Receipt, linchpin_app::licence::LicenceError> {
        unreachable!()
    }
    fn fetch(&self) -> Result<linchpin_app::licence::Receipt, linchpin_app::licence::LicenceError> {
        unreachable!()
    }
    fn activate_module(
        &self,
        _: linchpin_app::licence::Module,
        _: &str,
    ) -> Result<linchpin_app::licence::Receipt, linchpin_app::licence::LicenceError> {
        unreachable!()
    }
    fn fetch_module(&self, _: linchpin_app::licence::Module) -> Result<linchpin_app::licence::Receipt, linchpin_app::licence::LicenceError> {
        unreachable!()
    }
}

fn hidden(page: &str, name: &str) -> String {
    let from = page.split(&format!("name=\"{name}\" value=\"")).nth(1).unwrap_or_else(|| panic!("no {name} in {page}"));
    from.split('"').next().unwrap().to_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn one_approval_downloads_installs_and_turns_on_finance() {
    let desk = Desk::new().await;
    let page = desk.get("/app/admin/plugins/available").await;
    assert!(page.body.contains("Review and install Finance") && !page.body.contains("Finance comes with Linchpin"), "{}", page.body);
    let review = desk.get(APP).await;
    assert_eq!(review.status, StatusCode::OK, "{}", review.body);
    let digests = ["register", "finance"].map(|app| sha256_hex(envelope(app, 1).as_bytes()));
    let digest = sha256_hex(digests.join(" ").as_bytes());
    for part in ["Finance 1.0.0", "This firm's server", "The Register 1.0.0.", "No access", "Not installed.", &digest, "Approve and install"] {
        assert!(review.body.contains(part), "{part} is not in {}", review.body);
    }
    assert!(!desk.folder.join("downloads/finance.json").exists(), "a review downloads nothing");
    let started = desk.post(&review).await;
    assert_eq!(started.status, StatusCode::SEE_OTHER);
    assert!(started.headers.contains(&format!("{APP}/progress")));
    let asked = desk.installer(Phase::Installed, "").await;
    assert_eq!((asked.app.as_str(), &asked.package, &asked.needs[..]), ("finance", &digests[1], &digests[..1]));
    let page = desk.result().await;
    assert!(page.body.contains("Finance is ready.") && page.body.contains("Choose who can use Finance"), "{}", page.body);
    // The plugin service gets the approval of this version, and then turns it on.
    let version = format!("/management/v1/packages/{FINANCE}/{}", sha256_hex(manifest("finance", 1).as_bytes()));
    assert_eq!(*desk.service.changes.lock().unwrap(), [format!("{version}/approval"), format!("{version}/enable")]);
    // The signed files stay for the installer. The images are in Docker, so the archives go, and the request.
    assert!(!desk.folder.join("downloads/request.json").exists());
    let left: Vec<_> = std::fs::read_dir(desk.folder.join("downloads")).unwrap().map(|file| file.unwrap().file_name()).collect();
    assert!(left.iter().all(|name| !name.to_str().unwrap().ends_with(".tar")) && left.len() == 2, "{left:?}");
    // The same form again starts nothing, because its confirmation is used.
    assert_eq!(desk.post(&review).await.status, StatusCode::FORBIDDEN);
    let page = desk.get(APP).await;
    assert!(page.body.contains("The server has this version.") && !page.body.contains("Approve and install"), "{}", page.body);
    // A later version is an update.
    *desk.offered.lock().unwrap() = 2;
    let page = desk.get(APP).await;
    for part in ["Version 1.0.0 is installed.", "Nobody can open Finance during the update.", "Approve and install"] {
        assert!(page.body.contains(part), "{part} is not in {}", page.body);
    }
    assert!(!page.body.contains("Also installs"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failure_shows_the_reason_of_the_installer_and_changes_no_approval() {
    let desk = Desk::new().await;
    let review = desk.get(APP).await;
    desk.post(&review).await;
    desk.installer(Phase::Failed, "The app did not start correctly. <b>").await;
    let page = desk.result().await;
    assert!(page.body.contains("Finance was not installed. The app did not start correctly. &lt;b&gt;"), "{}", page.body);
    assert!(page.body.contains("Try again") && desk.service.changes.lock().unwrap().is_empty());
    // The app runs, but the plugin service refuses this administrator.
    *desk.service.refuse_changes.lock().unwrap() = true;
    desk.post(&desk.get(APP).await).await;
    desk.installer(Phase::Installed, "").await;
    let page = desk.result().await;
    assert!(page.body.contains("Nobody can open it before you approve it."), "{}", page.body);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_approval_is_only_for_the_version_on_the_page() {
    let desk = Desk::new().await;
    let review = desk.get(APP).await;
    assert_ne!(hidden(&review.body, "digest"), sha256_hex(envelope("finance", 1).as_bytes()), "the approval also names the Register");
    *desk.offered.lock().unwrap() = 2;
    assert_eq!(desk.post(&review).await.status, StatusCode::SEE_OTHER);
    let page = desk.result().await;
    assert!(page.body.contains("Linchpin released another version after you opened the review."), "{}", page.body);
    assert!(!desk.folder.join("downloads/request.json").exists());
    // A digest that the page did not show has no confirmation.
    let review = desk.get(APP).await;
    let other = Seen { body: review.body.replace(&hidden(&review.body, "digest"), &"a".repeat(64)), ..review };
    assert_eq!(desk.post(&other).await.status, StatusCode::FORBIDDEN);
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_asked_without_a_licence_an_installer_or_the_right_person() {
    let desk = Desk::new().await;
    let review = desk.get(APP).await;
    let asked = desk.licensing.load(SeqCst);
    // The installer stopped.
    desk.report(&Status { seen: 1, ..Status::default() });
    let page = desk.get(APP).await;
    assert_eq!(page.status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(page.body.contains("The installer does not run on this server.") && !page.body.contains("Approve and install"));
    desk.report(&Status { seen: linchpin_app::router::now_secs(), ..Status::default() });
    for (activation, words) in [("not_activated", "Finance is not activated."), ("expired", "The Finance licence has expired.")] {
        *desk.service.activation.lock().unwrap() = activation;
        let page = desk.get(APP).await;
        assert!(page.body.contains(words) && !page.body.contains("Approve and install"), "{}", page.body);
        assert_eq!(desk.post(&review).await.status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(!desk.get("/app/admin/plugins/available").await.body.contains("Review and install Finance"));
    }
    *desk.service.activation.lock().unwrap() = "active";
    let install = format!("{APP}/install");
    let fields = format!("digest={}&version=1.0.0&confirm=x", "a".repeat(64));
    for origin in [None, Some("https://evil.invalid"), Some("null")] {
        assert_eq!(send(desk.state.clone(), "POST", &install, &fields, origin).await.status, StatusCode::FORBIDDEN);
    }
    let mut staff = desk.state.clone();
    staff.bridge = Arc::new(StaffStub);
    for (method, path) in [("GET", APP.to_owned()), ("GET", format!("{APP}/progress")), ("POST", install.clone())] {
        let seen = send(staff.clone(), method, &path, &fields, Some(&format!("https://{HOST}"))).await;
        assert_eq!(seen.status, StatusCode::FORBIDDEN, "{method} {path}");
    }
    for path in ["/app/admin/plugins/apps/unknown", "/app/admin/plugins/apps/register", "/app/admin/plugins/apps/..%2Fx"] {
        assert_eq!(desk.get(path).await.status, StatusCode::NOT_FOUND, "{path}");
    }
    assert_eq!(desk.licensing.load(SeqCst), asked);
    assert!(desk.service.changes.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn draft_requires_its_own_licence_and_installs_without_register() {
    let desk = Desk::for_app("draft").await;
    let path = "/app/admin/plugins/apps/draft";
    *desk.service.activation.lock().unwrap() = "expired";
    let refused = desk.get(path).await;
    assert!(refused.body.contains("The Draft licence has expired.") && !refused.body.contains("Approve and install"), "{}", refused.body);
    assert_eq!(desk.licensing.load(SeqCst), 0);
    *desk.service.activation.lock().unwrap() = "active";
    let review = desk.get(path).await;
    assert!(review.body.contains("Approve and install"), "{}", review.body);
    assert_eq!(desk.post(&review).await.status, StatusCode::SEE_OTHER);
    let asked = desk.installer(Phase::Installed, "").await;
    assert_eq!(asked.app, "draft");
    assert!(asked.needs.is_empty());
    let result = desk.result().await;
    assert!(result.body.contains("Draft is ready."), "{}", result.body);
}

#[tokio::test(flavor = "multi_thread")]
async fn time_requires_approval_and_installs_its_signed_package() {
    let desk = Desk::for_app("time").await;
    let path = "/app/admin/plugins/apps/time";
    *desk.service.activation.lock().unwrap() = "expired";
    let refused = desk.get(path).await;
    assert!(refused.body.contains("The Time licence has expired.") && !refused.body.contains("Approve and install"));
    assert_eq!(desk.licensing.load(SeqCst), 0);
    *desk.service.activation.lock().unwrap() = "active";
    let review = desk.get(path).await;
    assert_eq!(review.status, StatusCode::OK);
    assert!(review.body.contains("Time 1.0.0") && review.body.contains("Approve and install"), "{}", review.body);
    let altered = Seen { body: review.body.replace(&hidden(&review.body, "digest"), &"a".repeat(64)), ..review };
    assert_eq!(desk.post(&altered).await.status, StatusCode::FORBIDDEN);
    assert!(!desk.folder.join("downloads/request.json").exists());
    let review = desk.get(path).await;
    assert_eq!(desk.post(&review).await.status, StatusCode::SEE_OTHER);
    let asked = desk.installer(Phase::Installed, "").await;
    assert_eq!(asked.app, "time");
    assert_eq!(asked.package, sha256_hex(envelope("time", 1).as_bytes()));
    let result = desk.result().await;
    assert!(result.body.contains("Time is ready."), "{}", result.body);
    let version = format!("/management/v1/packages/linchpin.time/{}", sha256_hex(manifest("time", 1).as_bytes()));
    assert_eq!(*desk.service.changes.lock().unwrap(), [format!("{version}/approval"), format!("{version}/enable")]);
}

#[tokio::test(flavor = "multi_thread")]
async fn first_time_install_warns_only_when_finance_must_stop() {
    let desk = Desk::for_app("time").await;
    for revision in [1, 2] {
        let installed = vec![
            Installed { app: "register".into(), version: format!("{revision}.0.0"), revision },
            Installed { app: "finance".into(), version: "1.0.0".into(), revision: 1 },
        ];
        desk.report(&Status { seen: linchpin_app::router::now_secs(), installed, ..Status::default() });
        let page = desk.get("/app/admin/plugins/apps/time").await;
        assert!(page.body.contains("Approve and install"));
        assert_eq!(page.body.contains("Finance stops while the Register updates."), revision == 1);
    }
}
