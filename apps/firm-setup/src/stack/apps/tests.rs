use base64::{Engine as _, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signer as _, SigningKey};
use linchpin_app_package::sha256_hex;

use super::{super::tests::Fixture, *};
use crate::stack::{Recovered, Updated};

const KEY_ID: &str = "synthetic-app-test";
const FINANCE_INSTALL: [PackageId; 2] = [PackageId::Register, PackageId::Finance];
const FINANCE: &str = "linchpin.finance 1.0.0";

fn signer() -> SigningKey {
    SigningKey::from_bytes(&[42; 32])
}

pub(in super::super) fn verify(raw: &[u8]) -> Result<Package, linchpin_app_package::Error> {
    let key: linchpin_app_package::Key = (KEY_ID, signer().verifying_key().to_bytes());
    linchpin_app_package::verify_with(raw, &[key])
}

/// The image of one revision of an app. In these tests, its archive has only the image ID.
fn image_of(app: PackageId, revision: u64) -> String {
    format!("sha256:{}", sha256_hex(format!("{} {revision}", app.name()).as_bytes()))
}

fn description(app: PackageId, revision: u64) -> Value {
    let archive = format!("{}\n", image_of(app, revision));
    let command = match app {
        PackageId::Draft => json!(["/opt/linchpin/bin/linchpin-draft-service", "/instance/config/draft.json"]),
        PackageId::Assistant => json!(["/opt/linchpin/bin/linchpin-assistant-service", "/instance/config/assistant.json"]),
        _ => json!([format!("/opt/linchpin/bin/linchpin-{}", app.name()), "run"]),
    };
    let uses_register = matches!(app, PackageId::Finance | PackageId::Time);
    json!({
        "schema": 1, "id": app.id(), "version": format!("{revision}.0.0"), "revision": revision, "state": "active", "host_contract": 1,
        "module": app.module(),
        "app": app.module().map(|_| json!({"manifest": format!("manifest {revision}"), "signature": "A".repeat(86)})),
        "requires": if uses_register { json!([{"id": "linchpin.register", "revision": revision}]) } else { json!([]) },
        "connections": if app == PackageId::Draft { json!(["auth","plugins"]) } else if uses_register { json!(["auth", "plugins", "register"]) } else { json!([]) },
        "service": {"image": image_of(app, revision), "archive": {"sha256": sha256_hex(archive.as_bytes()), "bytes": archive.len()},
            "command": command, "folders": if app == PackageId::Draft {json!([])} else {json!(["companies", "snapshots"])}, "memory_mb": 512},
    })
}

