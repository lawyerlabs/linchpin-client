//! Private firm plugin service. Takes only Auth-delegated staff and management requests.
#![forbid(unsafe_code)]

mod http;
pub mod receipt;
pub mod runtime;
mod store;
mod vault;

pub use http::routes;
use vault::FileKeyVault;

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use linchpin_auth_client::admission::{Phase, PluginOperation};
use linchpin_plugin_contract::{
    Effect, Manifest,
    approval::check_approval,
    sha256_hex,
    wire::{Response, incomplete_outcome, parse_request, parse_response},
};
use serde_json::{Value, json};
use std::path::Path;
use store::{ActiveInstall, Confirmation, Store};

pub const WIRE_LIMIT: usize = 64 * 1024;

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
}

pub type Outcome<T> = Result<T, Failure>;

impl From<rusqlite::Error> for Failure {
    fn from(_: rusqlite::Error) -> Self {
        Self::Unavailable
    }
}

pub trait Boundary: Send + Sync + 'static {
    fn authenticate(&self, bearer: &str, operation: PluginOperation, phase: Phase) -> Outcome<String>;
    fn require_active_module(&self) -> Outcome<()>;
    fn install_receipt(&self, receipt: &str) -> Outcome<()>;
    fn destination(&self, package: &str) -> Option<&str>;
    fn healthy(&self, package: &str) -> Outcome<()>;
    fn post(&self, package: &str, raw: &[u8]) -> Outcome<(u16, Vec<u8>)>;
}

pub struct Service {
    store: Store,
    boundary: Box<dyn Boundary>,
    vault: FileKeyVault,
    key_lock: std::sync::Mutex<()>,
}

impl Service {
    pub fn open(database: &Path, boundary: impl Boundary) -> Outcome<Self> {
        let root = vault::root_for(database)?;
        Self::open_inner(database, boundary, FileKeyVault::new(root))
    }

    pub fn open_with_mount(database: &Path, boundary: impl Boundary, mount: &Path) -> Outcome<Self> {
        let db_dir = vault::parent_of(database);
        let root = vault::root_for(database)?;
        vault::create_dir(&root)?;
        vault::create_dir(mount)?;
        let (vault_c, db_c, mount_c) = (
            std::fs::canonicalize(&root).map_err(|_| Failure::Unavailable)?,
            std::fs::canonicalize(db_dir).map_err(|_| Failure::Unavailable)?,
            std::fs::canonicalize(mount).map_err(|_| Failure::Unavailable)?,
        );
        // The mounted folder must not expose the vault or the database.
        if mount_c.starts_with(&vault_c) || vault_c.starts_with(&mount_c) || db_c.starts_with(&mount_c) {
            return Err(Failure::Invalid);
        }
        Self::open_inner(database, boundary, FileKeyVault::with_mount(vault_c, mount_c))
    }

    fn open_inner(database: &Path, boundary: impl Boundary, vault: FileKeyVault) -> Outcome<Self> {
        let store = Store::open(database)?;
        vault.cleanup_tmp()?;
        // A power loss can restore a deleted file; the install state decides.
        for package in store.removed_packages()? {
            vault.delete_package(&package)?;
        }
        if store.installed(vault::CANLII_PACKAGE)? && !store.key_changing(vault::CANLII_PACKAGE, vault::CANLII_SECRET)? {
            vault.project_existing()?;
        } else {
            vault.unproject()?;
        }
        Ok(Self { store, boundary: Box::new(boundary), vault, key_lock: std::sync::Mutex::new(()) })
    }

    fn manage(&self, bearer: &str, active: bool) -> Outcome<String> {
        let actor = self.boundary.authenticate(bearer, PluginOperation::Manage, Phase::Effect)?;
        if active {
            self.boundary.require_active_module()?;
        }
        Ok(actor)
    }

    fn inventory(&self, bearer: &str) -> Outcome<Value> {
        self.boundary.authenticate(bearer, PluginOperation::Inspect, Phase::Admission)?;
        let activation = match self.boundary.require_active_module() {
            Ok(()) => "active",
            Err(Failure::NotActivated) => "not_activated",
            Err(Failure::Inactive) => "expired",
            Err(_) => "unavailable",
        };
        Ok(json!({"activation": activation, "packages": self.store.inventory()?}))
    }

    fn package_detail(&self, bearer: &str, package: &str, digest: &str) -> Outcome<Value> {
        self.boundary.authenticate(bearer, PluginOperation::Inspect, Phase::Admission)?;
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
        Ok(json!({"package": package, "staff": self.store.access_list(package)?}))
    }

    fn audit_list(&self, bearer: &str) -> Outcome<Value> {
        self.boundary.authenticate(bearer, PluginOperation::Inspect, Phase::Admission)?;
        Ok(json!({"events": self.store.audit_list()?}))
    }

    /// Answers whether this administrator can install a receipt. The app asks before it spends a code.
    fn receipt_access(&self, bearer: &str) -> Outcome<()> {
        self.manage(bearer, false).map(|_| ())
    }

