//! Private firm plugin service. Takes only Auth-delegated staff and management requests.
#![forbid(unsafe_code)]

mod http;
pub mod receipt;
pub mod runtime;
mod store;
mod vault;

pub use http::routes;
use vault::FileKeyVault;
pub use vault::KeyMount;

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use linchpin_auth_client::{
    admission::{Phase, PluginOperation},
    entitlement::ModuleId,
};
use linchpin_plugin_contract::{
    Effect, Manifest, ManifestError,
    app::{AppManifest, AppPlugin, check_app_approval},
    approval::check_approval,
    manifest::App,
    sha256_hex,
    wire::{Response, incomplete_outcome, parse_request, parse_response},
};
use receipt::ReceiptState;
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};
use store::{ActiveInstall, Confirmation, Store};

const LEGALX: &str = "firm.legalx";
const LEGALX_URL: &str = "https://plugins.linchpinpractice.com/legalx/v2/action";
// Only the reviewed four read operations may use the firm's credential.
const LEGALX_DIGEST: &str = "4fc91c7e0239729f910cfc6c94c2b2d8a948484ac9c9985944caafb445a66312";

fn valid_firm_key(key: &str) -> bool {
    key.strip_prefix("lxf_").is_some_and(|s| s.len() == 43 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')))
}

pub const WIRE_LIMIT: usize = 64 * 1024;
pub const ASSISTANT_PACKAGE: &str = "linchpin.assistant";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Failure {
    Invalid,
    Denied,
    NotFound,
    NotReady,
    Inactive,
    NotActivated,
    Rejected,
    /// The caller showed another version or destination than the current one.
    Changed,
    Unavailable,
    OutcomeUnknown,
    SetupRequired,
    AppPluginNotAllowed,
}

pub type Outcome<T> = Result<T, Failure>;

impl From<rusqlite::Error> for Failure {
    fn from(_: rusqlite::Error) -> Self {
        Self::Unavailable
    }
}

/// Trusted app-plugin public keys, compiled in. The operator key was created
/// 2026-12-23; no signed manifest exists yet, so each app stays unavailable
/// until its manifest ships and verifies against it.
pub const APP_PLUGIN_KEYS: &[(&str, [u8; 32])] = &[(
    "app-plugin-20261223-f1f677a0",
    [
        0x3b, 0x70, 0xb3, 0x89, 0x91, 0x0b, 0xcf, 0xed, 0x14, 0x65, 0x03, 0x17, 0x36, 0x25, 0xfe, 0xed, 0x64, 0xe4, 0x2f, 0xd2, 0xb9, 0x20, 0xb7,
        0x22, 0x36, 0xb0, 0xc4, 0x49, 0xe9, 0x08, 0xad, 0x86,
    ],
)];

pub trait Boundary: Send + Sync + 'static {
    fn authenticate(&self, bearer: &str, operation: PluginOperation, phase: Phase) -> Outcome<String>;
    fn require_active_module(&self, module: ModuleId) -> Outcome<()>;
    fn install_receipt(&self, module: ModuleId, receipt: &str) -> Outcome<()>;
    fn destination(&self, package: &str) -> Option<&str>;
    fn healthy(&self, package: &str) -> Outcome<()>;
    fn post(&self, package: &str, raw: &[u8]) -> Outcome<(u16, Vec<u8>)>;
    fn post_legalx(&self, _key: &linchpin_auth_client::Secret, _raw: &[u8]) -> Outcome<(u16, Vec<u8>)> {
        Err(Failure::NotReady)
    }
    /// True only when the installer supplies Draft. Legacy releases ship a manifest.
    fn packaged_draft(&self) -> bool {
        false
    }
    /// What this server has for an app plugin. `None`: it is not configured.
    fn app(&self, _app: AppPlugin) -> Option<AppState> {
        None
    }
}

/// An app plugin that is configured on this server.
#[derive(Clone)]
pub struct AppState {
    /// The manifest and its signature, as they are now. `None`: the server does not have the package.
    pub shipped: Option<(Vec<u8>, [u8; 64])>,
    /// False when a file or credential is missing or used twice.
    pub available: bool,
    pub receipt: ReceiptState,
    /// When the verified receipt expires, or expired.
    pub expires_at: Option<i64>,
    /// The credential of the app's own service.
    pub credential: Option<[u8; 32]>,
}

pub struct Service {
    store: Store,
    boundary: Box<dyn Boundary>,
    vault: FileKeyVault,
    key_lock: std::sync::Mutex<()>,
    app_keys: Vec<[u8; 32]>,
    /// The digest of each app manifest that the store has. An installation adds a manifest while this service runs.
    recorded: std::sync::Mutex<BTreeMap<&'static str, String>>,
}

impl Service {
    pub fn open(database: &Path, boundary: impl Boundary) -> Outcome<Self> {
        Self::open_with_app_keys(database, boundary, APP_PLUGIN_KEYS.iter().map(|(_, k)| *k).collect())
    }

    pub fn open_with_app_keys(database: &Path, boundary: impl Boundary, app_keys: Vec<[u8; 32]>) -> Outcome<Self> {
        Self::open_inner(database, boundary, &[], None, app_keys)
    }

    pub fn open_with_mount(database: &Path, boundary: impl Boundary, mount: &Path) -> Outcome<Self> {
        Self::open_with_folders(database, boundary, &[KeyMount::canlii(mount)], None)
    }

