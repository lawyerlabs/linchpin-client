use super::*;
use crate::release::tests::{synthetic_v3_release, synthetic_v4_release, verify_synthetic};

const PROJECT: &str = r#"{"name": "test-stack", "services": {
  "edge": {"image": "nginx@DIGEST@", "restart": "unless-stopped", "tmpfs": ["/tmp"], "volumes": [{"type": "bind", "source": "@STACK@/edge.conf", "target": "/etc/edge.conf", "read_only": true}]},
  "app": {"image": "@APP@", "entrypoint": ["/opt/linchpin/bin/linchpin-app"], "command": ["--config", "/instance/config/app.json"],
    "volumes": [{"type": "bind", "source": "@STACK@/app-config", "target": "/instance/config", "read_only": true}]},
  "auth": {"image": "@AUTH@", "entrypoint": ["/opt/linchpin/bin/auth-server"],
    "command": ["serve", "--config", "/instance/config/auth.json", "--admission"],
    "volumes": [{"type": "bind", "source": "@STACK@/auth-config", "target": "/instance/config", "read_only": true},
      {"type": "bind", "source": "@STACK@/auth-state", "target": "/instance/state"}]},
  "init": {"image": "@AUTH@", "volumes": [{"type": "bind", "source": "@STACK@/app-config", "target": "/instance/app"}]},
  "plugins": {"image": "@PLUGINS@", "command": ["/instance/config/plugins.json"], "volumes": [
    {"type": "bind", "source": "@STACK@/plugins-config", "target": "/instance/config", "read_only": true},
    {"type": "bind", "source": "@STACK@/plugins-state", "target": "/instance/state"},
    {"type": "bind", "source": "@STACK@/plugins-vault-key", "target": "/instance/vault-key"},
    {"type": "volume", "source": "canlii-key", "target": "/instance/canlii-key"}]},
  "draft": {"image": "@DRAFT@", "command": ["/instance/config/draft.json"], "mem_limit": "2147483648", "volumes": [
    {"type": "bind", "source": "@STACK@/draft-config", "target": "/instance/config", "read_only": true},
    {"type": "bind", "source": "@STACK@/draft-state", "target": "/instance/state"}]},
  "canlii": {"image": "@CANLII@", "volumes": [{"type": "volume", "source": "canlii-key", "target": "/run/plugin-keys", "read_only": true}]},
  "app-gate": {"image": "nginx@DIGEST@", "environment": {"ASSISTANT_ADDRESS": "10.197.7.53", "TIME_ADDRESS": "10.197.7.55"}}
}, "networks": {"finance": {"name": "test-stack_finance", "internal": true, "driver_opts": {"com.docker.network.bridge.gateway_mode_ipv4": "isolated"}, "ipam": {"config": [{"subnet": "10.197.7.48/28"}]}}},
  "x-auth": {"image": "@AUTH@"}, "volumes": {"canlii-key": {"name": "test-stack_canlii-key",
  "driver_opts": {"device": "tmpfs", "o": "size=1m,mode=0700", "type": "tmpfs"}}}}"#;

const KEYS: &str = r#"{"database": "/instance/state/plugins.db", "receipt_file": "/instance/state/receipt/module.lm1",
  "vault_key_file": "/instance/vault-key/plugin-vault.key", "canlii_key_mount": "/instance/canlii-key"}"#;

/// Reports each image as verified, or fails.
struct Images(bool);

impl ImageEngine for Images {
    fn pull(&mut self, reference: &str) -> Result<String, PullError> {
        if self.0 { Ok(reference.to_owned()) } else { Err(PullError) }
    }
}

pub(super) struct Fixture {
    pub(super) folder: tempfile::TempDir,
    pub(super) stack: Stack,
}