    fn install_receipt(&self, bearer: &str, data: Outcome<Vec<u8>>) -> Outcome<()> {
        let actor = self.manage(bearer, false)?;
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Receipt {
            receipt: String,
        }
        // Persist intent before touching the file; a crash can lose the final event.
        self.store.audit(&actor, "external_plugins", None, "receipt_install_requested")?;
        let result = (|| {
            let input: Receipt = serde_json::from_slice(&data?).map_err(|_| Failure::Invalid)?;
            self.boundary.install_receipt(&input.receipt)
        })();
        self.store.audit(&actor, "external_plugins", None, if result.is_ok() { "receipt_installed" } else { "receipt_install_refused" })?;
        result
    }

    fn upload(&self, bearer: &str, raw: &[u8]) -> Outcome<Value> {
        let actor = self.manage(bearer, true)?;
        let manifest = Manifest::parse(raw).map_err(|_| Failure::Invalid)?;
        let digest = sha256_hex(raw);
        self.store.upload(&actor, manifest.id(), &digest, raw)?;
        Ok(json!({"package": manifest.id(), "digest": digest}))
    }

    fn approve(&self, bearer: &str, package: &str, digest: &str, approval: &[u8]) -> Outcome<()> {
        let actor = self.manage(bearer, true)?;
        let manifest = self.store.manifest(package, digest)?;
        check_approval(&manifest, approval, self.boundary.destination(package)).map_err(|_| Failure::NotReady)?;
        self.store.approve(&actor, package, digest, approval)
    }

    fn enable(&self, bearer: &str, package: &str, digest: &str) -> Outcome<()> {
        let actor = self.manage(bearer, true)?;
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
        if !remove {
            return self.store.stop(&self.manage(bearer, false)?, package, false);
        }
        let actor = self.manage(bearer, false)?;
        let _guard = self.key_lock.lock().map_err(|_| Failure::Unavailable)?;
        if actor != self.manage(bearer, false)? {
            return Err(Failure::Denied);
        }
        self.store.begin_key_change(&actor, package, "", "uninstall_requested")?;
        // Remove keys (and unproject) before marking removed, so a vault
        // failure leaves the install retryable rather than keyed-but-removed.
        self.vault.delete_package(package)?;
        self.store.stop(&actor, package, true)
    }

    fn set_key(&self, bearer: &str, package: &str, secret: &str, value: &str) -> Outcome<()> {
        let actor = self.manage(bearer, true)?;
        let _guard = self.key_lock.lock().map_err(|_| Failure::Unavailable)?;
        if actor != self.manage(bearer, true)? {
            return Err(Failure::Denied);
        }
        if !self.declared(package, secret)? {
            return Err(Failure::NotFound);
        }
        vault::validate_value(value)?;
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
        if !self.vault.has(package, secret)? && !self.store.key_changing(package, secret)? {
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
                } else if self.vault.has(package, &id)? {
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
        let actor = self.manage(bearer, allow)?;
        if staff.len() != 32 || !staff.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(Failure::Invalid);
        }
        self.store.grant(&actor, package, staff, allow)
    }

    fn approved(&self, package: &str, raw: &[u8], approval: &[u8]) -> Outcome<Manifest> {
        // Existing backends are supported before the host runner is integrated.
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
        Ok(shown.into_iter().map(|(package, _, label)| json!({"package": package, "label": label})).collect())
    }

    /// The package, installed epoch and label of each plugin that this person can use now.
    fn staff_list(&self, actor: &str) -> Outcome<Vec<(String, i64, String)>> {
        self.boundary.require_active_module()?;
        let installs = self.store.staff_installs(actor)?;
        Ok(installs
            .into_iter()
            .filter_map(|(package, install)| {
                let manifest = self.approved(&package, &install.manifest, &install.approval).ok()?;
                let label = manifest.label().to_owned();
                Some((package, install.epoch, label))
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
        Ok(json!({"manifest": raw, "destination": self.boundary.destination(package), "setup_required": setup_required, "revision": revision}))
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
        self.boundary.require_active_module()?;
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

    /// Every required key is saved and no key change is unfinished.
    /// Presence only: the key itself never enters dispatch; delivery is a runner contract.
    fn keys_ready(&self, package: &str, manifest: &Manifest) -> Outcome<bool> {
        if self.store.changing(package)? {
            return Ok(false);
        }
        for (id, required) in vault::secret_ids(manifest) {
            if required && !self.vault.has(package, &id)? {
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
        self.boundary.require_active_module()?;
        let confirmation = if action.effect() == Effect::Write { Some(ctx.confirmation.ok_or(Failure::Rejected)?) } else { None };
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
        let lost = || match incomplete_outcome(action.effect()) {
            linchpin_plugin_contract::wire::IncompleteOutcome::NoResult => Failure::Unavailable,
            linchpin_plugin_contract::wire::IncompleteOutcome::Unknown => Failure::OutcomeUnknown,
        };
        let (status, body) = self.boundary.post(ctx.package, ctx.raw).map_err(|_| lost())?;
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