    /// `key_file` is the vault key. Without it, the key is beside the database.
    pub fn open_with_folders(database: &Path, boundary: impl Boundary, mounts: &[KeyMount], key_file: Option<&Path>) -> Outcome<Self> {
        Self::open_inner(database, boundary, mounts, key_file, APP_PLUGIN_KEYS.iter().map(|(_, k)| *k).collect())
    }

    fn open_vault(database: &Path, mounts: &[KeyMount], key_file: Option<&Path>) -> Outcome<FileKeyVault> {
        let root = vault::root_for(database)?;
        let key_file = key_file.map_or_else(|| vault::default_key_file(database), Path::to_path_buf);
        let real = |folder: &Path| {
            vault::create_dir(folder)?;
            std::fs::canonicalize(folder).map_err(|_| Failure::Unavailable)
        };
        let (root, database_folder, key_folder) = (real(&root)?, real(vault::parent_of(database))?, real(vault::parent_of(&key_file))?);
        let mounts = mounts.iter().map(|mount| Ok(KeyMount { folder: real(&mount.folder)?, ..mount.clone() })).collect::<Outcome<Vec<KeyMount>>>()?;
        // A copy of the vault must not hold its key.
        if key_folder.starts_with(&root) {
            return Err(Failure::Invalid);
        }
        for (index, mount) in mounts.iter().enumerate() {
            let folder = &mount.folder;
            // The mounted folder must not expose the vault, its key or the database.
            let exposes = folder.starts_with(&root) || [&root, &database_folder, &key_folder].iter().any(|private| private.starts_with(folder));
            // One plugin must not see the key of another plugin.
            let shared = mounts[..index]
                .iter()
                .any(|other| other.package == mount.package || other.folder.starts_with(folder) || folder.starts_with(&other.folder));
            if exposes || shared {
                return Err(Failure::Invalid);
            }
        }
        FileKeyVault::open(root, mounts, &key_file)
    }

    fn open_inner(database: &Path, boundary: impl Boundary, mounts: &[KeyMount], key_file: Option<&Path>, app_keys: Vec<[u8; 32]>) -> Outcome<Self> {
        let vault = Self::open_vault(database, mounts, key_file)?;
        let store = Store::open(database)?;
        vault.cleanup_tmp()?;
        // A power loss can restore a deleted file; the install state decides.
        for package in store.removed_packages()? {
            vault.delete_package(&package)?;
        }
        vault.check_records()?;
        for package in vault.mounted_packages() {
            if store.installed(package)? && !store.key_changing(package, vault::MOUNT_SECRET)? {
                vault.project_existing(package)?;
            } else {
                vault.unproject(package)?;
            }
        }
        let service =
            Self { store, boundary: Box::new(boundary), vault, key_lock: std::sync::Mutex::new(()), app_keys, recorded: std::sync::Mutex::default() };
        for app in AppPlugin::ALL {
            if service.verified_app_manifest(app).is_none() && service.boundary.app(app).is_some_and(|state| state.shipped.is_some()) {
                eprintln!("{} unavailable: no trusted key verifies the manifest", app.name());
            }
        }
        Ok(service)
    }

    fn is_app(package: &str) -> bool {
        AppPlugin::from_package_id(package).is_some()
    }

    /// The licence module of each signed app.
    pub(crate) fn app_module(app: AppPlugin) -> ModuleId {
        match app {
            AppPlugin::Draft => ModuleId::Draft,
            AppPlugin::Finance => ModuleId::Finance,
            AppPlugin::Assistant => ModuleId::Chat,
            AppPlugin::Time => ModuleId::Time,
        }
    }

    fn module_for(package: &str) -> ModuleId {
        AppPlugin::from_package_id(package).map_or(ModuleId::ExternalPlugins, Self::app_module)
    }

    fn verified_app_manifest(&self, app: AppPlugin) -> Option<(AppManifest, Vec<u8>, String)> {
        let (raw, signature) = self.boundary.app(app)?.shipped?;
        let manifest = self.app_keys.iter().find_map(|key| AppManifest::verify(&raw, &signature, key).ok())?;
        // The signed manifest of one app must not stand in for another.
        if manifest.app() != app {
            return None;
        }
        let digest = sha256_hex(&raw);
        self.record_manifest(app.package_id(), &digest, &raw);
        Some((manifest, raw, digest))
    }

    /// Record a manifest when it is new to this process.
    fn record_manifest(&self, package: &'static str, digest: &str, raw: &[u8]) {
        let Ok(mut recorded) = self.recorded.lock() else { return };
        if recorded.get(package).is_some_and(|known| known == digest) {
            return;
        }
        // An app has no keys. Deleting on every start retries a delete that failed before.
        match self.store.record_shipped(package, digest, raw).and_then(|()| self.vault.delete_package(package)) {
            Ok(()) => drop(recorded.insert(package, digest.to_owned())),
            Err(error) => eprintln!("record_shipped failed for {package}: {error:?}"),
        }
    }

    /// Finance is a separate download, and the download needs its licence. Thus the licence comes first.
    fn awaits_package(&self, app: AppPlugin) -> bool {
        (app != AppPlugin::Draft || self.boundary.packaged_draft())
            && self.boundary.app(app).is_some_and(|state| state.available && state.shipped.is_none())
    }