impl Fixture {
    fn put(&self, app: PackageId, package: &Value) {
        let raw = package.to_string();
        let signature = STANDARD.encode(signer().sign(&[b"linchpin-app-package-v1\0", raw.as_bytes()].concat()).to_bytes());
        self.write(&format!("downloads/{}.json", app.name()), &format!(r#"{{"key_id":"{KEY_ID}","package":{raw},"signature":"{signature}"}}"#));
    }

    fn download_package(&self, app: PackageId, revision: u64) {
        for folder in ["downloads", "data/app-packages"] {
            fs::create_dir_all(self.path(folder)).unwrap();
        }
        for folder in ["config", "state"] {
            fs::create_dir_all(self.path(&format!("data/apps/{}/{folder}", app.name()))).unwrap();
        }
        if app == PackageId::Register {
            fs::create_dir_all(self.path("data/apps/register/config-v1")).unwrap();
        }
        let archive = format!("{}\n", image_of(app, revision));
        self.write(&format!("downloads/{}.tar", sha256_hex(archive.as_bytes())), &archive);
        self.put(app, &description(app, revision));
    }

    pub(in super::super) fn download(&self, revision: u64) {
        for app in [PackageId::Register, PackageId::Finance, PackageId::Time] {
            self.download_package(app, revision);
        }
    }

    fn install_assistant(&self) -> Result<(), Error> {
        self.stack.install_app(&self.path("downloads"), PackageId::Assistant, Approved::Title("linchpin.assistant 1.0.0"))
    }

    fn install_finance(&self, revision: u64) -> Result<(), Error> {
        self.stack.install_app(&self.path("downloads"), PackageId::Finance, Approved::Title(&format!("linchpin.finance {revision}.0.0")))
    }

    /// Finance 1 and Register 1 run, and each one has data.
    pub(in super::super) fn with_finance() -> Self {
        let fixture = Self::installed();
        fixture.download(1);
        assert_eq!(fixture.install_finance(1), Ok(()));
        for app in FINANCE_INSTALL {
            fixture.write(&format!("data/apps/{}/state/books", app.name()), "good");
        }
        fixture.write("fake.log", "");
        fixture
    }

    pub(in super::super) fn assert_apps(&self, revision: u64) {
        assert_eq!(self.stack.check().map(drop), Ok(()));
        for app in FINANCE_INSTALL {
            assert_eq!(self.read(&format!("fake.app-{}", app.name())).trim(), image_of(app, revision));
        }
        assert_eq!(self.read("data/app-packages/finance/manifest.json"), format!("manifest {revision}"));
        assert_eq!(self.stack.apps().unwrap().iter().map(|app| app.revision).collect::<Vec<_>>(), [revision, revision]);
        assert!(!self.path(".release/app-rollback/data").exists() && !self.path(".release/apps/pending.json").exists());
    }

    fn books(&self) -> [String; 2] {
        FINANCE_INSTALL.map(|app| self.read(&format!("data/apps/{}/state/books", app.name())))
    }
}

#[test]
fn bundled_draft_refuses_a_second_writer() {
    let fixture = Fixture::installed();
    fixture.download_package(PackageId::Draft, 1);
    let result = fixture.stack.install_app(&fixture.path("downloads"), PackageId::Draft, Approved::Title("linchpin.draft 1.0.0"));
    assert!(matches!(result, Err(Error::Package(message)) if message.contains("bundled Draft")));
    assert!(!fixture.path(".release/apps/draft/installed.json").exists());
}

#[test]
fn assistant_installs_standalone_with_only_the_staff_relay() {
    let fixture = Fixture::installed();
    fixture.download_package(PackageId::Assistant, 1);
    assert_eq!(fixture.install_assistant(), Ok(()));
    let log = fixture.read("fake.log");
    assert!(log.contains("assistant up"));
    assert!(!log.contains("glimmer"));
    let assistant = fixture.read(".release/apps/assistant/gate.conf");
    assert!(assistant.contains("listen 10.197.7.53:8788; allow 10.197.7.50; deny all; proxy_pass 127.0.0.2:8788;"));
    assert_eq!(assistant.matches("proxy_pass").count(), 1);
    assert!(!fixture.path("data/apps/glimmer").exists());
    assert!(!fixture.path("data/apps/register").exists());
    assert_eq!(fixture.stack.remove_app(PackageId::Assistant), Ok(()));
    assert!(fixture.stack.apps().unwrap().is_empty());
    assert!(fixture.path("data/apps/assistant/state").is_dir());
}

#[test]
fn assistant_egress_is_opt_in_and_stays_in_its_own_relay() {
    let fixture = Fixture::installed();
    fixture.download_package(PackageId::Assistant, 1);
    assert_eq!(fixture.install_assistant(), Ok(()));
    let project = ".release/apps/assistant/compose.json";
    assert!(!fixture.read(project).contains("provider-relay"));

    fixture.write(egress::SETTINGS, r#"{"openrouter":"8.8.8.8","custom":{"host":"model.synthetic.ts.net","ipv4":"100.100.120.3"}}"#);
    assert_eq!(fixture.stack.start_installed(), Ok(()));
    let compose: Value = serde_json::from_str(&fixture.read(project)).unwrap();
    let services = &compose["services"];
    assert_eq!(services["net"]["networks"], json!({"linchpin": {"ipv4_address": "10.197.7.53"}}));
    assert_eq!(services["app"]["network_mode"], "service:net");
    assert_eq!(services["provider-relay"]["networks"], json!({"linchpin": {"ipv4_address": "10.197.7.54"}, "provider": {}}));
    assert!(services["provider-relay"].get("ports").is_none());
    let gate = fixture.read(".release/apps/assistant/egress.conf");
    assert!(gate.contains("allow 10.197.7.53;"));
    assert!(gate.contains("deny all;"));
    assert!(gate.contains("openrouter.ai 8.8.8.8:443;"));
    assert!(gate.contains("model.synthetic.ts.net 100.100.120.3:443;"));
    assert!(gate.contains("ssl_preread on;"));
    let hosts = fixture.read(".release/apps/assistant/egress-hosts");
    assert!(hosts.contains("10.197.7.54 openrouter.ai"));
    assert!(hosts.contains("10.197.7.54 model.synthetic.ts.net"));

    fs::remove_file(fixture.path(egress::SETTINGS)).unwrap();
    assert_eq!(fixture.stack.start_installed(), Ok(()));
    assert!(!fixture.read(project).contains("provider-relay"));
    assert!(!fixture.path(".release/apps/assistant/egress.conf").exists());
}

#[test]
fn assistant_egress_refuses_unapproved_private_and_malformed_destinations() {
    let fixture = Fixture::installed();
    for config in [
        r#"{"openrouter":"100.100.120.3"}"#,
        r#"{"custom":{"host":"model.example.test","ipv4":"100.100.120.3"}}"#,
        r#"{"custom":{"host":"model.example.ts.net","ipv4":"192.168.0.8"}}"#,
        r#"{"custom":{"host":"model.example.test;","ipv4":"8.8.8.8"}}"#,
        r#"{"custom":{"host":"openrouter.ai","ipv4":"8.8.8.8"}}"#,
        r#"{"custom":{"host":"model.example.test:443","ipv4":"8.8.8.8"}}"#,
    ] {
        fixture.write(egress::SETTINGS, config);
        assert!(egress::Egress::read(&fixture.path(".")).is_err());
    }
}

#[test]
fn assistant_waits_for_a_release_with_the_staff_relay() {
    let fixture = Fixture::installed();
    fixture.download_package(PackageId::Assistant, 1);
    let project = fixture.read("fake.project.json");
    for (from, to) in [("ASSISTANT_ADDRESS", "OLD_ADDRESS"), (r#""isolated""#, r#""nat""#)] {
        fixture.write("fake.project.json", &project.replace(from, to));
        assert_eq!(
            fixture.install_assistant(),
            Err(Error::Package("the stack files have no Assistant relay. Run the guided setup with the new release first"))
        );
        assert!(fixture.stack.apps().unwrap().is_empty());
    }
}

#[test]
fn assistant_refuses_a_signed_package_that_adds_a_dependency_or_connection_or_changes_its_entry_point() {
    let fixture = Fixture::installed();
    fixture.download_package(PackageId::Assistant, 1);
    let mut assistant = description(PackageId::Assistant, 1);
    assistant["requires"] = json!([{"id": "linchpin.glimmer", "revision": 1}]);
    fixture.put(PackageId::Assistant, &assistant);
    assert!(read_package(&fixture.path("downloads/assistant.json"), verify).is_err());
    assistant = description(PackageId::Assistant, 1);
    assistant["connections"] = json!(["glimmer"]);
    fixture.put(PackageId::Assistant, &assistant);
    assert!(read_package(&fixture.path("downloads/assistant.json"), verify).is_err());
    assistant = description(PackageId::Assistant, 1);
    assistant["service"]["command"] = json!(["/bin/bash", "run"]);
    fixture.put(PackageId::Assistant, &assistant);
    assert!(read_package(&fixture.path("downloads/assistant.json"), verify).is_err());
}

#[test]
fn an_installation_adds_the_register_first_and_changes_nothing_in_linchpin() {
    let fixture = Fixture::installed();
    let before = (fixture.read(".env"), fixture.read("auth-state/started"));
    fixture.download(1);
    assert_eq!(fixture.install_finance(1), Ok(()));
    fixture.assert_apps(1);
    assert_eq!((fixture.read(".env"), fixture.read("auth-state/started")), before);
    let log = fixture.read("fake.log");
    let at = |step: &str| log.find(step).unwrap_or_else(|| panic!("{step} is not in {log}"));
    // Each image is there before the first service starts.
    let last_load = log.rfind("image load").unwrap();
    assert!(last_load < at("register up") && at("register up") < at("finance up"));
    assert!(!log.contains("--profile * stop") && !log.contains("\nup "));
    assert!(fixture.path("data/apps/finance/state/companies").is_dir());
    assert!(!fixture.path(".release/apps/incoming.tar").exists());
    assert_eq!(fixture.install_finance(1), Err(Error::Package("this version is already installed")));
}

#[test]
fn an_app_gets_only_fixed_rights_and_its_own_connections() {
    let fixture = Fixture::installed();
    fixture.download(2);
    assert_eq!(fixture.install_finance(2), Ok(()));
    let project: Value = serde_json::from_str(&fixture.read(".release/apps/finance/compose.json")).unwrap();
    assert_eq!(project["networks"], json!({"linchpin": {"external": true, "name": "test-stack_finance"}}));
    let services = project["services"].as_object().unwrap();
    assert_eq!(services.len(), 3);
    for (name, service) in services {
        assert_eq!(
            (&service["cap_drop"], &service["read_only"], &service["pull_policy"]),
            (&json!(["ALL"]), &json!(true), &json!("never")),
            "{name}"
        );
        assert_eq!(service["security_opt"], json!(["no-new-privileges:true"]));
        assert!(service.get("ports").is_none() && service.get("privileged").is_none());
        // Only one container is in the network. The other two share its address.
        assert_eq!(service.get("networks").is_some(), name == "net");
    }
    let own = fixture.folder.path().canonicalize().unwrap().join("data/apps/finance");
    let mounts: Vec<_> =
        services["app"]["volumes"].as_array().unwrap().iter().map(|mount| (mount["source"].clone(), mount["read_only"].clone())).collect();
    assert_eq!(mounts, [(json!(own.join("config")), json!(true)), (json!(own.join("state")), json!(false))]);

    let gate = |app: &str| fixture.read(&format!(".release/apps/{app}/gate.conf"));
    let servers = |app: &str| gate(app).lines().filter(|line| line.contains("server {")).map(|line| line.trim().to_owned()).collect::<Vec<_>>();
    assert_eq!(
        servers("finance"),
        [
            "server { listen 127.0.0.2:8443; proxy_pass 10.197.7.50:8443; }",
            "server { listen 127.0.0.2:8784; proxy_pass 10.197.7.50:8784; }",
            "server { listen 127.0.0.2:8787; proxy_pass 10.197.7.52:8787; }",
            "server { listen 10.197.7.51:8786; allow 10.197.7.50; allow 10.197.7.52; deny all; proxy_pass 127.0.0.2:8786; }",
        ]
    );
    // The Register answers only Finance and Time, and Linchpin itself cannot reach it.
    assert_eq!(
        servers("register"),
        [
            "server { listen 127.0.0.2:8786; proxy_pass 10.197.7.51:8786; }",
            "server { listen 127.0.0.2:8790; proxy_pass 10.197.7.55:8790; }",
            "server { listen 10.197.7.52:8787; allow 10.197.7.51; allow 10.197.7.55; deny all; proxy_pass 127.0.0.2:8787; }",
        ]
    );
}

#[test]
fn an_update_replaces_both_apps_and_deletes_the_old_images() {
    let fixture = Fixture::with_finance();
    fixture.download(2);
    assert_eq!(fixture.install_finance(2), Ok(()));
    fixture.assert_apps(2);
    assert_eq!(fixture.books(), ["good", "good"]);
    // Finance does not write while the data of the Register is copied.
    let log = fixture.read("fake.log");
    let at = |step: &str| log.find(step).unwrap();
    assert!(at("finance stop") < at("register down") && at("register down") < at("copy save") && at("copy save") < at("register up"));
    let images = fixture.read("fake.images");
    assert!(FINANCE_INSTALL.iter().all(|app| images.contains(&image_of(*app, 2)) && !images.contains(&image_of(*app, 1))));

    // Never back to an older version, also after a removal.
    fixture.download(1);
    let older = Err(Error::Package("the package is older than the last accepted one"));
    assert_eq!(fixture.install_finance(1), older);
    assert_eq!(fixture.stack.remove_app(PackageId::Finance), Ok(()));
    assert_eq!(fixture.install_finance(1), older);
}

#[test]
fn a_failed_update_of_one_app_restores_the_data_of_both() {
    for bad in FINANCE_INSTALL {
        let fixture = Fixture::with_finance();
        fixture.download(2);
        fixture.write("fake.bad-apps", &format!("{}\n", image_of(bad, 2)));
        assert_eq!(fixture.install_finance(2), Err(Error::App));
        assert_eq!(fixture.books(), ["good", "good"], "{bad:?}");
        assert_eq!(fixture.stack.check().map(drop), Ok(()));
        assert_eq!(fixture.read("fake.app-finance").trim(), image_of(PackageId::Finance, 1));
        assert_eq!(fixture.read("data/app-packages/finance/manifest.json"), "manifest 1");
        // A second attempt with a correct version of the same package can succeed.
        fixture.write("fake.bad-apps", "");
        assert_eq!(fixture.install_finance(2), Ok(()));
        fixture.assert_apps(2);
    }
}

#[test]
fn a_failed_first_installation_leaves_no_app() {
    for bad in FINANCE_INSTALL {
        let fixture = Fixture::installed();
        fixture.download(1);
        fixture.write("fake.bad-apps", &format!("{}\n", image_of(bad, 1)));
        assert_eq!(fixture.install_finance(1), Err(Error::App));
        assert!(fixture.stack.apps().unwrap().is_empty(), "{bad:?}");
        assert!(!fixture.path("fake.app-finance").exists() && !fixture.path("fake.app-register").exists());
        assert!(!fixture.path("data/app-packages/finance/manifest.json").exists());
        assert_eq!(fixture.stack.check().map(drop), Ok(()));
        fixture.write("fake.bad-apps", "");
        assert_eq!(fixture.install_finance(1), Ok(()));
        fixture.assert_apps(1);
    }
}

#[test]
fn a_package_that_cannot_be_used_changes_nothing() {
    let fixture = Fixture::with_finance();
    let refused = |change: fn(&mut Value), approved: &str| {
        fixture.download(2);
        let mut package = description(PackageId::Finance, 2);
        change(&mut package);
        fixture.put(PackageId::Finance, &package);
        let error = fixture.stack.install_app(&fixture.path("downloads"), PackageId::Finance, Approved::Title(approved)).unwrap_err();
        fixture.assert_apps(1);
        error
    };
    let unusable = Error::Package("the package is withdrawn, or it needs another Linchpin release");
    assert_eq!(refused(|package| package["state"] = json!("withdrawn"), "linchpin.finance 2.0.0"), unusable);
    assert_eq!(refused(|package| package["host_contract"] = json!(2), "linchpin.finance 2.0.0"), unusable);
    assert_eq!(
        refused(|package| package["requires"][0]["revision"] = json!(3), "linchpin.finance 2.0.0"),
        Error::Package("the package that it needs is too old")
    );
    assert_eq!(refused(|_| (), "linchpin.finance 3.0.0"), Error::NotApproved);
    assert_eq!(refused(|_| (), "linchpin.other 2.0.0"), Error::NotApproved);

    let unsigned = Error::Package("its file is not a signed package");
    fixture.download(2);
    fixture.write("downloads/finance.json", &fixture.read("downloads/finance.json").replace("2.0.0", "2.0.1"));
    assert_eq!(fixture.stack.install_app(&fixture.path("downloads"), PackageId::Finance, Approved::Title("linchpin.finance 2.0.1")), Err(unsigned));
    // One signed package cannot take the place of another.
    fixture.download(2);
    fs::copy(fixture.path("downloads/register.json"), fixture.path("downloads/finance.json")).unwrap();
    assert_eq!(fixture.install_finance(2), Err(Error::Package("the file has another package")));

    // A changed archive, a link and an absent file.
    let archive =
        |fixture: &Fixture| fixture.path(&format!("downloads/{}.tar", sha256_hex(format!("{}\n", image_of(PackageId::Finance, 2)).as_bytes())));
    fixture.download(2);
    fs::write(archive(&fixture), format!("{}\n", image_of(PackageId::Finance, 3))).unwrap();
    assert_eq!(fixture.install_finance(2), Err(Error::Archive));
    fixture.download(2);
    fs::rename(archive(&fixture), fixture.path("real.tar")).unwrap();
    assert!(fixture.install_finance(2).is_err());
    std::os::unix::fs::symlink(fixture.path("real.tar"), archive(&fixture)).unwrap();
    assert!(fixture.install_finance(2).is_err());
    fixture.assert_apps(1);
    // An image for another processor.
    fixture.download(2);
    fs::remove_file(archive(&fixture)).unwrap();
    fs::rename(fixture.path("real.tar"), archive(&fixture)).unwrap();
    fixture.write("fake.processor", "arm64");
    assert_eq!(fixture.install_finance(2), Err(Error::Archive));
    fixture.assert_apps(1);
}

#[test]
fn a_removal_keeps_the_data_and_removes_the_register_last() {
    let fixture = Fixture::with_finance();
    assert_eq!(fixture.stack.remove_app(PackageId::Register), Err(Error::Package("another installed app needs this app")));
    assert_eq!(fixture.stack.remove_app(PackageId::Finance), Ok(()));
    assert!(fixture.stack.apps().unwrap().is_empty());
    assert!(!fixture.path("data/app-packages/finance/manifest.json").exists());
    assert_eq!(fixture.books(), ["good", "good"]);
    assert_eq!(fixture.stack.remove_app(PackageId::Finance), Err(Error::Package("this app is not installed")));
    assert_eq!(fixture.stack.check().map(drop), Ok(()));
    // The same version can come back, with its data.
    fixture.download(1);
    assert_eq!(fixture.install_finance(1), Ok(()));
    fixture.assert_apps(1);
    assert_eq!(fixture.books(), ["good", "good"]);
}

#[test]
fn recover_ends_an_interrupted_change() {
    // The restore of the data fails, as if the power went off. Nothing else can run until `recover`.
    let fixture = Fixture::with_finance();
    fixture.download(2);
    fixture.write("fake.bad-apps", &format!("{}\n", image_of(PackageId::Finance, 2)));
    fixture.write("fake.fail", "copy restore\n");
    assert_eq!(fixture.install_finance(2), Err(Error::Interrupted));
    assert_eq!(fixture.install_finance(2), Err(Error::Interrupted));
    assert_eq!(fixture.stack.remove_app(PackageId::Finance), Err(Error::Interrupted));
    assert_eq!(fixture.stack.start_installed(), Err(Error::Interrupted));
    assert_eq!(fixture.update(2), Err(Error::Interrupted));
    fixture.write("fake.fail", "");
    assert_eq!(fixture.stack.recover(), Ok(Recovered::Installed));
    assert_eq!(fixture.books(), ["good", "good"]);
    assert_eq!(fixture.read("fake.app-finance").trim(), image_of(PackageId::Finance, 1));
    assert_eq!(fixture.stack.check().map(drop), Ok(()));

    // The new version was recorded, and only the last step is absent. It stays.
    let fixture = Fixture::with_finance();
    let installed = fixture.read(".release/apps/finance/installed.json");
    fixture.write(
        ".release/apps/pending.json",
        &json!({"app": "linchpin.finance", "package": sha256_hex(installed.as_bytes()), "copied": null}).to_string(),
    );
    assert_eq!(fixture.stack.recover(), Ok(Recovered::Installed));
    fixture.assert_apps(1);

    // The power went off before the copy. The data was not changed, and no copy replaces it.
    let fixture = Fixture::with_finance();
    fixture.write(".release/apps/pending.json", &json!({"app": "linchpin.register", "package": "other", "copied": null}).to_string());
    fs::remove_file(fixture.path("fake.app-finance")).unwrap();
    assert_eq!(fixture.stack.recover(), Ok(Recovered::Installed));
    fixture.assert_apps(1);
    assert_eq!(fixture.books(), ["good", "good"]);
}

#[test]
fn the_apps_stop_and_start_with_linchpin() {
    let fixture = Fixture::with_finance();
    assert_eq!(fixture.stack.stop(), Ok(()));
    let log = fixture.read("fake.log");
    let at = |step: &str| log.find(step).unwrap();
    assert!(at("finance stop") < at("register stop") && at("register stop") < at("--profile * stop"));
    assert_eq!(fixture.stack.start_installed(), Ok(()));
    fixture.assert_apps(1);
    // A release update restarts the apps without changing their versions.
    assert_eq!(fixture.update(2), Ok(Updated::Succeeded));
    assert_eq!(fixture.stack.check().map(drop), Ok(()));
    fs::remove_file(fixture.path("fake.app-finance")).unwrap();
    assert_eq!(fixture.stack.check().map(drop), Err(Error::AppUnhealthy));
}

#[test]
fn an_app_needs_a_healthy_linchpin_with_a_place_for_apps() {
    let fixture = Fixture::installed();
    fixture.download(1);
    fs::remove_file(fixture.path("fake.running")).unwrap();
    assert_eq!(fixture.install_finance(1), Err(Error::Unhealthy));
    let fixture = Fixture::installed();
    fixture.download(1);
    fs::remove_dir(fixture.path("data/app-packages")).unwrap();
    assert_eq!(fixture.install_finance(1), Err(Error::Package("run the guided setup again, and run this tool as the owner of the stack folder")));
    fs::create_dir(fixture.path("data/app-packages")).unwrap();
    // A network with a route out is refused.
    fixture.write("fake.project.json", &fixture.read("fake.project.json").replace(r#""internal": true"#, r#""internal": false"#));
    assert_eq!(fixture.install_finance(1), Err(Error::Package("the network for apps in the stack files is not correct")));
    assert!(fixture.stack.apps().unwrap().is_empty());
    let fixture = Fixture::new();
    fixture.download(1);
    assert_eq!(fixture.install_finance(1), Err(Error::NotInstalled));
}

#[test]
fn data_behind_a_link_is_never_replaced() {
    let fixture = Fixture::with_finance();
    fs::rename(fixture.path("data/apps/finance/state"), fixture.path("elsewhere")).unwrap();
    std::os::unix::fs::symlink(fixture.path("elsewhere"), fixture.path("data/apps/finance/state")).unwrap();
    fixture.download(2);
    assert!(fixture.install_finance(2).is_err());
    assert_eq!(fixture.read("elsewhere/books"), "good");
}

#[test]
fn data_that_cannot_be_copied_is_refused_before_the_app_stops() {
    let fixture = Fixture::with_finance();
    let state = fixture.path("data/apps/finance/state/companies");
    let link = |path: &Path| std::os::unix::fs::symlink("/etc/hostname", path).unwrap();
    let pipe = |path: &Path| drop(std::os::unix::net::UnixListener::bind(path).unwrap());
    let sparse = |path: &Path| File::create(path).unwrap().set_len(MAX_DATA_BYTES + 1).unwrap();
    let key = |path: &Path| fs::write(path, "").unwrap();
    let cases: [(&str, &dyn Fn(&Path)); 4] = [("link", &link), ("pipe", &pipe), ("sparse", &sparse), (VAULT_KEY, &key)];
    fixture.download(2);
    for (name, make) in cases {
        make(&state.join(name));
        let refused = fixture.install_finance(2).unwrap_err().to_string();
        assert!(refused.contains("Look in data/apps") && refused.contains("Nothing changed"), "{name}: {refused}");
        fs::remove_file(state.join(name)).unwrap();
    }
    assert!(!fixture.read("fake.log").contains(" stop") && !fixture.read("fake.log").contains(" down"));
    fixture.assert_apps(1);
    assert_eq!(fixture.install_finance(2), Ok(()));
}

#[test]
fn an_app_can_be_removed_after_its_key_was_removed() {
    let fixture = Fixture::with_finance();
    let stack = Stack { verify_package: |_| Err(linchpin_app_package::Error::UnknownKey), ..Stack::open(&fixture.stack.directory).unwrap() };
    let stack = Stack { docker: fixture.stack.docker.clone(), verify: fixture.stack.verify, ..stack };
    assert_eq!(stack.apps().unwrap().len(), 2);
    fixture.download(2);
    assert!(stack.install_app(&fixture.path("downloads"), PackageId::Finance, Approved::Title("linchpin.finance 2.0.0")).is_err());
    assert_eq!(stack.remove_app(PackageId::Finance), Ok(()));
}

#[test]
fn a_preview_shows_only_a_signed_package() {
    let fixture = Fixture::installed();
    fixture.download(1);
    // A normal build does not trust the test key.
    assert!(preview(&fixture.path("downloads"), PackageId::Finance).is_err());
    assert_eq!(read_package(&fixture.path("downloads/finance.json"), verify).unwrap().1.title(), FINANCE);
}

#[test]
fn both_apps_share_the_register_until_the_last_removal() {
    let fixture = Fixture::installed();
    fixture.download(1);
    assert!(read_package(&fixture.path("downloads/time.json"), verify).is_err());
    fixture.download(2);
    let install = || fixture.stack.install_app(&fixture.path("downloads"), PackageId::Time, Approved::Title("linchpin.time 2.0.0"));
    assert_eq!(install(), Ok(()));
    assert_eq!(fixture.stack.remove_app(PackageId::Register), Err(Error::Package("another installed app needs this app")));
    let project: Value = serde_json::from_str(&fixture.read(".release/apps/register/compose.json")).unwrap();
    assert!(
        project["services"]["app"]["volumes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|volume| volume["target"] == "/instance/app-packages" && volume["read_only"] == true)
    );
    let gate = fixture.read(".release/apps/time/gate.conf");
    assert!(gate.contains("listen 10.197.7.55:8790; allow 10.197.7.50; allow 10.197.7.52; deny all;"));
    assert!(!gate.contains("10.197.7.51"));
    fixture.write("data/apps/time/state/records", "saved");
    assert_eq!(fixture.install_finance(2), Ok(()));
    fixture.write("fake.fail", "time down\n");
    assert_eq!(fixture.stack.remove_app(PackageId::Time), Err(Error::Stack("Docker could not stop an app")));
    assert!(!fixture.path("data/app-packages/time/manifest.json").exists());
    assert!(fixture.path("data/app-packages/time/manifest.sig").is_file());
    assert!(fixture.path("fake.app-time").is_file());
    fixture.write("fake.fail", "");
    assert_eq!(fixture.stack.remove_app(PackageId::Time), Ok(()));
    assert!(!fixture.path("data/app-packages/time/manifest.sig").exists());
    fixture.assert_apps(2);
    assert_eq!(install(), Ok(()));
    assert_eq!(fixture.read("data/apps/time/state/records"), "saved");
    assert_eq!(fixture.stack.remove_app(PackageId::Finance), Ok(()));
    assert_eq!(fixture.stack.apps().unwrap().iter().map(|app| app.id).collect::<Vec<_>>(), [PackageId::Register, PackageId::Time]);
    assert_eq!(fixture.stack.remove_app(PackageId::Time), Ok(()));
    assert!(fixture.stack.apps().unwrap().is_empty());
}

#[test]
fn upgrading_the_register_for_time_preserves_finance_and_leaves_assistant_alone() {
    let fixture = Fixture::with_finance();
    fixture.download_package(PackageId::Assistant, 1);
    assert_eq!(fixture.install_assistant(), Ok(()));
    fixture.write("data/apps/assistant/state/history", "private");
    fixture.write("fake.log", "");
    fixture.download(2);
    let install = || fixture.stack.install_app(&fixture.path("downloads"), PackageId::Time, Approved::Title("linchpin.time 2.0.0"));
    let apps = || fixture.stack.apps().unwrap().into_iter().map(|p| (p.id, p.revision)).collect::<Vec<_>>();
    use PackageId::{Assistant, Finance, Register, Time};

    fn assert_register_config(fixture: &Fixture, directory: &str, time: bool) {
        let project: Value = serde_json::from_str(&fixture.read(".release/apps/register/compose.json")).unwrap();
        let mount = &project["services"]["app"]["volumes"][0];
        assert_eq!(mount["target"], "/instance/config");
        assert_eq!(mount["read_only"], true);
        assert!(mount["source"].as_str().unwrap().ends_with(directory));
        assert_eq!(fixture.read(".release/apps/register/gate.conf").contains("8790"), time);
    }
    assert_register_config(&fixture, "/register/config-v1", false);
    fixture.write("fake.bad-apps", &format!("{}\n", image_of(Register, 2)));
    assert_eq!(install(), Err(Error::App));
    assert_eq!(apps(), [(Register, 1), (Finance, 1), (Assistant, 1)]);
    assert_register_config(&fixture, "/register/config-v1", false);
    assert_eq!(fixture.books(), ["good", "good"]);
    fixture.write("fake.bad-apps", "");
    assert_eq!(install(), Ok(()));
    assert_eq!(apps(), [(Register, 2), (Finance, 1), (Time, 2), (Assistant, 1)]);
    assert_register_config(&fixture, "/register/config", true);
    assert_eq!(fixture.books(), ["good", "good"]);
    assert_eq!(fixture.stack.remove_app(Register), Err(Error::Package("another installed app needs this app")));
    fixture.write("data/apps/time/state/records", "work");
    assert_eq!(fixture.stack.remove_app(Finance), Ok(()));
    assert_eq!(apps(), [(Register, 2), (Time, 2), (Assistant, 1)]);
    assert_eq!(fixture.read("data/apps/time/state/records"), "work");
    assert_eq!(fixture.install_finance(2), Ok(()));
    assert_eq!(fixture.stack.remove_app(Time), Ok(()));
    assert_eq!(apps(), [(Register, 2), (Finance, 2), (Assistant, 1)]);
    assert_eq!(fixture.books(), ["good", "good"]);
    assert_eq!(fixture.stack.remove_app(Finance), Ok(()));
    assert_eq!(apps(), [(Assistant, 1)]);
    assert_eq!(fixture.read("data/apps/assistant/state/history"), "private");
    assert!(!fixture.read("fake.log").contains("assistant stop"));
    assert_eq!(fixture.stack.check().map(drop), Ok(()));
}

#[test]
fn the_legacy_app_network_serves_finance_but_cannot_expose_time() {
    let fixture = Fixture::installed();
    fixture.download(2);
    let project = fixture.read("fake.project.json");
    fixture.write("fake.project.json", &project.replace("10.197.7.48/28", "10.197.7.40/29"));
    assert_eq!(fixture.install_finance(2), Ok(()));
    assert!(!fixture.read(".release/apps/register/gate.conf").contains("8790"));
    let install = || fixture.stack.install_app(&fixture.path("downloads"), PackageId::Time, Approved::Title("linchpin.time 2.0.0"));
    assert!(matches!(install(), Err(Error::Package(_))));
    fixture.assert_apps(2);
    fixture.write("fake.log", "");
    fixture.write("data/apps/finance/state/books", "legacy");
    assert_eq!(fixture.stack.stop(), Ok(()));
    assert!(fixture.read("fake.log").contains("finance down"));
    assert!(fixture.read("fake.log").contains("register down"));
    fixture.write("fake.project.json", &project);
    assert_eq!(fixture.stack.start_installed(), Ok(()));
    assert_eq!(fixture.read("data/apps/finance/state/books"), "legacy");
    assert!(fixture.read(".release/apps/register/gate.conf").contains("10.197.7.55:8790"));
    assert!(fixture.read(".release/apps/finance/gate.conf").contains("10.197.7.51:8786"));
    assert_eq!(install(), Ok(()));
}

#[test]
fn register_one_uses_finance_only_settings_after_setup_on_the_old_network() {
    let fixture = Fixture::installed();
    fixture.download(1);
    let project = fixture.read("fake.project.json");
    fixture.write("fake.project.json", &project.replace("10.197.7.48/28", "10.197.7.40/29"));
    let config = fixture.path("data/apps/register/config-v1");
    fs::remove_dir(&config).unwrap();
    assert_eq!(fixture.install_finance(1), Ok(()));
    let project = || fixture.read(".release/apps/register/compose.json");
    assert!(!project().contains("/register/config-v1"));
    fixture.stack.stop().unwrap();
    fs::create_dir(config).unwrap();
    fixture.stack.start_installed().unwrap();
    assert!(project().contains("/register/config-v1"));
}

#[test]
fn draft_uses_the_retained_store_and_rolls_back_a_failed_upgrade() {
    let fixture = Fixture::optional_draft();
    assert!(!fixture.read(".env").contains("RELEASE_DRAFT_IMAGE"));
    assert!(fixture.stack.apps().unwrap().is_empty());
    for folder in ["data/draft-config", "data/draft-state"] {
        fs::create_dir_all(fixture.path(folder)).unwrap();
    }
    fixture.write("data/draft-state/books", "retained");
    let install = |revision| {
        fixture.download_package(PackageId::Draft, revision);
        fixture.stack.install_app(&fixture.path("downloads"), PackageId::Draft, Approved::Title(&format!("linchpin.draft {revision}.0.0")))
    };
    assert_eq!(install(1), Ok(()));
    let gate = fixture.read(".release/apps/draft/gate.conf");
    assert!(gate.contains("listen 10.197.7.56:8785; allow 10.197.7.50; deny all;"));
    assert!(!gate.contains("8787"));
    let compose = fixture.read(".release/apps/draft/compose.json");
    assert!(compose.contains("data/draft-state") && compose.contains("data/draft-config"));
    fixture.write("fake.bad-apps", &image_of(PackageId::Draft, 2));
    assert_eq!(install(2), Err(Error::App), "{}", fixture.read("fake.log"));
    assert_eq!(fixture.read("data/draft-state/books"), "retained");
    assert_eq!(fixture.stack.apps().unwrap()[0].revision, 1);
    fixture.write("fake.log", "");
    fixture.write("fake.fail", "backup\n");
    assert_eq!(fixture.update(2), Err(Error::Backup));
    let log = fixture.read("fake.log");
    let at = |step: &str| log.find(step).unwrap();
    assert!(at("draft stop") < at("--profile * stop") && at("--profile * stop") < at("draft up"));
    fixture.write("fake.fail", "");
    assert_eq!(fixture.update(2), Ok(Updated::Succeeded), "{}", fixture.read("fake.log"));
    assert_eq!(fixture.stack.remove_app(PackageId::Draft), Ok(()));
    assert_eq!(fixture.read("data/draft-state/books"), "retained");
    assert_eq!(install(1), Ok(()));
}
