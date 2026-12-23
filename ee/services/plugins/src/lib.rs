//! Private firm plugin service. Takes only Auth-delegated staff and management requests.
#![forbid(unsafe_code)]

mod http;
pub mod runtime;
mod store;

pub use http::routes;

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
    Rejected,
    Unavailable,
    OutcomeUnknown,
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
    fn destination(&self, package: &str) -> Option<&str>;
    fn healthy(&self, package: &str) -> Outcome<()>;
    fn post(&self, package: &str, raw: &[u8]) -> Outcome<(u16, Vec<u8>)>;
}

pub struct Service {
    store: Store,
    boundary: Box<dyn Boundary>,
}

impl Service {
    pub fn open(database: &Path, boundary: impl Boundary) -> Outcome<Self> {
        Ok(Self { store: Store::open(database)?, boundary: Box::new(boundary) })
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
            Err(Failure::Inactive) => "inactive",
            Err(_) => "unavailable",
        };
        Ok(json!({"activation": activation, "packages": self.store.inventory()?}))
    }

    fn audit_list(&self, bearer: &str) -> Outcome<Value> {
        self.boundary.authenticate(bearer, PluginOperation::Inspect, Phase::Admission)?;
        Ok(json!({"events": self.store.audit_list()?}))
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
        self.approved(package, &raw, &approval)?;
        self.boundary.healthy(package)?;
        if actor != self.manage(bearer, true)? {
            return Err(Failure::Denied);
        }
        self.store.enable(&actor, package, digest, &approval)
    }

    fn stop(&self, bearer: &str, package: &str, remove: bool) -> Outcome<()> {
        let actor = self.manage(bearer, false)?;
        self.store.stop(&actor, package, remove)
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

    fn list(&self, bearer: &str) -> Outcome<Vec<String>> {
        let actor = self.boundary.authenticate(bearer, PluginOperation::List, Phase::Admission)?;
        self.boundary.require_active_module()?;
        Ok(self
            .store
            .staff_packages(&actor)?
            .into_iter()
            .filter(|package| self.store.active(package).and_then(|install| self.approved(package, &install.manifest, &install.approval)).is_ok())
            .collect())
    }

    fn view(&self, bearer: &str, package: &str) -> Outcome<Value> {
        let actor = self.boundary.authenticate(bearer, PluginOperation::List, Phase::Admission)?;
        let (install, _) = self.authorize_package(package, &actor)?;
        let raw = serde_json::from_slice::<Value>(&install.manifest).map_err(|_| Failure::Unavailable)?;
        Ok(json!({"manifest": raw, "destination": self.boundary.destination(package)}))
    }

    fn authorize_package(&self, package: &str, actor: &str) -> Outcome<(ActiveInstall, Manifest)> {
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

    fn confirm(&self, bearer: &str, package: &str, action: &str, raw: &[u8]) -> Outcome<String> {
        let actor = self.boundary.authenticate(bearer, PluginOperation::Run, Phase::Admission)?;
        let (install, manifest) = self.authorize_package(package, &actor)?;
        parse_request(raw, &manifest, action).map_err(|_| Failure::Invalid)?;
        if manifest.action(action).is_none_or(|action| action.effect() != Effect::Write) {
            return Err(Failure::Invalid);
        }
        let mut token = [0; 32];
        getrandom::fill(&mut token).map_err(|_| Failure::Unavailable)?;
        let token = URL_SAFE_NO_PAD.encode(token);
        self.store.confirm(
            &token,
            &Confirmation { actor: &actor, package, epoch: install.epoch, action, request_hash: &sha256_hex(raw) },
            chrono::Utc::now().timestamp(),
        )?;
        Ok(token)
    }

    fn run(&self, bearer: &str, package: &str, action: &str, raw: &[u8], confirmation: Option<&str>) -> Outcome<(u16, Response)> {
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
        let result = self.dispatch(&Dispatch { bearer, package, action, raw, confirmation, actor: &actor, install: &install, manifest: &manifest });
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
        if ctx.actor != self.boundary.authenticate(ctx.bearer, PluginOperation::Run, Phase::Disclosure)? {
            return Err(Failure::Denied);
        }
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
    actor: &'a str,
    install: &'a ActiveInstall,
    manifest: &'a Manifest,
}