    /// An app is usable only when configured, available, and a trusted key
    /// verifies the shipped manifest.
    fn app_usable(&self, app: AppPlugin) -> bool {
        self.boundary.app(app).is_some_and(|state| state.available) && self.verified_app_manifest(app).is_some()
    }

    fn app_receipt(&self, app: AppPlugin) -> ReceiptState {
        self.boundary.app(app).map_or(ReceiptState::Missing, |state| state.receipt)
    }

    fn manage(&self, bearer: &str, active: bool) -> Outcome<String> {
        self.manage_module(bearer, active.then_some(ModuleId::ExternalPlugins))
    }

    fn manage_module(&self, bearer: &str, module: Option<ModuleId>) -> Outcome<String> {
        let actor = self.boundary.authenticate(bearer, PluginOperation::Manage, Phase::Effect)?;
        if let Some(module) = module {
            self.boundary.require_active_module(module)?;
        }
        Ok(actor)
    }

    fn inventory(&self, bearer: &str) -> Outcome<Value> {
        self.boundary.authenticate(bearer, PluginOperation::Inspect, Phase::Admission)?;
        let activation = match self.boundary.require_active_module(ModuleId::ExternalPlugins) {
            Ok(()) => "active",
            Err(Failure::NotActivated) => "not_activated",
            Err(Failure::Inactive) => "expired",
            Err(_) => "unavailable",
        };
        let apps: Vec<Value> = AppPlugin::ALL
            .into_iter()
            .filter_map(|app| {
                let state = self.boundary.app(app)?;
                let absent = self.awaits_package(app);
                let activation = match state.receipt {
                    _ if !absent && !self.app_usable(app) => "unavailable",
                    ReceiptState::Current => "active",
                    ReceiptState::Missing => "not_activated",
                    ReceiptState::Expired => "expired",
                    ReceiptState::Unverifiable => "unavailable",
                };
                let mut entry = json!({"package": app.package_id(), "activation": activation});
                if app == AppPlugin::Draft && self.boundary.packaged_draft() {
                    entry["separate"] = json!(true);
                }
                if absent {
                    entry["absent"] = json!(true);
                }
                Some(entry)
            })
            .collect();
        Ok(json!({"activation": activation, "packages": self.store.inventory()?, "apps": apps}))
    }

    fn package_detail(&self, bearer: &str, package: &str, digest: &str) -> Outcome<Value> {
        self.boundary.authenticate(bearer, PluginOperation::Inspect, Phase::Admission)?;
        if let Some(app) = AppPlugin::from_package_id(package) {
            let (manifest, raw, shipped) = self.verified_app_manifest(app).ok_or(Failure::NotReady)?;
            if digest != shipped {
                return Err(Failure::NotFound);
            }
            let state = match self.store.package_detail(package, digest) {
                Ok((_, state)) => state,
                Err(Failure::NotFound) => "uploaded".to_owned(),
                Err(error) => return Err(error),
            };
            let approval_current = match self.store.approval(package, digest) {
                Ok(approval) => check_app_approval(&manifest, &raw, &approval).is_ok(),
                Err(Failure::NotReady) => false,
                Err(error) => return Err(error),
            };
            let parsed: Value = serde_json::from_slice(&raw).map_err(|_| Failure::Unavailable)?;
            return Ok(json!({"package": package, "digest": digest, "manifest": parsed, "state": state,
                "destination": Value::Null, "approval_current": approval_current,
                "uninstall_pending": self.store.key_changing(package, "")?}));
        }
        let (raw, state) = self.store.package_detail(package, digest)?;
        let manifest: Value = serde_json::from_slice(&raw).map_err(|_| Failure::Unavailable)?;
        // An approval stays saved when the destination changes, but it no longer applies.
        let approval_current = match self.store.approval(package, digest) {
            Ok(approval) => self.approved(package, &raw, &approval).is_ok(),
            Err(Failure::NotReady) => false,
            Err(error) => return Err(error),
        };
        Ok(json!({
            "package": package, "digest": digest, "manifest": manifest, "state": state,
            "destination": self.boundary.destination(package), "approval_current": approval_current,
            // An empty key ID marks an uninstall that started and did not finish.
            "uninstall_pending": self.store.key_changing(package, "")?,
        }))
    }

    fn access_list(&self, bearer: &str, package: &str) -> Outcome<Value> {
        self.boundary.authenticate(bearer, PluginOperation::Inspect, Phase::Admission)?;
        let mut reply = json!({"package": package, "staff": self.store.access_list(package)?});
        if package == AppPlugin::Draft.package_id() {
            reply["publishers"] = json!(self.store.publishers(package)?);
        }
        Ok(reply)
    }

    fn audit_list(&self, bearer: &str) -> Outcome<Value> {
        self.boundary.authenticate(bearer, PluginOperation::Inspect, Phase::Admission)?;
        Ok(json!({"events": self.store.audit_list()?}))
    }

    /// Answers whether this administrator can install a receipt. The app asks before it spends a code.
    fn receipt_access(&self, bearer: &str) -> Outcome<()> {
        self.manage(bearer, false).map(|_| ())
    }

    fn app_receipt_access(&self, bearer: &str, app: AppPlugin) -> Outcome<()> {
        self.manage(bearer, false)?;
        if self.app_usable(app) || self.awaits_package(app) { Ok(()) } else { Err(Failure::Unavailable) }
    }