impl Fixture {
    pub(super) fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        for name in
            ["app-config", "auth-config", "auth-state", "plugins-config", "plugins-state/receipt", "plugins-vault-key", "draft-config", "draft-state"]
        {
            fs::create_dir_all(root.join(name)).unwrap();
        }
        fs::write(root.join(".env"), "COMPOSE_PROJECT_NAME=test-stack\nSECRET=kept\n").unwrap();
        fs::write(root.join("fake.project.json"), PROJECT).unwrap();
        fs::write(root.join("plugins-config/plugins.json"), KEYS).unwrap();
        fs::write(root.join("edge.conf"), "").unwrap();
        fs::write(root.join("app-config/app.json"), "{}").unwrap();
        fs::write(root.join("auth-config/auth.json"), r#"{"data_directory": "/instance/state"}"#).unwrap();
        fs::write(root.join("draft-config/draft.json"), r#"{"state_dir": "/instance/state"}"#).unwrap();
        fs::write(root.join("draft-state/key"), "draft key").unwrap();
        fs::write(root.join("auth-state/users.db"), "users").unwrap();
        fs::write(root.join("plugins-state/receipt/module.lm1"), "receipt").unwrap();
        fs::write(root.join("plugins-vault-key/plugin-vault.key"), "vault key").unwrap();
        let docker = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-docker.sh");
        let stack = Stack::with(root, &docker, verify_synthetic, apps::tests::verify).unwrap();
        Self { folder, stack }
    }

    /// Release 1 is installed and runs.
    pub(super) fn installed() -> Self {
        let fixture = Self::with_backup();
        assert_eq!(fixture.install(1), Ok(()));
        fixture.write("fake.log", "");
        fixture
    }

    pub(super) fn optional_draft() -> Self {
        let fixture = Self::with_backup();
        let mut project: serde_json::Value = serde_json::from_str(&fixture.read("fake.project.json")).unwrap();
        project["services"].as_object_mut().unwrap().remove("draft");
        project["services"]["app-gate"]["environment"]["DRAFT_ADDRESS"] = "10.197.7.56".into();
        fixture.write("fake.project.json", &project.to_string());
        fixture.write("fake.optional", "");
        assert_eq!(fixture.install(1), Ok(()));
        fixture
    }

    fn with_backup() -> Self {
        let fixture = Self::new();
        let project = fixture.read("fake.project.json");
        fixture.write(
            "fake.project.json",
            &project.replace(
                r#"  "app-gate": {"#,
                r#"  "backup": {"image": "@BACKUP@"}, "restore": {"image": "@BACKUP@"},
  "app-gate": {"#,
            ),
        );
        fixture
    }

    pub(super) fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }

    pub(super) fn write(&self, name: &str, text: &str) {
        fs::write(self.path(name), text).unwrap();
    }

    pub(super) fn read(&self, name: &str) -> String {
        fs::read_to_string(self.path(name)).unwrap_or_default()
    }

    fn release(&self, revision: u64) -> PathBuf {
        let path = self.path("release.json");
        let id = format!("release-{revision}");
        let release = if self.path("fake.guarded").exists() {
            crate::release::tests::synthetic_v5_with_guard(revision, &id, true)
        } else if self.path("fake.optional").exists() {
            crate::release::tests::synthetic_v5_release(revision, &id)
        } else {
            synthetic_v4_release(revision, &id)
        };
        fs::write(&path, release).unwrap();
        path
    }

    fn install(&self, revision: u64) -> Result<(), Error> {
        self.stack.install(&self.release(revision), &format!("release-{revision}"), &mut Images(true))
    }

    pub(super) fn update(&self, revision: u64) -> Result<Updated, Error> {
        self.stack.update(&self.release(revision), &format!("release-{revision}"), &mut Images(true))
    }

    fn make_bad(&self, revision: u64) {
        self.write("fake.bad", &format!("{}\n", app(revision)));
    }

    fn assert_in_service(&self, revision: u64) {
        assert_eq!(self.stack.check().unwrap().manifest().revision, revision);
        assert!(self.read(".env").contains(&format!("LINCHPIN_RELEASE_APP_IMAGE={}\n", app(revision))));
    }

    fn copy_exists(&self) -> bool {
        self.path(".release/rollback/data").exists()
    }
}

fn app(revision: u64) -> String {
    format!("ghcr.io/lawyerlabs/linchpin/app@sha256:{revision:064x}")
}

#[test]
fn install_pins_only_the_release_images_and_records_the_release() {
    let fixture = Fixture::new();
    fixture.write(".env", "COMPOSE_PROJECT_NAME=test-stack\nLINCHPIN_RELEASE_APP_IMAGE=old\nSECRET=kept\n");
    assert_eq!(fixture.install(1), Ok(()));
    fixture.assert_in_service(1);
    let environment = fixture.read(".env");
    assert!(environment.starts_with("COMPOSE_PROJECT_NAME=test-stack\nSECRET=kept\nLINCHPIN_RELEASE_APP_IMAGE="));
    assert_eq!(environment.matches("LINCHPIN_RELEASE_").count(), 9);
    let mode = |name: &str| fs::metadata(fixture.path(name)).unwrap().permissions().mode() & 0o777;
    assert_eq!((mode(".env"), mode(".release"), mode(".release/installed-release.json")), (0o600, 0o700, 0o600));
    assert_eq!(fixture.install(2), Err(Error::AlreadyInstalled));
}

#[test]
fn a_release_that_is_not_approved_or_not_authentic_changes_nothing() {
    let fixture = Fixture::new();
    let release = fixture.release(1);
    assert_eq!(fixture.stack.install(&release, "release-2", &mut Images(true)), Err(Error::NotApproved));
    fs::write(&release, fixture.read("release.json").replace("release-1", "release-9")).unwrap();
    assert_eq!(fixture.stack.install(&release, "release-9", &mut Images(true)), Err(Error::Release));
    assert_eq!(fixture.update(2), Err(Error::NotInstalled));
    assert_eq!(fixture.read("fake.log"), "");
}

#[test]
fn a_failed_install_restores_the_settings_and_can_run_again() {
    let fixture = Fixture::new();
    let before = fixture.read(".env");
    fixture.make_bad(1);
    assert_eq!(fixture.install(1), Err(Error::Start));
    assert_eq!(fixture.read(".env"), before);
    assert!(fixture.stack.installed().unwrap().is_none());
    assert!(!fixture.path("fake.running").exists() && !fixture.copy_exists());
    // Setup made this data. The failed release changed it.
    assert_eq!(fixture.read("draft-state/key"), "draft key");
    assert_eq!(fixture.read("auth-state/users.db"), "users");
    assert_eq!(fixture.read("plugins-state/receipt/module.lm1"), "receipt");
    fixture.write("fake.bad", "");
    assert_eq!(fixture.install(1), Ok(()));
}

#[test]
fn an_update_keeps_the_data_and_deletes_the_copy() {
    let fixture = Fixture::installed();
    assert_eq!(fixture.update(2), Ok(Updated::Succeeded));
    fixture.assert_in_service(2);
    assert_eq!(fixture.read("auth-state/users.db"), "users");
    assert!(!fixture.copy_exists());
    let log = fixture.read("fake.log");
    let step = |name: &str| log.find(name).unwrap();
    assert!(step(" stop\n") < step("run --rm --name linchpin-stack-backup-") && step("run --rm --name linchpin-stack-backup-") < step("copy save"));
    assert!(step("copy save") < step("\nup "));
    assert_eq!(fixture.update(2), Err(Error::Release));
    assert_eq!(fixture.update(1), Err(Error::Release));
}

#[test]
fn an_update_requires_a_verified_encrypted_backup_before_changing_the_release() {
    let fixture = Fixture::installed();
    fixture.write("fake.fail", "backup\n");
    assert_eq!(fixture.update(2), Err(Error::Backup));
    fixture.assert_in_service(1);
    assert_eq!(fixture.read("auth-state/users.db"), "users");
    assert!(!fixture.copy_exists());

    let project = fixture.read("fake.project.json");
    fixture.write("fake.fail", "");
    fixture.write("fake.log", "");
    fixture.write("fake.project.json", &project.replace(r#"  "backup": {"image": "@BACKUP@"}, "#, ""));
    assert_eq!(fixture.update(2), Err(Error::Stack("it has no signed encrypted backup service")));
    assert!(!fixture.read("fake.log").contains(" stop\n"));
    fixture.assert_in_service(1);
}

#[test]
fn a_failed_update_restores_the_previous_release_and_its_data() {
    let fixture = Fixture::installed();
    let started = fixture.read("auth-state/started");
    fixture.make_bad(2);
    assert_eq!(fixture.update(2), Ok(Updated::RolledBack));
    fixture.assert_in_service(1);
    assert_eq!(fixture.read("auth-state/users.db"), "users");
    assert_eq!(fixture.read("plugins-state/receipt/module.lm1"), "receipt");
    assert_eq!(fixture.read("draft-state/key"), "draft key");
    // Only the start of the previous release is new. The failed release left nothing.
    assert_eq!(fixture.read("auth-state/started"), format!("{started}{}\n", app(1)));
    assert_eq!(fixture.read("plugins-vault-key/plugin-vault.key"), "vault key");
    assert!(!fixture.copy_exists());
    assert_eq!(fixture.update(3), Ok(Updated::Succeeded));
    fixture.assert_in_service(3);
}

#[test]
fn a_failed_rollback_keeps_the_copy_and_stops_later_changes() {
    let fixture = Fixture::installed();
    fixture.make_bad(2);
    fixture.write("fake.fail", "copy restore\n");
    assert_eq!(fixture.update(2), Ok(Updated::ManualRecovery));
    assert!(fixture.copy_exists());
    assert_eq!(fixture.read(".release/rollback/data/auth/users.db"), "users");
    assert_eq!(fixture.update(3), Err(Error::Interrupted));
    assert_eq!(fixture.stack.start_installed(), Err(Error::Interrupted));
    assert_eq!(fixture.stack.recover(), Err(Error::Unhealthy));
    assert!(fixture.copy_exists());

    fixture.write("fake.fail", "");
    assert_eq!(fixture.stack.recover(), Ok(Recovered::Installed));
    fixture.assert_in_service(1);
    assert_eq!(fixture.read("auth-state/users.db"), "users");
    assert!(!fixture.copy_exists());
    assert_eq!(fixture.update(3), Ok(Updated::Succeeded));
}

#[test]
fn recover_after_a_power_loss_during_the_image_download_or_the_copy() {
    let fixture = Fixture::installed();
    fixture.write(".release/preparation-outcome.lock", "");
    assert_eq!(fixture.update(2), Err(Error::Interrupted));
    // The services were stopped, and the copy is not complete. It must not replace the data.
    fs::remove_file(fixture.path("fake.running")).unwrap();
    fs::create_dir_all(fixture.path(".release/rollback/data/auth")).unwrap();
    assert_eq!(fixture.stack.recover(), Ok(Recovered::Installed));
    fixture.assert_in_service(1);
    assert_eq!(fixture.read("auth-state/users.db"), "users");
    assert_eq!(fixture.update(2), Ok(Updated::Succeeded));
}

#[test]
fn an_update_that_cannot_copy_the_data_starts_the_previous_release() {
    for failure in ["--profile * stop\n", "copy save\n"] {
        let fixture = Fixture::installed();
        fixture.write("fake.fail", failure);
        assert_eq!(fixture.update(2), Ok(Updated::NotStarted), "{failure}");
        fixture.assert_in_service(1);
        fixture.write("fake.fail", "");
        assert_eq!(fixture.update(2), Ok(Updated::Succeeded), "{failure}");
    }
}

#[test]
fn an_update_without_room_for_the_rollback_copy_starts_the_previous_release() {
    let fixture = Fixture::installed();
    fixture.write("fake.free", "1000\n");
    assert_eq!(fixture.update(2), Err(Error::Space));
    fixture.assert_in_service(1);
    assert!(!fixture.copy_exists() && !fixture.read("fake.log").contains("copy save"));
    fixture.write("fake.free", "100000000\n");
    assert_eq!(fixture.update(2), Ok(Updated::Succeeded));
}

#[test]
fn the_vault_key_is_never_copied_with_the_data() {
    let fixture = Fixture::installed();
    fixture.write("plugins-state/plugin-vault.key", "vault key");
    assert_eq!(fixture.update(2), Ok(Updated::NotStarted));
    fixture.assert_in_service(1);
    assert!(!fixture.path(".release/rollback/data/plugins/plugin-vault.key").exists());
}

#[test]
fn data_behind_a_symbolic_link_stops_the_update() {
    let fixture = Fixture::installed();
    std::os::unix::fs::symlink("/instance/vault-key", fixture.path("plugins-state/link")).unwrap();
    assert_eq!(fixture.update(2), Ok(Updated::NotStarted));
    fixture.assert_in_service(1);
}

#[test]
fn an_update_does_not_stop_the_services_before_all_checks_pass() {
    let refused = |fixture: &Fixture, error: Error, images: bool| {
        let result = fixture.stack.update(&fixture.release(2), "release-2", &mut Images(images));
        assert_eq!(result, Err(error));
        assert!(!fixture.read("fake.log").contains("stop"));
    };
    let fixture = Fixture::installed();
    refused(&fixture, Error::Images, false);
    fixture.assert_in_service(1);

    let project = fixture.read("fake.project.json");
    let data = "a service has writable data that a rollback cannot restore";
    let image = "a Linchpin service does not use the signed image";
    for (from, to, reason) in [
        ("/instance/vault-key", "/instance/other", data),
        ("nginx@DIGEST@", "nginx:latest", "each other service must have an image with a sha256 digest"),
        ("@PLUGINS@", "plugins:dev", image),
        ("@DRAFT@", "draft:dev", image),
        ("\"draft\"", "\"other\"", "a Linchpin service is absent"),
        ("\"plugins\"", "\"other\"", "a Linchpin service is absent"),
        ("\"canlii\": {\"image\"", "\"other\": {\"image\"", "a Linchpin service is absent"),
    ] {
        fixture.write("fake.project.json", &project.replace(from, to));
        refused(&fixture, Error::Stack(reason), true);
    }
    fixture.write("fake.project.json", &project);
    let inside = "a plugin key is in the data that an update copies";
    for (from, to, reason) in [
        ("/instance/vault-key/plugin-vault.key", "/instance/state/master.key", inside),
        ("/instance/vault-key/plugin-vault.key", "/instance/vault-key/../state/master.key", inside),
        ("/instance/canlii-key", "/instance/state/plain", inside),
        ("\"canlii_key_mount\"", "\"key_mounts\": {\"firm.legalx\": \"/instance/state/plain\"}, \"canlii_key_mount\"", inside),
        ("/instance/state/plugins.db", "/instance/vault-key/plugins.db", "the plugin database is not in the data that an update copies"),
        ("/instance/state/plugins.db", "/tmp/plugins.db", "the plugin database is not in the data that an update copies"),
        ("/instance/state/receipt", "/instance/vault-key", "a plugin receipt is not in the data that an update copies"),
        ("vault_key_file", "other", "vault_key_file is not set, so the vault key is in the plugin data"),
        ("{", "", "the plugin service configuration cannot be read"),
    ] {
        fixture.write("plugins-config/plugins.json", &KEYS.replace(from, to));
        refused(&fixture, Error::Stack(reason), true);
    }
    for app in ["finance", "time", "assistant"] {
        let mut settings: serde_json::Value = serde_json::from_str(KEYS).unwrap();
        settings[app] = serde_json::json!({"receipt_file": "/instance/vault-key/receipt.lm1"});
        fixture.write("plugins-config/plugins.json", &settings.to_string());
        refused(&fixture, Error::Stack("a plugin receipt is not in the data that an update copies"), true);
    }
    fixture.write("plugins-config/plugins.json", KEYS);
    fs::create_dir(fixture.path("plugins-state/vault")).unwrap();
    fs::create_dir(fixture.path("auth-state/vault")).unwrap();
    std::os::unix::fs::symlink(fixture.path("plugins-state/vault"), fixture.path("alias")).unwrap();
    for source in ["plugins-state/vault", "auth-state/vault", "alias"] {
        fixture.write("fake.project.json", &project.replace("@STACK@/plugins-vault-key", &format!("@STACK@/{source}")));
        refused(&fixture, Error::Stack(inside), true);
    }
    fs::create_dir_all(fixture.path(".release/rollback/data/auth")).unwrap();
    for source in [".release/rollback/data/auth", ".release", ".", "plugins-state", "plugins-state/receipt"] {
        fixture.write("fake.project.json", &project.replace("@STACK@/auth-state", &format!("@STACK@/{source}")));
        let result = fixture.stack.project(&fixture.stack.installed().unwrap().unwrap());
        assert_eq!(result.err(), Some(Error::Stack("the data folders and .release must be separate folders")), "{source}");
    }
    // SAVE would delete the only vault key, or a file that another service uses.
    fs::copy(fixture.path("auth-config/auth.json"), fixture.path("auth.json")).unwrap();
    let separate = "the data folders and .release must be separate folders";
    for (from, to) in [
        ("@STACK@/plugins-vault-key", "@STACK@/.release/rollback/data/auth"),
        ("@STACK@/edge.conf", "@STACK@/.release/rollback/data/auth"),
        // The configuration can be in the copy, below the mounted folder.
        ("@STACK@/auth-config", "@STACK@"),
        ("@STACK@/edge.conf", "@STACK@/.."),
    ] {
        fixture.write("fake.project.json", &project.replace(from, to));
        refused(&fixture, Error::Stack(separate), true);
    }
    let end = r#""volumes": {"canlii-key""#;
    let edge = r#""tmpfs": ["/tmp"], "volumes": ["#;
    let field = "a service has a Compose field that the tool does not support";
    let memory = "a tmpfs is in a mounted folder, or a mount path is not absolute";
    let plugins = r#""image": "@PLUGINS@", "#;
    let state = r#"{"type": "bind", "source": "@STACK@/plugins-state""#;
    let known = "services can use only folders, tmpfs and Docker volumes in memory";
    for (from, to, reason) in [
        // These can replace the checked plugin configuration.
        (end, format!(r#""secrets": {{"s": {{"file": "@STACK@/edge.conf"}}}}, {end}"#), known),
        (end, format!(r#""configs": {{"c": {{"content": "x"}}}}, {end}"#), known),
        (edge, format!(r#""volumes_from": ["auth"], {edge}"#), field),
        (edge, format!(r#""post_start": [], {edge}"#), field),
        // The memory disk hides the database, which is lost when the service stops.
        (plugins, format!(r#""tmpfs": ["/tmp", "/instance/state/db:size=1m"], {plugins}"#), memory),
        (plugins, format!(r#""tmpfs": ["/tmp/../instance/state"], {plugins}"#), memory),
        (state, format!(r#"{{"type": "tmpfs", "target": "/instance/state/db"}}, {state}"#), memory),
        // The volume can already exist with other options, or it can have no name.
        (edge, format!(r#"{edge}{{"type": "volume", "source": "other", "target": "/x"}}, "#), known),
        (edge, format!(r#"{edge}{{"type": "volume", "target": "/x"}}, "#), known),
        ("@STACK@/edge.conf", "@STACK@/absent".to_owned(), "a file or folder that a service uses does not exist"),
    ] {
        assert!(project.contains(from));
        let project = project.replace(from, &to).replace(end, r#""volumes": {"other": {"name": "o"}, "canlii-key""#);
        fixture.write("fake.project.json", &project);
        refused(&fixture, Error::Stack(reason), true);
    }
    fixture.write("fake.project.json", &project.replace("@STACK@/plugins-vault-key", "@STACK@"));
    fixture.write("plugins-config/plugins.json", &KEYS.replace("vault-key/plugin", "vault-key/.release/rollback/data/plugin"));
    refused(&fixture, Error::Stack(inside), true);
    fixture.write("plugins-config/plugins.json", KEYS);
    fixture.write("fake.project.json", &project);
    fs::remove_dir_all(fixture.path(".release/rollback")).unwrap();
    std::os::unix::fs::symlink(fixture.folder.path(), fixture.path(".release/rollback")).unwrap();
    refused(&fixture, Error::Stack(separate), true);
    let release = fixture.stack.installed().unwrap().unwrap();
    let live = Data { project: String::new(), folders: Vec::new() };
    fs::create_dir(fixture.path("data")).unwrap();
    assert!(fixture.stack.copy(DISCARD, &live, super::image(&release, "auth").unwrap(), Place::Release).is_err() && fixture.path("data").exists());
    fs::remove_file(fixture.path(".release/rollback")).unwrap();
    // A Docker volume must be in memory, and only the CanLII key can be in it.
    let folder = "the data of a service is not in a folder";
    let options = r#""device": "tmpfs", "o": "size=1m,mode=0700", "type": "tmpfs""#;
    for (from, to, reason) in [
        (r#"{"type": "bind", "source": "@STACK@/plugins-vault-key""#, r#"{"type": "volume", "source": "canlii-key""#, inside),
        (r#"{"type": "bind", "source": "@STACK@/plugins-state""#, r#"{"type": "volume", "source": "canlii-key""#, folder),
        (options, r#""device": "/x", "o": "bind", "type": "none""#, inside),
        (options, r#""device": "tmpfs", "o": "bind", "type": "tmpfs""#, inside),
        (r#""driver_opts""#, r#""external": true, "driver_opts""#, inside),
        (r#""driver_opts""#, r#""driver": "other", "driver_opts""#, inside),
    ] {
        assert!(project.contains(from));
        fixture.write("fake.project.json", &project.replace(from, to));
        refused(&fixture, Error::Stack(reason), true);
    }
    fixture.write("fake.project.json", &project);
    // The volume can contain a symbolic link to the plugin data.
    fixture.write("plugins-config/plugins.json", &KEYS.replace("/instance/canlii-key", "/instance/canlii-key/link"));
    refused(&fixture, Error::Stack(inside), true);
    // The LegalX key can also be in a Docker volume in memory.
    let both =
        |legalx: &str| KEYS.replace("\"canlii_key_mount\"", &format!("\"key_mounts\": {{\"firm.legalx\": \"{legalx}\"}}, \"canlii_key_mount\""));
    let volume = r#"{"type": "volume", "source": "canlii-key", "target": "/instance/canlii-key"}"#;
    let legalx = project
        .replace(volume, &format!(r#"{volume}, {{"type": "volume", "source": "legalx-key", "target": "/instance/legalx-key"}}"#))
        .replace(end, &format!(r#""volumes": {{"legalx-key": {{"name": "test-stack_legalx-key", "driver_opts": {{{options}}}}}, "canlii-key""#));
    fixture.write("fake.project.json", &legalx);
    fixture.write("plugins-config/plugins.json", &both("/instance/legalx-key"));
    fixture.stack.project(&fixture.stack.installed().unwrap().unwrap()).unwrap();
    for place in ["/instance/state/plain", "/instance/legalx-key/link", "/tmp/legalx"] {
        fixture.write("plugins-config/plugins.json", &both(place));
        refused(&fixture, Error::Stack(inside), true);
    }
    fixture.write("fake.project.json", &project);
    fixture.write("plugins-config/plugins.json", KEYS);
    // Compose would use this older volume and ignore the options in the stack files.
    for found in [r#"[{"Driver": "local", "Options": null}]"#, r#"[{"Driver": "local", "Options": {"device": "/x", "o": "bind", "type": "none"}}]"#] {
        fixture.write("fake.volume", found);
        refused(&fixture, Error::Stack("a Docker volume of the stack is not in memory"), true);
    }
    fixture.write("fake.volume", &format!(r#"[{{"Driver": "local", "Options": {{{options}}}}}]"#));
    // The mount is the full stack folder, and the key is in the plugin data below it.
    fixture.write("plugins-config/plugins.json", &KEYS.replace("vault-key/plugin", "vault-key/plugins-state/plugin"));
    fixture.write("fake.project.json", &project.replace("@STACK@/plugins-vault-key", "@STACK@"));
    refused(&fixture, Error::Stack(inside), true);
    fixture.write("plugins-config/plugins.json", KEYS);
    // The service would read another configuration than the one that was checked.
    let command = r#""command": ["/instance/config/plugins.json"]"#;
    let config = r#"{"type": "bind", "source": "@STACK@/plugins-config", "target": "/instance/config", "read_only": true}"#;
    fixture.write("other.json", &KEYS.replace("/instance/vault-key/", "/instance/state/"));
    for (from, to, reason) in [
        (command, r#""command": ["/other.json", "/instance/config/plugins.json"]"#.to_owned(), "the plugin service configuration cannot be read"),
        (command, format!(r#""entrypoint": ["/bin/other"], {command}"#), "the plugin service configuration cannot be read"),
        (
            config,
            format!(r#"{config}, {{"type": "bind", "source": "@STACK@/other.json", "target": "/instance/config/plugins.json", "read_only": true}}"#),
            inside,
        ),
    ] {
        fixture.write("fake.project.json", &project.replace(from, &to));
        refused(&fixture, Error::Stack(reason), true);
    }
    fixture.write("fake.project.json", &project);
    // A schema 3 release has no plugin service image.
    let old = fixture.path("old.json");
    fs::write(&old, synthetic_v3_release(2, "release-2", "published")).unwrap();
    assert_eq!(fixture.stack.update(&old, "release-2", &mut Images(true)), Err(Error::Stack(image)));
    assert!(!fixture.read("fake.log").contains("stop"));

    fs::remove_file(fixture.path("fake.running")).unwrap();
    refused(&fixture, Error::Unhealthy, true);
}

#[test]
fn only_one_change_runs_at_a_time() {
    let fixture = Fixture::installed();
    let _lock = fixture.stack.lock().unwrap();
    assert_eq!(fixture.update(2), Err(Error::Busy));
}

#[test]
fn stop_and_start_keep_the_installed_release() {
    let fixture = Fixture::installed();
    assert_eq!(fixture.stack.stop(), Ok(()));
    assert_eq!(fixture.stack.check().err(), Some(Error::Unhealthy));
    assert_eq!(fixture.stack.start_installed(), Ok(()));
    fixture.assert_in_service(1);
}

#[test]
fn auth_and_app_data_must_be_in_the_copied_folders() {
    let fixture = Fixture::installed();
    let project = fixture.read("fake.project.json");
    let refused = |reason| {
        assert_eq!(fixture.update(2), Err(Error::Stack(reason)));
        assert!(!fixture.read("fake.log").contains("stop"));
    };
    let auth = "the auth data is not in the data that an update copies";
    for place in ["/auth-live", "/instance/config", "/instance/state/../live", "state"] {
        fixture.write("auth-config/auth.json", &format!(r#"{{"data_directory": "{place}"}}"#));
        refused(auth);
    }
    fixture.write("auth-config/auth.json", "{}");
    refused("the auth service configuration cannot be read");
    fixture.write("auth-config/auth.json", r#"{"data_directory": "/instance/state/auth"}"#);
    for (from, to) in [("--admission", "--other"), ("/opt/linchpin/bin/auth-server", "/bin/sh"), ("/instance/config/auth.json", "/other/auth.json")] {
        fixture.write("fake.project.json", &project.replace(from, to));
        refused("the auth service configuration cannot be read");
    }
    fixture.write("fake.project.json", &project.replace("/opt/linchpin/bin/linchpin-app", "/bin/sh"));
    refused("the app service configuration cannot be read");
    fixture.write("fake.project.json", &project.replace(r#""init": {"#, r#""share": {"image": "s@sha256:0"}, "init": {"#));
    refused("a Linchpin service does not use the signed image");

    // The app has no writable folder in this stack.
    fixture.write("fake.project.json", &project);
    let places = [r#""sign": {"state_dir": "@"}"#, r#""firm_settings": {"state_dir": "@"}"#, r#""capture": {"data_dir": "@"}"#];
    for place in places {
        fixture.write("app-config/app.json", &format!("{{{}}}", place.replace('@', "/instance/app-state/x")));
        refused("the app data is not in the data that an update copies");
    }
    fs::create_dir(fixture.path("app-state")).unwrap();
    let config = r#"{"type": "bind", "source": "@STACK@/app-config", "target": "/instance/config", "read_only": true}"#;
    let state = format!(r#"{config}, {{"type": "bind", "source": "@STACK@/app-state", "target": "/instance/app-state"}}"#);
    fixture.write("fake.project.json", &project.replace(config, &state));
    assert_eq!(fixture.update(2), Ok(Updated::Succeeded));
}

#[test]
fn draft_data_must_be_in_the_copied_folder() {
    let fixture = Fixture::installed();
    let project = fixture.read("fake.project.json");
    let refused = |reason| {
        assert_eq!(fixture.update(2), Err(Error::Stack(reason)));
        assert!(!fixture.read("fake.log").contains("stop"));
    };
    for place in ["/draft-live", "/instance/config", "/instance/state/../live", "state"] {
        fixture.write("draft-config/draft.json", &format!(r#"{{"state_dir": "{place}"}}"#));
        refused("the Draft data is not in the data that an update copies");
    }
    let unreadable = "the Draft service configuration cannot be read";
    fixture.write("draft-config/draft.json", "{}");
    refused(unreadable);
    fixture.write("draft-config/draft.json", r#"{"state_dir": "/instance/state"}"#);
    let command = r#""command": ["/instance/config/draft.json"]"#;
    let state = r#", "target": "/instance/state"}]},
  "canlii""#;
    for (from, to, reason) in [
        (command, r#""command": ["/other.json", "/instance/config/draft.json"]"#.to_owned(), unreadable),
        (command, format!(r#""entrypoint": ["/bin/other"], {command}"#), unreadable),
        (state, state.replace(r#"state"}"#, r#"state", "read_only": true}"#), "the data of a service was not found"),
        (state, state.replace("/instance/state", "/instance/other"), "a service has writable data that a rollback cannot restore"),
    ] {
        assert!(project.contains(from));
        fixture.write("fake.project.json", &project.replace(from, &to));
        refused(reason);
    }
    // The service would use a key that is not in the copy.
    fixture.write("separate.key", "other key");
    for service in ["auth", "plugins", "draft"] {
        let state = format!(r#"{{"type": "bind", "source": "@STACK@/{service}-state", "target": "/instance/state"}}"#);
        let key = r#"{"type": "bind", "source": "@STACK@/separate.key", "target": "/instance/state/key", "read_only": true}"#;
        assert!(project.contains(&state));
        fixture.write("fake.project.json", &project.replace(&state, &format!("{state}, {key}")));
        refused("a mount is inside a data folder, so an update does not copy it");
    }
    fixture.write("fake.project.json", &project);
    assert_eq!(fixture.update(2), Ok(Updated::Succeeded));
}

#[test]
fn a_rollback_restores_the_mail_setting() {
    let fixture = Fixture::with_backup();
    let project = fixture.read("fake.project.json");
    let state = r#"{"type": "bind", "source": "@STACK@/auth-state", "target": "/instance/state"}"#;
    let mail = r#"{"type": "bind", "source": "@STACK@/mail-config", "target": "/instance/mail"}"#;
    assert!(project.contains(state));
    fs::create_dir(fixture.path("mail-config")).unwrap();
    fixture.write("mail-config/mail.json", "mail");
    fixture.write("fake.project.json", &project.replace(state, &format!("{state}, {mail}")));
    assert_eq!(fixture.install(1), Ok(()));
    fixture.make_bad(2);
    assert_eq!(fixture.update(2), Ok(Updated::RolledBack));
    assert_eq!(fixture.read("mail-config/mail.json"), "mail");
    assert_eq!(fixture.read("auth-state/users.db"), "users");

    // The mail setting does not take the place of the auth data.
    fixture.write("fake.project.json", &project.replace(state, mail));
    assert_eq!(fixture.update(2), Err(Error::Stack("the data of a service was not found")));
}

/// The project with the Share service of the guided setup.
fn with_share(project: &str) -> String {
    let start = serde_json::to_string(&SHARE_START.replace('$', "$$")).unwrap();
    let share = format!(
        r#""share": {{"image": "@SHARE@", "entrypoint": ["/bin/sh", "-c", {start}], "volumes": [
        {{"type": "bind", "source": "@STACK@/share-config", "target": "/instance/config", "read_only": true}},
        {{"type": "bind", "source": "@STACK@/share-state", "target": "/instance/share-state"}}]}}, "init": {{"#
    );
    project.replace(r#""init": {"#, &share)
}

#[test]
fn share_is_installed_and_rolled_back_with_its_data() {
    let fixture = Fixture::with_backup();
    fs::create_dir(fixture.path("share-config")).unwrap();
    fs::create_dir_all(fixture.path("share-state/blobs")).unwrap();
    fixture.write("share-state/share.sqlite", "shares");
    fixture.write("share-state/blobs/one", "file");
    let project = with_share(&fixture.read("fake.project.json"));
    fixture.write("fake.project.json", &project);
    assert_eq!(fixture.install(1), Ok(()));
    fixture.make_bad(2);
    assert_eq!(fixture.update(2), Ok(Updated::RolledBack));
    assert_eq!((fixture.read("share-state/share.sqlite"), fixture.read("share-state/blobs/one")), ("shares".into(), "file".into()));

    fixture.write("fake.log", "");
    let refused = |error| {
        assert_eq!(fixture.update(3), Err(error));
        assert!(!fixture.read("fake.log").contains("stop"));
    };
    // Without a health check, a Share service that restarts again and again can look correct.
    for health in ["", "unhealthy"] {
        fixture.write("fake.share-health", health);
        refused(Error::Unhealthy);
    }
    fs::remove_file(fixture.path("fake.share-health")).unwrap();
    fixture.write("fake.canlii-health", "unhealthy");
    refused(Error::Unhealthy);
    fs::remove_file(fixture.path("fake.canlii-health")).unwrap();
    let start = "the share service does not have the start command of the guided setup";
    let state = r#"{"type": "bind", "source": "@STACK@/share-state", "target": "/instance/share-state"}"#;
    for (from, to, reason) in [
        ("--db /instance/share-state/", "--db /tmp/", start),
        ("/instance/share-state/blobs", "/instance/share-state/../blobs", start),
        (r#""/bin/sh", "-c""#, r#""/bin/sh", "-x", "-c""#, start),
        (r#"@SHARE@", "#, r#"@SHARE@", "command": ["more"], "#, start),
        (r#""target": "/instance/share-state""#, r#""target": "/instance/other""#, "a service has writable data that a rollback cannot restore"),
        (state, r#"{"type": "tmpfs", "target": "/instance/share-state"}"#, "the data of a service was not found"),
        ("@SHARE@", "share:dev", "a Linchpin service does not use the signed image"),
        ("@CANLII@", "canlii:dev", "a Linchpin service does not use the signed image"),
    ] {
        assert!(project.contains(from), "{from}");
        fixture.write("fake.project.json", &project.replace(from, to));
        refused(Error::Stack(reason));
    }
    fixture.write("fake.project.json", &project);
    assert_eq!(fixture.update(3), Ok(Updated::Succeeded));
}

#[test]
fn the_guided_setup_starts_share_with_the_command_that_is_checked() {
    let compose = include_str!("../../../../deploy/compose/compose.desktop.yaml");
    let indented: String = SHARE_START.replace('$', "$$").lines().map(|line| format!("        {line}\n")).collect();
    assert!(compose.contains(&format!("      - /bin/sh\n      - -c\n      - |\n{indented}    volumes:\n")));
}

/// The project with the parts that only the guided setup has.
fn guided(project: &str) -> String {
    let command = |name: &str| format!(r#""command": ["/instance/config/{name}.json"]"#);
    let program = |name: &str| format!(r#""entrypoint": ["/opt/linchpin/bin/linchpin-{name}-service"], {}"#, command(name));
    let sockets = r#"{"type": "volume", "source": "staff-socket", "target": "/run/linchpin-tailscale"}"#;
    let backup = |name: &str| {
        format!(
            r#""{name}": {{"image": "@BACKUP@", "cap_add": ["CHOWN", "DAC_OVERRIDE", "FOWNER"], "volumes": [{sockets},
            {{"type": "bind", "source": "@STACK@/auth-state", "target": "/data/auth-state"}}]}}, "#
        )
    };
    let init = format!(
        r#"{}{}"init": {{"image": "@INIT@", "cap_add": ["CHOWN", "SETUID", "SETGID"], "volumes": [{sockets}, "#,
        backup("backup"),
        backup("restore")
    );
    let volumes = r#""volumes": {"staff-socket": {"name": "test-stack_staff-socket",
        "driver_opts": {"device": "tmpfs", "o": "size=1m,mode=0755", "type": "tmpfs"}}, "canlii-key""#;
    with_share(project)
        .replace(&command("plugins"), &program("plugins"))
        .replace(&command("draft"), &program("draft"))
        .replace(r#""init": {"image": "@AUTH@", "volumes": ["#, &init)
        .replace(r#""edge": {"#, r#""edge": {"hostname": "test", "#)
        .replace(r#""volumes": {"canlii-key""#, volumes)
}

fn guided_fixture() -> (Fixture, String) {
    let fixture = Fixture::new();
    fs::create_dir(fixture.path("share-config")).unwrap();
    fs::create_dir(fixture.path("share-state")).unwrap();
    let project = guided(&fixture.read("fake.project.json"));
    fixture.write("fake.project.json", &project);
    (fixture, project)
}

#[test]
fn the_guided_setup_is_prepared_installed_and_updated() {
    let (fixture, project) = guided_fixture();
    let prepare = |images| fixture.stack.prepare_setup(&fixture.release(1), "release-1", &mut Images(images));
    // Before setup, the configurations do not exist.
    let config = fixture.read("plugins-config/plugins.json");
    fs::remove_dir_all(fixture.path("plugins-config")).unwrap();
    let environment = fixture.read(".env");
    assert_eq!(prepare(false), Err(Error::Images));
    fixture.write("fake.project.json", &project.replace("@INIT@", "init:dev"));
    assert_eq!(prepare(true), Err(Error::Stack("a Linchpin service does not use the signed image")));
    fixture.write("fake.project.json", &project);
    assert_eq!(fixture.stack.prepare_setup(&fixture.release(1), "release-2", &mut Images(true)), Err(Error::NotApproved));
    assert_eq!(fixture.read(".env"), environment);
    assert_eq!(prepare(true), Ok(()));
    assert!(fixture.read(".env").contains("LINCHPIN_RELEASE_INIT_IMAGE=") && !fixture.path("fake.running").exists());
    assert!(fixture.stack.installed().unwrap().is_none());

    fs::create_dir(fixture.path("plugins-config")).unwrap();
    fixture.write("plugins-config/plugins.json", &config);
    assert_eq!(fixture.install(1), Ok(()));
    assert_eq!(prepare(true), Err(Error::AlreadyInstalled));
    fixture.make_bad(2);
    assert_eq!(fixture.update(2), Ok(Updated::RolledBack));
    assert_eq!(fixture.update(3), Ok(Updated::Succeeded));
    fixture.assert_in_service(3);
}

#[test]
fn guided_restore_guard_matches_the_compose_entrypoint_and_command() {
    let compose = include_str!("../../../../deploy/compose/compose.desktop.yaml");
    let script: String = RESTORE_GUARD.replace('$', "$$").lines().map(|line| format!("    {line}\n")).collect();
    assert!(compose.contains(&format!("  - /bin/sh\n  - -ec\n  - |\n{script}  - restore-guard\n")));
    assert!(compose.contains(&format!("    command: [{GUARD_COMMAND}]\n")));
}

/// The packaged guided setup, as Docker Compose renders it. Only the image names are placeholders,
/// which the fake Docker fills in for each release. These tests need the `docker compose` command.
fn guarded_fixture() -> (Fixture, serde_json::Value) {
    let fixture = Fixture::new();
    let root = fixture.folder.path();
    fixture.write("compose.yaml", include_str!("../../../../deploy/compose/compose.yaml"));
    fixture.write("compose.desktop.yaml", include_str!("../../../../deploy/compose/compose.desktop.yaml"));
    fixture.write(".env", &include_str!("../../../../deploy/compose/desktop.env").replace(":compose.build.yaml", ""));
    let real = Stack::with(root, Path::new("docker"), verify_synthetic, apps::tests::verify).unwrap();
    let render = |arguments: &[&str]| {
        let mut command = real.compose_command();
        for role in ["APP", "AUTH", "SHARE", "INIT", "BACKUP", "PLUGINS", "CANLII"] {
            command.env(format!("{VARIABLE_PREFIX}{role}_IMAGE"), format!("@{role}@"));
        }
        let output = command.args(arguments).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap()
    };
    let rendered = render(&["--profile", "*", "config", "--format", "json"]);
    fixture.write("fake.project.json", &rendered);
    fixture.write("fake.services", &render(&["config", "--services"]));
    fixture.write("fake.guarded", "");
    fixture.write("fake.optional", "");
    let project: serde_json::Value = serde_json::from_str(&rendered).unwrap();
    // The bundle and the guided setup make these before an install.
    for volume in project["services"].as_object().unwrap().values().flat_map(|service| service["volumes"].as_array().into_iter().flatten()) {
        let source = Path::new(volume["source"].as_str().unwrap());
        if volume["type"] != "bind" || source.exists() {
            continue;
        }
        assert!(source.starts_with(real.directory.as_path()), "{source:?}");
        if source.extension().is_some() {
            fs::create_dir_all(source.parent().unwrap()).unwrap();
            fs::write(source, "").unwrap();
        } else {
            fs::create_dir_all(source).unwrap();
        }
    }
    fs::create_dir(fixture.path("data/plugins-state/receipt")).unwrap();
    for (name, text) in [
        ("auth-config/auth.json", r#"{"data_directory": "/instance/state"}"#),
        ("app-config/app.json", "{}"),
        ("plugins-config/plugins.json", KEYS),
        ("auth-state/users.db", "users"),
        ("plugins-state/receipt/module.lm1", "receipt"),
        ("plugins-vault-key/plugin-vault.key", "vault key"),
    ] {
        fixture.write(&format!("data/{name}"), text);
    }
    (fixture, project)
}

#[test]
fn guarded_guided_setup_prepares_installs_and_updates_with_signed_guard_images() {
    let (fixture, _) = guarded_fixture();
    assert_eq!(fixture.stack.prepare_setup(&fixture.release(1), "release-1", &mut Images(true)), Ok(()));
    assert_eq!(fixture.install(1), Ok(()));
    assert_eq!(fixture.update(2), Ok(Updated::Succeeded));
    fixture.assert_in_service(2);
}

#[test]
fn guided_update_rolls_back_when_detached_start_succeeds_but_either_device_exits() {
    let (fixture, _) = guarded_fixture();
    assert_eq!(fixture.install(1), Ok(()));
    for (revision, device) in [(2, "edge"), (3, "share-edge")] {
        fixture.write("fake.device-failure", &format!("{} {device}", app(revision)));
        fixture.write("fake.up-images", "");
        assert_eq!(fixture.update(revision), Ok(Updated::RolledBack), "{device}");
        assert_eq!(fixture.read("fake.up-images"), format!("{}\n{}\n", app(revision), app(1)));
        fixture.assert_in_service(1);
    }
}

#[test]
fn guarded_rollback_with_an_incompatible_runtime_keeps_the_recovery_copy() {
    for role in ["APP", "AUTH"] {
        let (fixture, _) = guarded_fixture();
        assert_eq!(fixture.install(1), Ok(()));
        let environment = fixture.read(".env");
        let image = environment.lines().find_map(|line| line.strip_prefix(&format!("LINCHPIN_RELEASE_{role}_IMAGE="))).unwrap();
        fixture.write("fake.guard-unaware", &format!("{image}\n"));
        fixture.make_bad(2);
        assert_eq!(fixture.update(2), Ok(Updated::ManualRecovery), "{role}");
        assert!(fixture.path(".release/rollback/restored-release.json").exists());
        assert_eq!(fixture.read(".release/rollback/data/auth/users.db"), "users");
        assert_eq!(fixture.stack.start_installed(), Err(Error::Interrupted));
    }
}

#[test]
fn a_guarded_release_refuses_an_unguarded_bundle_and_legacy_update_before_mutation() {
    let (fresh, guarded) = guarded_fixture();
    let (legacy, old_project) = guided_fixture();
    fresh.write("fake.project.json", &old_project);
    let environment = fresh.read(".env");
    assert_eq!(fresh.stack.prepare_setup(&fresh.release(1), "release-1", &mut Images(true)), Err(Error::GuardRequired));
    assert_eq!(fresh.read(".env"), environment);
    assert_eq!(fresh.install(1), Err(Error::GuardRequired));
    assert!(!fresh.path(".release").exists());
    assert!(!fresh.path("fake.running").exists());

    assert_eq!(legacy.install(1), Ok(()));
    let environment = legacy.read(".env");
    legacy.write("fake.log", "");
    legacy.write("fake.guarded", "");
    legacy.write("fake.project.json", &guarded.to_string());
    assert_eq!(legacy.update(2), Err(Error::GuardRequired));
    assert_eq!(legacy.read(".env"), environment);
    assert!(legacy.read("fake.log").is_empty());
    assert!(legacy.path("fake.running").exists());
}

#[test]
fn guarded_desktop_refuses_missing_binds_and_dependencies_before_stopping() {
    let (fixture, project) = guarded_fixture();
    assert_eq!(fixture.install(1), Ok(()));
    for (name, reason) in [
        ("app", "a desktop service does not wait for and read the shared recovery guard"),
        ("auth", "a desktop service does not wait for and read the shared recovery guard"),
        ("backup", "backup and restore must use the shared recovery guard without starting staff services"),
        ("restore", "backup and restore must use the shared recovery guard without starting staff services"),
    ] {
        for field in ["volumes", "depends_on"] {
            let mut changed = project.clone();
            changed["services"][name].as_object_mut().unwrap().remove(field);
            fixture.write("fake.project.json", &changed.to_string());
            fixture.write("fake.log", "");
            assert_eq!(fixture.update(2), Err(Error::Stack(reason)), "{name} {field}");
            assert!(!fixture.read("fake.log").contains("stop"), "{name} {field}");
        }
    }
}

#[test]
fn guarded_rollback_interruption_blocks_restart_and_recovers_from_the_same_copy() {
    for step in ["mark", "delete", "copy", "verify", "sync", "clear"] {
        let (fixture, _) = guarded_fixture();
        assert_eq!(fixture.install(1), Ok(()));
        fixture.make_bad(2);
        fixture.write("fake.guard-interrupt", step);
        assert_eq!(fixture.update(2), Ok(Updated::ManualRecovery), "{step}");
        assert!(fixture.copy_exists() || fixture.path(".release/rollback/restored-release.json").exists(), "{step}");
        assert!(fixture.read("data/restore-guard/.restore-incomplete").starts_with("linchpin-stack-rollback "), "{step}");
        assert_eq!(fixture.read(".release/rollback/data/auth/users.db"), "users", "{step}");
        assert_eq!(fixture.stack.start_installed(), Err(Error::Interrupted));
        let direct = Command::new(&fixture.stack.docker).current_dir(fixture.folder.path()).args(["compose", "up", "--detach"]).status().unwrap();
        assert!(!direct.success(), "{step}");
        fixture.write("fake.guard-interrupt", "");
        assert_eq!(fixture.stack.recover(), Ok(Recovered::Installed), "{step}");
        fixture.assert_in_service(1);
        assert_eq!(fixture.read("data/auth-state/users.db"), "users", "{step}");
        assert!(!fixture.path("data/restore-guard/.restore-incomplete").exists(), "{step}");
        assert!(!fixture.copy_exists(), "{step}");
    }
}

#[test]
fn rollback_clear_refuses_foreign_markers() {
    let (fixture, _) = guarded_fixture();
    assert_eq!(fixture.install(1), Ok(()));
    fixture.make_bad(2);
    fixture.write("fake.guard-interrupt", "clear");
    assert_eq!(fixture.update(2), Ok(Updated::ManualRecovery));
    fixture.write("fake.guard-interrupt", "");
    let marker = "data/restore-guard/.restore-incomplete";
    let owned = fixture.read(marker);
    fixture.write(marker, "archive-restore\n");
    assert_eq!(fixture.stack.recover(), Err(Error::Interrupted));
    assert_eq!(fixture.read(marker), "archive-restore\n");
    fixture.write(marker, &owned);
    let legacy = "data/setup-data/.restore-incomplete";
    fixture.write(legacy, "");
    assert_eq!(fixture.stack.recover(), Err(Error::Interrupted));
    assert_eq!(fixture.read(marker), owned);
    assert!(fixture.path(legacy).exists());
    fs::remove_file(fixture.path(legacy)).unwrap();
    assert_eq!(fixture.stack.recover(), Ok(Recovered::Installed));
}

#[test]
fn recovery_does_not_replay_a_copy_after_marker_removal() {
    let (fixture, _) = guarded_fixture();
    assert_eq!(fixture.install(1), Ok(()));
    fixture.make_bad(2);
    fixture.write("fake.guard-interrupt", "after-clear");
    assert_eq!(fixture.update(2), Ok(Updated::ManualRecovery));
    assert!(!fixture.path("data/restore-guard/.restore-incomplete").exists());
    assert!(fixture.path(".release/rollback/restored-release.json").exists());
    let direct = Command::new(&fixture.stack.docker).current_dir(fixture.folder.path()).args(["compose", "up", "--detach"]).status().unwrap();
    assert!(direct.success());
    fixture.write("data/auth-state/users.db", "new write");
    assert_eq!(fixture.stack.recover(), Ok(Recovered::Installed));
    assert_eq!(fixture.read("data/auth-state/users.db"), "new write");
}

#[test]
fn guarded_guided_update_refuses_unchecked_commands_and_images_before_stopping() {
    let (fixture, project) = guarded_fixture();
    assert_eq!(fixture.install(1), Ok(()));
    let permissions = "the restore guard does not have the restricted permissions of the guided setup";
    for (path, value, reason) in [
        ("/services/guard-init/image", serde_json::json!("@AUTH@"), "a Linchpin service does not use the signed image"),
        ("/services/init/image", serde_json::json!("@AUTH@"), "a Linchpin service does not use the signed image"),
        ("/services/app/image", serde_json::json!("@AUTH@"), "a Linchpin service does not use the signed image"),
        ("/services/auth/image", serde_json::json!("@APP@"), "a Linchpin service does not use the signed image"),
        ("/services/admin-link/image", serde_json::json!("@APP@"), "a Linchpin service does not use the signed image"),
        ("/services/admin-link/command/1", serde_json::json!("serve"), "the admin link does not have the command of the guided setup"),
        (
            "/services/guard-init/command",
            serde_json::json!([GUARD_COMMAND, "extra"]),
            "the restore guard does not have the command of the guided setup",
        ),
        ("/services/guard-init/cap_add", serde_json::json!(["DAC_OVERRIDE", "FOWNER"]), permissions),
        ("/services/guard-init/cap_drop", serde_json::json!([]), permissions),
        ("/services/guard-init/network_mode", serde_json::json!("host"), permissions),
        ("/services/guard-init/read_only", serde_json::json!(false), permissions),
        ("/services/guard-init/volumes/1/read_only", serde_json::json!(false), permissions),
        ("/services/guard-init/volumes/1/source", serde_json::json!("@STACK@/auth-state"), permissions),
        ("/services/app/entrypoint/2", serde_json::json!("exec \"$@\""), "a Linchpin service does not use the restore guard of the guided setup"),
        (
            "/services/auth/entrypoint/2",
            serde_json::json!(RESTORE_GUARD.replace("--recovery-guard /instance/restore-guard", "--recovery-guard /tmp/guard")),
            "a Linchpin service does not use the restore guard of the guided setup",
        ),
        (
            "/services/admin-link/entrypoint/2",
            serde_json::json!(
                RESTORE_GUARD.replace("--recovery-guard /instance/restore-guard \"$@\"", "\"$@\" --recovery-guard /instance/restore-guard")
            ),
            "a Linchpin service does not use the restore guard of the guided setup",
        ),
        ("/services/init/command/1", serde_json::json!("/tmp/other.py"), "the installer does not have the command of the guided setup"),
        ("/services/auth/command/0", serde_json::json!("/bin/true"), "the auth service configuration cannot be read"),
        ("/services/app/command/0", serde_json::json!("/bin/true"), "the app service configuration cannot be read"),
        ("/services/share/command/2", serde_json::json!("exec /bin/true"), "the share service does not have the start command of the guided setup"),
        ("/services/plugins/command/0", serde_json::json!("/bin/true"), "the plugin service configuration cannot be read"),
    ] {
        let mut changed = project.clone();
        *changed.pointer_mut(path).unwrap() = value;
        fixture.write("fake.project.json", &changed.to_string());
        fixture.write("fake.log", "");
        assert_eq!(fixture.update(2), Err(Error::Stack(reason)), "{path}");
        assert!(!fixture.read("fake.log").contains("stop"), "{path}");
    }
    fixture.write("fake.project.json", &project.to_string());
    fixture.assert_in_service(1);
}

#[test]
fn the_guided_setup_gets_no_other_rights_images_or_volumes() {
    let (fixture, project) = guided_fixture();
    let rights = "a service has rights that the tool does not support";
    let image = "a Linchpin service does not use the signed image";
    let known = "services can use only folders, tmpfs and Docker volumes in memory";
    let memory = r#""device": "tmpfs", "o": "size=1m,mode=0755", "type": "tmpfs""#;
    for (from, to, reason) in [
        (r#""SETUID""#, r#""SYS_ADMIN""#, rights),
        (r#""hostname": "test""#, r#""cap_add": ["CHOWN"]"#, rights),
        ("@BACKUP@", "@AUTH@", image),
        ("@INIT@", "@APP@", image),
        (memory, r#""device": "/x", "o": "bind", "type": "none""#, known),
        ("linchpin-plugins-service", "other", "the plugin service configuration cannot be read"),
        ("linchpin-draft-service", "other", "the Draft service configuration cannot be read"),
    ] {
        assert!(project.contains(from), "{from}");
        fixture.write("fake.project.json", &project.replace(from, to));
        assert_eq!(fixture.install(1), Err(Error::Stack(reason)), "{from}");
    }
    fixture.write("fake.project.json", &project);
    // Compose would use this older volume and ignore the options in the stack files.
    fixture.write("fake.volume-name", "test-stack_staff-socket");
    fixture.write("fake.volume", r#"[{"Driver": "local", "Options": null}]"#);
    assert_eq!(fixture.install(1), Err(Error::Stack("a Docker volume of the stack is not in memory")));
    fixture.write("fake.volume", &format!(r#"[{{"Driver": "local", "Options": {{{memory}}}}}]"#));
    assert_eq!(fixture.install(1), Ok(()));
}

#[test]
fn a_start_gives_the_signed_images_to_compose_directly() {
    let fixture = Fixture::installed();
    fixture.write("fake.up-images", "");
    assert_eq!(fixture.update(2), Ok(Updated::Succeeded));
    fixture.make_bad(3);
    assert_eq!(fixture.update(3), Ok(Updated::RolledBack));
    assert_eq!(fixture.stack.start_installed(), Ok(()));
    assert_eq!(fixture.stack.recover(), Ok(Recovered::Installed));
    assert_eq!(fixture.read("fake.up-images"), [2, 3, 2, 2, 2].map(|revision| app(revision) + "\n").concat());
}

#[test]
fn each_compose_command_gets_the_images_of_its_release() {
    let fixture = Fixture::with_backup();
    assert_eq!(fixture.install(1), Ok(()));
    assert_eq!(fixture.update(2), Ok(Updated::Succeeded));
    fixture.make_bad(3);
    fixture.write("fake.variables", "");
    assert_eq!(fixture.update(3), Ok(Updated::RolledBack));
    let calls = fixture.read("fake.variables");
    let stops: Vec<_> = calls.lines().filter(|line| line.starts_with("stop ")).collect();
    assert_eq!(stops, vec![format!("stop {}", app(2)); 2]);
    assert!(calls.contains(&format!("180 {}", app(3))));

    fixture.write("fake.variables", "");
    assert!(fixture.stack.check().is_ok());
    assert_eq!(fixture.stack.stop(), Ok(()));
    assert_eq!(fixture.stack.start_installed(), Ok(()));
    assert_eq!(fixture.stack.recover(), Ok(Recovered::Installed));
    let calls = fixture.read("fake.variables");
    assert!(calls.contains("--services ") && calls.contains("json ") && calls.contains("stop ") && calls.contains("180 "));
    assert!(calls.lines().all(|line| line.ends_with(&app(2))), "{calls}");
}

#[test]
fn a_project_that_changes_with_the_release_is_refused() {
    let line = "COMPOSE_PROJECT_NAME=${LINCHPIN_RELEASE_APP_IMAGE:+release-stack}\n";
    let refused = || Error::Stack("a line in .env uses a LINCHPIN_RELEASE_ variable");
    let fixture = Fixture::new();
    fixture.write(".env", line);
    assert_eq!(fixture.install(1), Err(refused()));
    assert_eq!(fixture.read(".env"), line);

    let fixture = Fixture::installed();
    let environment = fixture.read(".env");
    fixture.write(".env", &format!("{line}{environment}"));
    assert_eq!(fixture.update(2), Err(refused()));
    assert_eq!(fixture.stack.start_installed(), Err(refused()));
    // The tool must not accept these lines and then delete them.
    for line in [
        "LINCHPIN_RELEASE_STATE_DIR=/srv/live",
        " LINCHPIN_RELEASE_APP_IMAGE=old",
        "export LINCHPIN_RELEASE_APP_IMAGE=old",
        "LINCHPIN_RELEASE_OTHER_IMAGE=old",
        "LINCHPIN_RELEASE_APP_IMAGE=\"old",
        "LINCHPIN_RELEASE_APP_IMAGE=${OTHER}",
    ] {
        let changed = format!("{environment}{line}\n");
        fixture.write(".env", &changed);
        assert_eq!(fixture.update(2), Err(refused()), "{line}");
        assert_eq!(fixture.read(".env"), changed);
    }
    fixture.write(".env", &environment);

    let project = fixture.read("fake.project.json");
    let extra = format!(r#""for-{}": {{"image": "extra@DIGEST@"}}, "init": {{"#, "@APP@");
    // Both data folders exist, and each release alone passes all other checks.
    for revision in [1, 2] {
        fs::create_dir_all(fixture.path(&format!("state-{}", app(revision)))).unwrap();
    }
    let changes = [
        (r#""name": "test-stack""#, r#""name": "stack-@APP@""#),
        (r#""init": {"#, extra.as_str()),
        ("@STACK@/auth-state", "@STACK@/state-@APP@"),
        (r#""restart": "unless-stopped""#, r#""restart": "unless-stopped", "environment": {"RELEASE": "@APP@"}"#),
    ];
    for (from, to) in changes {
        fixture.write("fake.project.json", &project.replace(from, to));
        assert_eq!(fixture.update(2), Err(Error::Stack("it changes more than the Linchpin images with the release")));
    }
    assert!(!fixture.read("fake.log").contains("stop"));
    fixture.write("fake.project.json", &project);
    assert_eq!(fixture.update(2), Ok(Updated::Succeeded));
}

#[test]
fn an_image_line_in_a_value_of_more_than_one_line_is_not_deleted() {
    let open = Error::Stack("a quoted value in .env does not end on its line");
    let image = "LINCHPIN_RELEASE_AUTH_IMAGE=old";
    for text in [
        format!("STATE='/srv/before\n{image}\nafter'\n"),
        format!("STATE: \"/srv\n{image}\n\"\n"),
        format!("export STATE = 'a\n{image}\n'\n"),
        format!("STATE='a\\'\n{image}\n'\n"),
        format!("STATE=\"a\\\\\\\"\n{image}\n\"\n"),
        format!("ONE='a' STATE='\n{image}\n'\n"),
    ] {
        let fixture = Fixture::new();
        fixture.write(".env", &text);
        assert_eq!(fixture.install(1).as_ref(), Err(&open), "{text}");
        assert_eq!(fixture.stack.unpin().as_ref(), Err(&open), "{text}");
        assert_eq!(fixture.read(".env"), text);
        assert!(!fixture.read("fake.log").contains("stop"));
    }

    let fixture = Fixture::new();
    let kept = "# it's: 'a comment\nONE='a # b' # it's\nTWO=\"a\\\"b\"\nFOLDER=\"C:\\\\\"\nTHREE=it's\nFOUR=\nFIVE=''\nSIX\n";
    fixture.write(".env", &format!("{kept}{image}\n"));
    assert_eq!(fixture.install(1), Ok(()));
    assert!(fixture.read(".env").starts_with(&format!("{kept}LINCHPIN_RELEASE_APP_IMAGE=")));
}

#[test]
fn a_start_never_uses_image_lines_that_were_changed() {
    let fixture = Fixture::installed();
    let changed = fixture.read(".env").replace(&app(1), "app:unsigned");
    for recover in [false, true] {
        assert_eq!(fixture.stack.stop(), Ok(()));
        fixture.write(".env", &changed);
        if recover {
            assert_eq!(fixture.stack.recover(), Ok(Recovered::Installed))
        } else {
            assert_eq!(fixture.stack.start_installed(), Ok(()))
        }
        fixture.assert_in_service(1);
        assert!(!fixture.read("auth-state/started").contains("unsigned"));
    }
}

/// Make the records that a power loss leaves after the copy, and change the data as a new release does.
fn interrupt_after_copy(fixture: &Fixture, copied: u64) {
    for name in ["auth", "plugins/receipt", "draft"] {
        fs::create_dir_all(fixture.path(".release/rollback/data").join(name)).unwrap();
    }
    fixture.write(".release/rollback/data/auth/users.db", "users");
    fixture.write(".release/rollback/data/plugins/receipt/module.lm1", "receipt");
    fixture.write(".release/rollback/data/draft/key", "draft key");
    fs::write(fixture.path(".release/rollback/copied-release.json"), synthetic_v4_release(copied, &format!("release-{copied}"))).unwrap();
    let folders = ["auth", "plugins", "draft"]
        .map(|name| (name.to_owned(), fixture.path(&format!("{name}-state")).canonicalize().unwrap().to_str().unwrap().to_owned()));
    let from = Data { project: "test-stack".to_owned(), folders: folders.to_vec() };
    fs::write(fixture.path(".release/rollback/copied-from.json"), serde_json::to_vec(&from).unwrap()).unwrap();
    fixture.write("auth-state/users.db", "changed");
}

#[test]
fn recover_refuses_a_stack_that_no_longer_uses_the_copied_folders() {
    for first_install in [false, true] {
        let fixture = Fixture::installed();
        interrupt_after_copy(&fixture, 1);
        fixture.write(".release/cutover-journal.lock", "");
        if first_install {
            fs::remove_file(fixture.path(".release/installed-release.json")).unwrap();
        }
        fs::create_dir(fixture.path("other")).unwrap();
        fixture.write("other/file", "other data");
        let project = fixture.read("fake.project.json");
        for (from, to) in [("@STACK@/auth-state", "@STACK@/other"), ("\"test-stack\"", "\"renamed\"")] {
            fixture.write("fake.project.json", &project.replace(from, to));
            assert_eq!(fixture.stack.recover(), Err(Error::Stack("its name or data folders are not the same as when the copy was made")));
        }
        assert_eq!(fixture.read("other/file"), "other data");
        assert!(!fixture.read("fake.log").contains("stop"));
        fixture.write("fake.project.json", &project);
        assert!(fixture.stack.recover().is_ok());
        assert_eq!(fixture.read("auth-state/users.db"), "users");
    }
}

#[test]
fn recover_uses_the_release_of_the_copy_and_not_the_new_one() {
    let fixture = Fixture::installed();
    assert_eq!(fixture.update(2), Ok(Updated::Succeeded));
    // The power loss came after the record of release 2 and before the end of the update.
    interrupt_after_copy(&fixture, 1);
    fixture.write(".release/cutover-journal.lock", "");
    assert_eq!(fixture.stack.recover(), Ok(Recovered::Installed));
    fixture.assert_in_service(1);
    assert_eq!(fixture.read("auth-state/users.db"), "users");
    assert_eq!(fixture.update(2), Ok(Updated::Succeeded));
}

#[test]
fn recover_never_uses_an_old_copy_after_a_completed_update() {
    let fixture = Fixture::installed();
    assert_eq!(fixture.update(2), Ok(Updated::Succeeded));
    interrupt_after_copy(&fixture, 1);
    assert_eq!(fixture.stack.recover(), Ok(Recovered::Installed));
    fixture.assert_in_service(2);
    assert_eq!(fixture.read("auth-state/users.db"), "changed");
}

#[test]
fn a_journal_that_cannot_start_does_not_make_the_copy_replace_newer_data() {
    let fixture = Fixture::installed();
    // The journal cannot write its record, but its marker stays.
    fs::create_dir(fixture.path(".release/cutover-journal.json")).unwrap();
    assert_eq!(fixture.update(2), Err(Error::Interrupted));
    fs::remove_dir(fixture.path(".release/cutover-journal.json")).unwrap();
    fixture.write(".release/cutover-journal.lock", "");
    fixture.write("auth-state/users.db", "newer");
    assert_eq!(fixture.stack.recover(), Ok(Recovered::Installed));
    assert_eq!(fixture.read("auth-state/users.db"), "newer");
    assert_eq!(fixture.update(2), Ok(Updated::Succeeded));
}

#[test]
fn recover_removes_the_containers_that_an_interrupted_compose_left() {
    let fixture = Fixture::installed();
    fixture.make_bad(2);
    fixture.write("fake.fail", "copy restore\n");
    assert_eq!(fixture.update(2), Ok(Updated::ManualRecovery));
    fixture.write("fake.fail", "");
    // The data must be restored, and then the data did not change.
    for copied in [true, false] {
        assert_eq!(fixture.copy_exists(), copied);
        fixture.write("fake.leftover", "");
        assert_eq!(fixture.stack.recover(), Ok(Recovered::Installed));
        fixture.assert_in_service(1);
    }
}

#[test]
fn recover_after_a_power_loss_during_the_first_installation() {
    let fixture = Fixture::new();
    fixture.stack.lock().unwrap();
    fs::create_dir(fixture.path(".release/rollback")).unwrap();
    interrupt_after_copy(&fixture, 1);
    assert_eq!(fixture.install(1), Err(Error::Interrupted));
    assert_eq!(fixture.stack.recover(), Ok(Recovered::NotInstalled));
    assert_eq!(fixture.read("auth-state/users.db"), "users");
    assert!(!fixture.copy_exists() && !fixture.read(".env").contains("LINCHPIN_RELEASE_"));
    assert_eq!(fixture.install(1), Ok(()));
}

#[test]
fn a_failed_first_installation_has_no_record_before_its_data_is_restored() {
    let fixture = Fixture::new();
    fixture.make_bad(1);
    fixture.write("fake.fail", "copy restore\n");
    assert_eq!(fixture.install(1), Err(Error::Interrupted));
    assert!(fixture.stack.installed().unwrap().is_none() && fixture.copy_exists());
    fixture.write("fake.fail", "");
    // The same, with a record that was written before the failure was found.
    fs::copy(fixture.path("release.json"), fixture.path(".release/installed-release.json")).unwrap();
    let project = fixture.stack.project(&fixture.stack.installed().unwrap().unwrap()).unwrap();
    fixture.write("fake.fail", "--profile * stop\n");
    let release = fixture.stack.installed().unwrap().unwrap();
    assert_eq!(fixture.stack.undo_install(&release, &project.data().unwrap()), Err(Error::Interrupted));
    fixture.write("fake.fail", "");
    assert_eq!(fixture.stack.recover(), Ok(Recovered::NotInstalled));
    assert_eq!(fixture.read("auth-state/users.db"), "users");
}

#[test]
fn a_command_that_does_not_end_keeps_the_lock_and_stops_all_later_steps() {
    let fixture = Fixture::installed();
    let lock = fixture.stack.lock().unwrap();
    let release = fixture.stack.installed().unwrap().unwrap();
    fixture.stack.stuck.set(true);
    assert!(fixture.stack.stop_services(&release).is_err());
    drop(lock);
    let other = Stack::with(fixture.folder.path(), &fixture.stack.docker, verify_synthetic, apps::tests::verify).unwrap();
    assert_eq!(other.stop(), Err(Error::Busy));
    assert!(!fixture.read("fake.log").contains("stop"));
}

#[test]
fn image_lines_cover_schema_5_roles_and_the_legacy_draft_line() {
    // Every schema-5 role is a managed image line, the schema-4 `draft` line is
    // still stripped on update, and an unknown role is never treated as one.
    for role in ["APP", "AUTH", "SHARE", "INIT", "BACKUP", "TAILSCALE", "PLUGINS", "CANLII", "DRAFT"] {
        assert!(is_image_line(&format!("LINCHPIN_RELEASE_{role}_IMAGE=ghcr.io/linchpin/app@sha256:{}", "a".repeat(64))), "{role}");
    }
    assert!(!is_image_line(
        "LINCHPIN_RELEASE_OTHER_IMAGE=ghcr.io/linchpin/app@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    ));
    assert!(!is_image_line("LINCHPIN_RELEASE_APP_IMAGE=\"quoted\""));
}