    /// The caller is the service of the app. It must first check the staff session with Auth.
    fn check_app_credential(&self, app: AppPlugin, credential: &[u8; 32]) -> Outcome<()> {
        let expected = self.boundary.app(app).and_then(|state| state.credential).ok_or(Failure::Unavailable)?;
        let mut diff = 0u8;
        for (a, b) in credential.iter().zip(expected.iter()) {
            diff |= a ^ b;
        }
        if diff != 0 {
            let _ = self.store.audit("unattributed", app.package_id(), None, "access_refused");
            return Err(Failure::Denied);
        }
        Ok(())
    }

    /// The epoch of the installed app, if it is the shipped version and has the approval of the firm.
    fn open_app(&self, app: AppPlugin) -> Outcome<Option<i64>> {
        let package = app.package_id();
        if self.store.changing(package)? {
            return Ok(None);
        }
        let Some((manifest, raw, shipped)) = self.verified_app_manifest(app) else { return Ok(None) };
        let install = match self.store.active(package) {
            Ok(install) if install.digest == shipped => install,
            Ok(_) | Err(Failure::NotReady) => return Ok(None),
            Err(error) => return Err(error),
        };
        match self.store.approval(package, &install.digest) {
            Ok(approval) if check_app_approval(&manifest, &raw, &approval).is_ok() => Ok(Some(install.epoch)),
            Ok(_) | Err(Failure::NotReady) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Whether this person can open the app, and the state of its licence.
    /// `access` is computed from install, shipped digest, approval and grant,
    /// independently of `licence`, which the service of the app limits by.
    pub fn app_access(&self, app: AppPlugin, credential: &[u8; 32], staff: &str, template_support: bool) -> Outcome<Value> {
        self.check_app_credential(app, credential)?;
        let access = match self.open_app(app)? {
            None => false,
            Some(epoch) => match self.store.check_access(app.package_id(), staff, epoch) {
                Ok(()) => true,
                Err(Failure::Denied) => false,
                Err(error) => return Err(error),
            },
        };
        let state = self.boundary.app(app).ok_or(Failure::Unavailable)?;
        let licence = match state.receipt {
            ReceiptState::Current => "active",
            ReceiptState::Expired => "expired",
            // Draft does not know this value, and treats both in the same way.
            ReceiptState::Missing if app != AppPlugin::Draft => "missing",
            ReceiptState::Missing | ReceiptState::Unverifiable => "unverifiable",
        };
        let mut reply = json!({"access": access, "licence": licence});
        if app != AppPlugin::Draft {
            // The receipt is valid before `expires_at`, so its last second gives the last day.
            let last_day = state.expires_at.and_then(|at| chrono::DateTime::from_timestamp(at - 1, 0));
            reply["last_day"] = last_day.map_or(Value::Null, |at| json!(at.format("%Y-%m-%d").to_string()));
        } else if template_support && access && self.store.publishers(app.package_id())?.iter().any(|id| id == staff) {
            reply["templates"] = true.into();
        }
        Ok(reply)
    }

    /// Browser gateway admission for the verified installed Assistant and its current Chat licence.
    fn assistant_access(&self, bearer: &str) -> Outcome<()> {
        let actor = self.boundary.authenticate(bearer, PluginOperation::List, Phase::Admission)?;
        let first = self.assistant_epoch(&actor)?;
        self.recheck_staff(bearer, PluginOperation::List, &actor)?;
        if self.assistant_epoch(&actor)? != first {
            return Err(Failure::Denied);
        }
        Ok(())
    }

    fn assistant_epoch(&self, staff: &str) -> Outcome<i64> {
        self.boundary.require_active_module(ModuleId::Chat)?;
        if !self.boundary.app(AppPlugin::Assistant).is_some_and(|state| state.available) {
            return Err(Failure::NotReady);
        }
        let epoch = self.open_app(AppPlugin::Assistant)?.ok_or(Failure::NotReady)?;
        self.store.check_access(ASSISTANT_PACKAGE, staff, epoch)?;
        Ok(epoch)
    }

    /// Everybody who can open the app now.
    fn app_staff(&self, app: AppPlugin, credential: &[u8; 32]) -> Outcome<Value> {
        self.check_app_credential(app, credential)?;
        let staff = if self.open_app(app)?.is_some() { self.store.access_list(app.package_id())? } else { vec![] };
        Ok(json!({"staff": staff}))
    }

    fn install_receipt(&self, bearer: &str, data: Outcome<Vec<u8>>) -> Outcome<()> {
        self.install_receipt_for(bearer, data, ModuleId::ExternalPlugins, "external_plugins")
    }

    fn install_app_receipt(&self, bearer: &str, app: AppPlugin, data: Outcome<Vec<u8>>) -> Outcome<()> {
        self.app_receipt_access(bearer, app)?;
        self.install_receipt_for(bearer, data, Self::app_module(app), app.package_id())
    }

    fn install_receipt_for(&self, bearer: &str, data: Outcome<Vec<u8>>, module: ModuleId, audit_name: &str) -> Outcome<()> {
        let actor = self.manage(bearer, false)?;
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Receipt {
            receipt: String,
        }
        // Persist intent before touching the file; a crash can lose the final event.
        self.store.audit(&actor, audit_name, None, "receipt_install_requested")?;
        let result = (|| {
            let input: Receipt = serde_json::from_slice(&data?).map_err(|_| Failure::Invalid)?;
            self.boundary.install_receipt(module, &input.receipt)
        })();
        self.store.audit(&actor, audit_name, None, if result.is_ok() { "receipt_installed" } else { "receipt_install_refused" })?;
        result
    }

    fn upload(&self, bearer: &str, raw: &[u8]) -> Outcome<Value> {
        let actor = self.manage(bearer, true)?;
        if serde_json::from_slice::<Value>(raw)
            .ok()
            .and_then(|v| v.get("id").and_then(Value::as_str).map(str::to_owned))
            .is_some_and(|id| Self::is_app(&id))
        {
            return Err(Failure::AppPluginNotAllowed);
        }
        let manifest = Manifest::parse(raw).map_err(|error| match error {
            ManifestError::AppPluginNotAllowed => Failure::AppPluginNotAllowed,
            _ => Failure::Invalid,
        })?;
        let digest = sha256_hex(raw);
        self.store.upload(&actor, manifest.id(), &digest, raw)?;
        Ok(json!({"package": manifest.id(), "digest": digest}))
    }

    /// To approve or enable an app needs an active receipt, except an upgrade of an
    /// already-active install may proceed on an expired, unverifiable or
    /// missing receipt. A first install always needs a current receipt.
    fn app_receipt_gate(&self, app: AppPlugin) -> Outcome<()> {
        if app == AppPlugin::Assistant {
            return self.boundary.require_active_module(ModuleId::Chat);
        }
        match self.app_receipt(app) {
            ReceiptState::Current => Ok(()),
            ReceiptState::Expired | ReceiptState::Unverifiable | ReceiptState::Missing if self.store.active(app.package_id()).is_ok() => Ok(()),
            ReceiptState::Expired => Err(Failure::Inactive),
            ReceiptState::Unverifiable => Err(Failure::Unavailable),
            ReceiptState::Missing => Err(Failure::NotActivated),
        }
    }

    fn approve(&self, bearer: &str, package: &str, digest: &str, approval: &[u8]) -> Outcome<()> {
        if let Some(app) = AppPlugin::from_package_id(package) {
            let actor = self.manage(bearer, false)?;
            let _guard = self.key_lock.lock().map_err(|_| Failure::Unavailable)?;
            if actor != self.manage(bearer, false)? {
                return Err(Failure::Denied);
            }
            self.app_receipt_gate(app)?;
            let (manifest, raw, shipped) = self.verified_app_manifest(app).ok_or(Failure::NotReady)?;
            if digest != shipped {
                return Err(Failure::NotFound);
            }
            check_app_approval(&manifest, &raw, approval).map_err(|_| Failure::NotReady)?;
            return self.store.approve(&actor, package, digest, approval);
        }
        let actor = self.manage_module(bearer, Some(Self::module_for(package)))?;
        let manifest = self.store.manifest(package, digest)?;
        self.approved(package, &manifest, approval)?;
        self.store.approve(&actor, package, digest, approval)
    }

    fn revoke(&self, bearer: &str, package: &str, digest: &str) -> Outcome<()> {
        // Allowed after licence expiry, like disable and uninstall.
        let actor = self.manage(bearer, false)?;
        if let Some(app) = AppPlugin::from_package_id(package) {
            let _guard = self.key_lock.lock().map_err(|_| Failure::Unavailable)?;
            if actor != self.manage(bearer, false)? {
                return Err(Failure::Denied);
            }
            let (_, _, shipped) = self.verified_app_manifest(app).ok_or(Failure::NotReady)?;
            if digest != shipped {
                return Err(Failure::NotFound);
            }
            return self.store.revoke(&actor, package, digest);
        }
        // Unknown version: 404 before any state change.
        self.store.manifest(package, digest)?;
        self.store.revoke(&actor, package, digest)
    }

    fn enable(&self, bearer: &str, package: &str, digest: &str) -> Outcome<()> {
        let app = AppPlugin::from_package_id(package);
        let actor = if app.is_some() { self.manage(bearer, false)? } else { self.manage(bearer, true)? };
        if let Some(app) = app {
            let _guard = self.key_lock.lock().map_err(|_| Failure::Unavailable)?;
            if actor != self.manage(bearer, false)? {
                return Err(Failure::Denied);
            }
            // Gate and install-state checks run under the lock, so a disable
            // or uninstall cannot slip in between them.
            self.app_receipt_gate(app)?;
            let (manifest, raw, shipped) = self.verified_app_manifest(app).ok_or(Failure::NotReady)?;
            if digest != shipped {
                return Err(Failure::NotFound);
            }
            let approval = self.store.approval(package, digest)?;
            check_app_approval(&manifest, &raw, &approval).map_err(|_| Failure::NotReady)?;
            if self.store.changing(package)? {
                return Err(Failure::Rejected);
            }
            return self.store.enable(&actor, package, digest, &approval);
        }
        let raw = self.store.manifest(package, digest)?;
        let approval = self.store.approval(package, digest)?;
        let manifest = self.approved(package, &raw, &approval)?;
        self.boundary.healthy(package)?;
        let _guard = self.key_lock.lock().map_err(|_| Failure::Unavailable)?;
        if actor != self.manage(bearer, true)? {
            return Err(Failure::Denied);
        }
        if self.store.changing(package)? || self.vault.has_undeclared(package, &manifest)? {
            return Err(Failure::Rejected);
        }
        self.store.enable(&actor, package, digest, &approval)
    }

    fn stop(&self, bearer: &str, package: &str, remove: bool) -> Outcome<()> {
        if !remove && !Self::is_app(package) {
            return self.store.stop(&self.manage(bearer, false)?, package, false);
        }
        let actor = self.manage(bearer, false)?;
        // To disable an app takes the same lock as enable/approve, so the gate
        // and the install-state check cannot race a disable.
        let _guard = self.key_lock.lock().map_err(|_| Failure::Unavailable)?;
        if actor != self.manage(bearer, false)? {
            return Err(Failure::Denied);
        }
        if !remove {
            return self.store.stop(&actor, package, false);
        }
        self.store.begin_key_change(&actor, package, "", "uninstall_requested")?;
        // Remove keys (and unproject) before marking removed, so a vault
        // failure leaves the install retryable rather than keyed-but-removed.
        self.vault.delete_package(package)?;
        self.store.stop(&actor, package, true)
    }

    fn set_key(&self, bearer: &str, package: &str, secret: &str, value: &str) -> Outcome<()> {
        let actor = self.manage(bearer, true)?;
        if Self::is_app(package) {
            return Err(Failure::NotFound);
        }
        let _guard = self.key_lock.lock().map_err(|_| Failure::Unavailable)?;
        if actor != self.manage(bearer, true)? {
            return Err(Failure::Denied);
        }
        if !self.declared(package, secret)? {
            return Err(Failure::NotFound);
        }
        vault::validate_value(value)?;
        if self.hosted(package) && (secret != vault::MOUNT_SECRET || !valid_firm_key(value)) {
            return Err(Failure::Invalid);
        }
        self.store.begin_key_change(&actor, package, secret, "key_set_requested")?;
        self.vault.set(package, secret, value)?;
        self.store.finish_key_change(&actor, package, secret, "key_set")
    }

    fn delete_key(&self, bearer: &str, package: &str, secret: &str) -> Outcome<()> {
        // Management-only, and allowed after module expiry (like disable/uninstall).
        let actor = self.manage(bearer, false)?;
        let _guard = self.key_lock.lock().map_err(|_| Failure::Unavailable)?;
        if actor != self.manage(bearer, false)? {
            return Err(Failure::Denied);
        }
        if !self.declared(package, secret)? {
            return Err(Failure::NotFound);
        }
        // Repeating an unfinished change succeeds even when the file is already gone.
        if !self.vault.has_file(package, secret)? && !self.store.key_changing(package, secret)? {
            return Err(Failure::NotFound);
        }
        self.store.begin_key_change(&actor, package, secret, "key_delete_requested")?;
        self.vault.delete(package, secret)?;
        self.store.finish_key_change(&actor, package, secret, "key_deleted")
    }

    fn key_status(&self, bearer: &str, package: &str) -> Outcome<Value> {
        self.boundary.authenticate(bearer, PluginOperation::Inspect, Phase::Admission)?;
        let manifest = Manifest::parse(&self.store.install_manifest(package)?).map_err(|_| Failure::NotFound)?;
        let keys = vault::secret_ids(&manifest)
            .into_iter()
            .map(|(id, _)| {
                let status = if self.store.key_changing(package, &id)? {
                    "incomplete"
                } else if self.key_present(package, &id)? {
                    "configured"
                } else {
                    "missing"
                };
                Ok(json!({"id": id, "status": status}))
            })
            .collect::<Outcome<Vec<_>>>()?;
        Ok(json!({"package": package, "keys": keys}))
    }

    fn declared(&self, package: &str, secret: &str) -> Outcome<bool> {
        let manifest = Manifest::parse(&self.store.install_manifest(package)?).map_err(|_| Failure::NotFound)?;
        Ok(vault::secret_ids(&manifest).into_iter().any(|(id, _)| id == secret))
    }

    fn grant(&self, bearer: &str, package: &str, staff: &str, allow: bool) -> Outcome<()> {
        let actor = if allow { self.manage_module(bearer, Some(Self::module_for(package)))? } else { self.manage(bearer, false)? };
        if staff.len() != 32 || !staff.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(Failure::Invalid);
        }
        self.store.grant(&actor, package, staff, allow)
    }

    /// Who may publish firm templates. Only Draft has them.
    fn publisher(&self, bearer: &str, package: &str, staff: &str, allow: bool) -> Outcome<()> {
        let actor = if allow { self.manage_module(bearer, Some(Self::module_for(package)))? } else { self.manage(bearer, false)? };
        if package != AppPlugin::Draft.package_id() || staff.len() != 32 || !staff.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(Failure::Invalid);
        }
        self.store.publisher(&actor, package, staff, allow)
    }

    fn hosted(&self, package: &str) -> bool {
        package == LEGALX && self.boundary.destination(package) == Some(LEGALX_URL)
    }

    fn approved(&self, package: &str, raw: &[u8], approval: &[u8]) -> Outcome<Manifest> {
        if self.hosted(package) && sha256_hex(raw) != LEGALX_DIGEST {
            return Err(Failure::NotReady);
        }
        let destination = self.boundary.destination(package).ok_or(Failure::NotReady)?;
        check_approval(raw, approval, Some(destination)).map_err(|_| Failure::NotReady)
    }

    fn list(&self, bearer: &str) -> Outcome<Vec<Value>> {
        let actor = self.boundary.authenticate(bearer, PluginOperation::List, Phase::Admission)?;
        let mut shown = self.staff_list(&actor)?;
        self.recheck_staff(bearer, PluginOperation::List, &actor)?;
        // One read checks all plugins again, so none can change while another is checked.
        let current = self.staff_list(&actor)?;
        shown.retain(|entry| current.contains(entry));
        Ok(shown.into_iter().map(|(package, _, label, apps)| json!({"package": package, "label": label, "apps": apps})).collect())
    }

    /// The package, installed epoch, label and declared apps of each plugin that this person can use now.
    fn staff_list(&self, actor: &str) -> Outcome<Vec<(String, i64, String, Vec<&'static str>)>> {
        self.boundary.require_active_module(ModuleId::ExternalPlugins)?;
        let installs = self.store.staff_installs(actor)?;
        Ok(installs
            .into_iter()
            .filter_map(|(package, install)| {
                if Self::is_app(&package) {
                    return None;
                }
                let manifest = self.approved(&package, &install.manifest, &install.approval).ok()?;
                let label = manifest.label().to_owned();
                let apps = manifest.apps().iter().copied().map(app_name).collect();
                Some((package, install.epoch, label, apps))
            })
            .collect())
    }

    fn view(&self, bearer: &str, package: &str) -> Outcome<Value> {
        let actor = self.boundary.authenticate(bearer, PluginOperation::List, Phase::Admission)?;
        let (install, manifest) = self.authorize_access(package, &actor)?;
        let raw = serde_json::from_slice::<Value>(&install.manifest).map_err(|_| Failure::Unavailable)?;
        let setup_required = !self.keys_ready(package, &manifest)?;
        let revision = self.revision(package, &install);
        self.recheck_staff(bearer, PluginOperation::List, &actor)?;
        self.recheck_access(package, &actor, install.epoch)?;
        Ok(
            json!({"digest":install.digest, "manifest": raw, "destination": self.boundary.destination(package), "setup_required": setup_required, "revision": revision}),
        )
    }

    /// The same person must still be signed in immediately before the service discloses data.
    fn recheck_staff(&self, bearer: &str, operation: PluginOperation, actor: &str) -> Outcome<()> {
        if actor == self.boundary.authenticate(bearer, operation, Phase::Disclosure)? { Ok(()) } else { Err(Failure::Denied) }
    }

    /// The module, approval, access and installed version must still be the ones that were read.
    fn recheck_access(&self, package: &str, actor: &str, epoch: i64) -> Outcome<()> {
        let (current, _) = self.authorize_access(package, actor)?;
        if current.epoch == epoch { Ok(()) } else { Err(Failure::NotReady) }
    }

    /// Identifies the installed manifest and the destination that a staff member sees.
    fn revision(&self, package: &str, install: &ActiveInstall) -> String {
        sha256_hex(json!([install.digest, self.boundary.destination(package)]).to_string().as_bytes())
    }

    /// A caller must name the revision that it showed. An action on another one is refused.
    fn check_revision(&self, package: &str, install: &ActiveInstall, shown: &str) -> Outcome<()> {
        if shown == self.revision(package, install) { Ok(()) } else { Err(Failure::Changed) }
    }

    fn authorize_access(&self, package: &str, actor: &str) -> Outcome<(ActiveInstall, Manifest)> {
        if Self::is_app(package) {
            return Err(Failure::Denied);
        }
        self.boundary.require_active_module(ModuleId::ExternalPlugins)?;
        // Staff without access get the same result for unknown and unready packages.
        let deny_hidden = |error| match error {
            Failure::NotFound | Failure::NotReady => Failure::Denied,
            _ => error,
        };
        let install = self.store.active(package).map_err(deny_hidden)?;
        let manifest = self.approved(package, &install.manifest, &install.approval).map_err(deny_hidden)?;
        self.store.check_access(package, actor, install.epoch)?;
        Ok((install, manifest))
    }

    fn authorize_package(&self, package: &str, actor: &str) -> Outcome<(ActiveInstall, Manifest)> {
        let context = self.authorize_access(package, actor)?;
        if !self.keys_ready(package, &context.1)? {
            return Err(Failure::SetupRequired);
        }
        Ok(context)
    }

    fn key_present(&self, package: &str, id: &str) -> Outcome<bool> {
        if self.hosted(package) && id == vault::MOUNT_SECRET {
            return Ok(self.vault.legalx_key()?.is_some());
        }
        self.vault.has(package, id)
    }

    fn keys_ready(&self, package: &str, manifest: &Manifest) -> Outcome<bool> {
        if self.store.changing(package)? {
            return Ok(false);
        }
        for (id, required) in vault::secret_ids(manifest) {
            if required && !self.key_present(package, &id)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn confirm(&self, bearer: &str, package: &str, action: &str, raw: Outcome<Vec<u8>>, shown: &str) -> Outcome<String> {
        let actor = self.boundary.authenticate(bearer, PluginOperation::Run, Phase::Admission)?;
        let (install, manifest) = self.authorize_package(package, &actor)?;
        let raw = raw?;
        self.check_revision(package, &install, shown)?;
        parse_request(&raw, &manifest, action).map_err(|_| Failure::Invalid)?;
        if manifest.action(action).is_none_or(|action| action.effect() != Effect::Write) {
            return Err(Failure::Invalid);
        }
        let mut token = [0; 32];
        getrandom::fill(&mut token).map_err(|_| Failure::Unavailable)?;
        let token = URL_SAFE_NO_PAD.encode(token);
        self.store.confirm(
            &token,
            &Confirmation { actor: &actor, package, epoch: install.epoch, action, request_hash: &sha256_hex(&raw) },
            chrono::Utc::now().timestamp(),
        )?;
        Ok(token)
    }

    fn run(
        &self,
        bearer: &str,
        package: &str,
        action: &str,
        raw: Outcome<Vec<u8>>,
        confirmation: Option<&str>,
        shown: &str,
    ) -> Outcome<(u16, Response)> {
        let actor = match self.boundary.authenticate(bearer, PluginOperation::Run, Phase::Admission) {
            Ok(actor) => actor,
            Err(error) => {
                self.store.audit_refusal("unattributed", package)?;
                return Err(error);
            }
        };
        let (install, manifest) = match self.authorize_package(package, &actor) {
            Ok(context) => context,
            Err(error) => {
                self.store.audit_refusal(&actor, package)?;
                return Err(error);
            }
        };
        let result = raw.and_then(|raw| {
            self.dispatch(&Dispatch {
                bearer,
                package,
                action,
                raw: &raw,
                confirmation,
                shown,
                actor: &actor,
                install: &install,
                manifest: &manifest,
            })
        });
        let decision = match &result {
            Ok((_, Response::Success(_))) => "result",
            Ok((_, Response::Failure(_))) => "backend_error",
            Err(Failure::OutcomeUnknown) => "outcome_unknown",
            Err(_) => "refused_or_unavailable",
        };
        if self.store.audit(&actor, package, Some(&install.digest), decision).is_err() {
            return Err(
                if manifest.action(action).is_some_and(|action| action.effect() == Effect::Write)
                    && (result.is_ok() || matches!(result, Err(Failure::OutcomeUnknown)))
                {
                    Failure::OutcomeUnknown
                } else {
                    Failure::Unavailable
                },
            );
        }
        result
    }

    fn dispatch(&self, ctx: &Dispatch<'_>) -> Outcome<(u16, Response)> {
        self.check_revision(ctx.package, ctx.install, ctx.shown)?;
        parse_request(ctx.raw, ctx.manifest, ctx.action).map_err(|_| Failure::Invalid)?;
        let action = ctx.manifest.action(ctx.action).ok_or(Failure::Invalid)?;
        if ctx.actor != self.boundary.authenticate(ctx.bearer, PluginOperation::Run, Phase::Effect)? {
            return Err(Failure::Denied);
        }
        self.boundary.require_active_module(ModuleId::ExternalPlugins)?;
        let confirmation = if action.effect() == Effect::Write { Some(ctx.confirmation.ok_or(Failure::Rejected)?) } else { None };
        // Snapshot the key with the epoch check, without holding the lock during HTTPS.
        let guard = self.hosted(ctx.package).then(|| self.key_lock.lock().map_err(|_| Failure::Unavailable)).transpose()?;
        let key = if guard.is_some() { Some(self.vault.legalx_key()?.ok_or(Failure::SetupRequired)?) } else { None };
        self.store.begin_dispatch(
            &Confirmation {
                actor: ctx.actor,
                package: ctx.package,
                epoch: ctx.install.epoch,
                action: ctx.action,
                request_hash: &sha256_hex(ctx.raw),
            },
            confirmation,
        )?;
        drop(guard);
        let lost = || match incomplete_outcome(action.effect()) {
            linchpin_plugin_contract::wire::IncompleteOutcome::NoResult => Failure::Unavailable,
            linchpin_plugin_contract::wire::IncompleteOutcome::Unknown => Failure::OutcomeUnknown,
        };
        let (status, body) = if let Some(key) = key {
            let (status, body) = self.boundary.post_legalx(&key, ctx.raw).map_err(|_| lost())?;
            if matches!(status, 401 | 403) {
                return Err(Failure::SetupRequired);
            }
            let value: Value = serde_json::from_slice(&body).map_err(|_| lost())?;
            if value.to_string().contains(key.expose()) {
                return Err(lost());
            }
            (status, body)
        } else {
            self.boundary.post(ctx.package, ctx.raw).map_err(|_| lost())?
        };
        let reply = parse_response(status, &body, action.result(), action.operation(), ctx.manifest.link_hosts()).map_err(|_| lost())?;
        self.disclose(ctx).map_err(|error| if action.effect() == Effect::Write { Failure::OutcomeUnknown } else { error })?;
        Ok((status, reply))
    }

    fn disclose(&self, ctx: &Dispatch<'_>) -> Outcome<()> {
        self.recheck_staff(ctx.bearer, PluginOperation::Run, ctx.actor)?;
        let (current, _) = self.authorize_package(ctx.package, ctx.actor)?;
        if current.epoch != ctx.install.epoch {
            return Err(Failure::NotReady);
        }
        Ok(())
    }
}

struct Dispatch<'a> {
    bearer: &'a str,
    package: &'a str,
    action: &'a str,
    raw: &'a [u8],
    confirmation: Option<&'a str>,
    shown: &'a str,
    actor: &'a str,
    install: &'a ActiveInstall,
    manifest: &'a Manifest,
}

/// The manifest's spelling of an app.
fn app_name(app: App) -> &'static str {
    match app {
        App::Plugins => "plugins",
        App::Sign => "sign",
        App::Share => "share",
        App::Draft => "draft",
    }
}
