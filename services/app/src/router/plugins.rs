//! External Plugins admin pages: server-rendered, usable without JavaScript.
//!
//! The plugin service decides every change. These pages show its state and send
//! one request per action. Saved keys, submitted keys and delegated tokens are
//! never rendered.

use super::confirm::{confirm_form, mint_confirm, spend_confirm};
use super::ui::{Button, Message, empty, field};
use super::{AppState, Shell, admin_gate, exact_origin, html_escape, navigation, page, session_tag};
use crate::catalogue::{Catalogue, Index, Unavailable};
use crate::firm_sign::{lower_hex, valid_hex32};
use crate::licence::{LicenceError, Module};
use crate::plugins::{PluginExchange, PluginForward, Upstream};
use crate::share::{ForwardError, Method, Reply};
use axum::{
    Form, Router,
    extract::{DefaultBodyLimit, Path, State, rejection::FormRejection},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use linchpin_auth_client::{Error as AuthError, Secret, members::Member};
use linchpin_plugin_contract::{Backend, Effect, Manifest, app::AppPlugin};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

const HOME: &str = "/app/admin/plugins";
const RECEIPT: &str = "/management/v1/receipt";
/// Requests below this path are about Draft only.
const DRAFT_SERVICE: &str = "/management/v1/apps/draft/";
const DRAFT_RECEIPT: &str = "/management/v1/apps/draft/receipt";
const AVAILABLE: &str = "/app/admin/plugins/available";
const UPLOAD: &str = "/app/admin/plugins/upload";
const AUDIT: &str = "/app/admin/plugins/audit";
const CATALOGUE_ADD: &str = "/app/admin/plugins/catalogue/add";
/// Package pages have their own prefix, so no package ID can hide another page.
const PACKAGES: &str = "/app/admin/plugins/packages";
const SERVICE: &str = "/management/v1/packages";

const UNINSTALL_PENDING: &str =
    "An uninstall of this package started and did not finish. Uninstall the installed version again before you approve or enable a version.";

const MAX_MANIFEST: usize = 32 * 1024;
/// A browser sends each line end as `%0D%0A`, six bytes for one.
const UPLOAD_LIMIT: usize = 6 * MAX_MANIFEST + 1024;
/// A 4096-byte key can take three form bytes for each character.
const KEY_LIMIT: usize = 16 * 1024;
const SMALL_LIMIT: usize = 4096;

pub struct PluginState {
    /// Session exchange for the management audience.
    pub exchange: Arc<dyn PluginExchange>,
    /// Session exchange for the staff audience. Without it, there are no staff plugin pages.
    pub staff: Option<Arc<dyn PluginExchange>>,
    pub forward: Arc<dyn PluginForward>,
    /// Unknown after restart shows navigation. Only a known missing receipt hides it.
    pub not_activated: NotActivated,
    /// The signed Linchpin catalogue; `None` when it is not configured.
    pub catalogue: Option<Arc<Catalogue>>,
}

/// Each inventory read uses one of the 32 short-lived tokens of a session, so member pages share a reply.
const DRAFT_KNOWN_FOR: Duration = Duration::from_secs(60);
/// A failure is kept too, so that a slow service does not delay each member page.
const DRAFT_UNKNOWN_FOR: Duration = Duration::from_secs(10);

/// What the last replies said, and the number of changes so far.
/// A reply to a request from before a change says nothing about the state after it.
#[derive(Default)]
pub struct NotActivated(Mutex<Seen>);

#[derive(Default)]
struct Seen {
    changes: u64,
    /// The last reply said that a receipt is missing.
    missing: bool,
    /// Whether Draft is enabled (`None`: it could not be read), and until when to use this.
    draft: Option<(Instant, Option<bool>)>,
}

impl NotActivated {
    fn state(&self) -> MutexGuard<'_, Seen> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn known(&self) -> bool {
        self.state().missing
    }

    /// Read this before a request, and give it to `observe` with the reply.
    pub(super) fn installs(&self) -> u64 {
        self.state().changes
    }

    fn learn(&self, installs: u64, missing: bool) {
        let mut state = self.state();
        if state.changes == installs {
            state.missing = missing;
        }
    }

    fn learn_draft(&self, installs: u64, draft: Option<bool>) {
        let mut state = self.state();
        // A late failure says less than an answer that is still in date.
        let known = state.draft.is_some_and(|(until, draft)| draft.is_some() && Instant::now() < until);
        if state.changes == installs && (draft.is_some() || !known) {
            let keep = if draft.is_some() { DRAFT_KNOWN_FOR } else { DRAFT_UNKNOWN_FOR };
            state.draft = Some((Instant::now() + keep, draft));
        }
    }

    /// A package was enabled, disabled or uninstalled, or the request may have done so.
    fn package_changed(&self) {
        let mut state = self.state();
        state.changes += 1;
        state.draft = None;
    }

    /// An install was sent. Without a confirmation, it can still have worked.
    fn install_sent(&self, confirmed: bool) {
        let mut state = self.state();
        state.changes += 1;
        state.missing &= !confirmed;
    }
}

impl PluginState {
    pub(super) fn observe(&self, installs: u64, path: &str, reply: &Reply) {
        let missing = if path == SERVICE && reply.status == 200 {
            serde_json::from_slice::<Inventory>(&reply.body).ok().map(|inventory| {
                self.not_activated.learn_draft(installs, Some(draft_ready(&inventory)));
                inventory.activation == Activation::NotActivated
            })
        } else if draft_path(path) {
            // The Draft licence says nothing about External Plugins.
            None
        } else {
            match (reply.status, error_code(&reply.body).as_deref()) {
                (503, Some("module_not_activated")) => Some(true),
                // `unavailable` has other causes too, so it says nothing about the receipt.
                (503, Some("module_inactive")) => Some(false),
                _ if (200..300).contains(&reply.status) && path.starts_with("/staff/") => Some(false),
                _ => None,
            }
        };
        if let Some(missing) = missing {
            self.not_activated.learn(installs, missing);
        }
    }

    pub(super) fn staff_visible(&self) -> bool {
        self.staff.is_some() && !self.not_activated.known()
    }
}

/// Whether the plugin service lists Draft as installed and enabled. `None`: this could not be read.
/// The Draft receipt is not considered: after expiry, staff can still open and delete drafts (ADR 0026).
pub(super) async fn draft_enabled(s: &AppState, session: &str) -> Option<bool> {
    let Some(plugins) = &s.plugins else { return Some(false) };
    let seen = plugins.not_activated.state().draft;
    if let Some((until, draft)) = seen
        && Instant::now() < until
    {
        return draft;
    }
    let installs = plugins.not_activated.installs();
    let sent = deliver(&plugins.exchange, &plugins.forward, session, json_request(Method::Get, SERVICE, vec![]));
    let reply = tokio::time::timeout(Duration::from_secs(5), sent).await.ok().and_then(Result::ok);
    let draft = reply.and_then(|reply| {
        plugins.observe(installs, SERVICE, &reply);
        if reply.status == 200 { serde_json::from_slice::<Inventory>(&reply.body).ok() } else { None }
    });
    let draft = draft.map(|inventory| draft_ready(&inventory));
    if draft.is_none() {
        plugins.not_activated.learn_draft(installs, None);
    }
    draft
}

pub(super) fn is_draft(package: &str) -> bool {
    package == AppPlugin::Draft.package_id()
}

/// Whether a plugin service path is about Draft, which has its own licence.
fn draft_path(path: &str) -> bool {
    path.starts_with(DRAFT_SERVICE)
        || path.strip_prefix(SERVICE).and_then(|rest| rest.strip_prefix('/')).and_then(|rest| rest.split('/').next()).is_some_and(is_draft)
}

fn draft_ready(inventory: &Inventory) -> bool {
    inventory.installed(AppPlugin::Draft.package_id()).is_some_and(|entry| entry.state == InstallState::Ready)
}

pub fn routes() -> Router<AppState> {
    let small = || DefaultBodyLimit::max(SMALL_LIMIT);
    Router::new()
        .route(HOME, get(installed))
        .route("/app/admin/plugins/activate", post(activate_module).layer(small()))
        .route("/app/admin/plugins/receipt", post(fetch_module).layer(small()))
        .route("/app/admin/plugins/draft/activate", post(activate_draft).layer(small()))
        .route("/app/admin/plugins/draft/receipt", post(fetch_draft).layer(small()))
        .route(AVAILABLE, get(available))
        .route(AUDIT, get(audit))
        .route(UPLOAD, get(upload_form).post(upload).layer(DefaultBodyLimit::max(UPLOAD_LIMIT)))
        .route(CATALOGUE_ADD, post(catalogue_add).layer(small()))
        .route("/app/admin/plugins/packages/{package}", get(package_page))
        .route("/app/admin/plugins/packages/{package}/versions/{digest}", get(review))
        .route("/app/admin/plugins/packages/{package}/versions/{digest}/approve", post(approve).layer(small()))
        .route("/app/admin/plugins/packages/{package}/versions/{digest}/enable", post(enable).layer(small()))
        .route("/app/admin/plugins/packages/{package}/disable", post(disable).layer(small()))
        .route("/app/admin/plugins/packages/{package}/uninstall", post(uninstall_confirm).layer(small()))
        .route("/app/admin/plugins/packages/{package}/uninstall/confirm", post(uninstall).layer(small()))
        .route("/app/admin/plugins/packages/{package}/access", post(access).layer(small()))
        .route("/app/admin/plugins/packages/{package}/keys/{secret}", post(key_save).layer(DefaultBodyLimit::max(KEY_LIMIT)))
        .route("/app/admin/plugins/packages/{package}/keys/{secret}/delete", post(key_delete_confirm).layer(small()))
        .route("/app/admin/plugins/packages/{package}/keys/{secret}/delete/confirm", post(key_delete).layer(small()))
}

// ── request guard ────────────────────────────────────────────────────────────

/// A page that ends the request early.
pub(super) struct Stop(pub(super) Box<Response>);

impl IntoResponse for Stop {
    fn into_response(self) -> Response {
        *self.0
    }
}

pub(super) type Page = Result<Response, Stop>;
pub(super) type Submitted<T> = Result<Form<T>, FormRejection>;

/// An admitted administrator request, with everything a page needs.
struct Admin {
    title: &'static str,
    headers: HeaderMap,
    session: String,
    user_id: String,
    shell: Shell,
    plugins: Arc<PluginState>,
    members: Option<Arc<dyn crate::people::Members>>,
}

impl Admin {
    /// Checks in order: administrator, origin (for a change), configuration.
    /// Callers check path values and the form after this.
    async fn open(s: &AppState, headers: HeaderMap, title: &'static str, change: bool) -> Result<Self, Stop> {
        let (session, user_id) = admin_gate(s, &headers).await.map_err(Stop)?;
        let shell = Shell::read(s).await.signed_in(&session);
        let stop = |status, body: &str| Stop(Box::new(framed(status, title, title, &shell, body, &headers, &session)));
        if change && !exact_origin(&headers, &s.expected_hostname) {
            return Err(stop(StatusCode::FORBIDDEN, &alert("Request refused. Cross-origin requests are not accepted.")));
        }
        let Some(plugins) = s.plugins.clone() else {
            let status = if change { StatusCode::SERVICE_UNAVAILABLE } else { StatusCode::OK };
            return Err(stop(status, &Message::info("External Plugins is not configured for this deployment.").to_string()));
        };
        Ok(Self { title, session, user_id, shell, plugins, members: s.members.clone(), headers })
    }

    fn respond(&self, status: StatusCode, heading: &str, body: &str) -> Response {
        let mut shell = self.shell.clone();
        shell.plugins = self.plugins.staff_visible();
        framed(status, self.title, heading, &shell, body, &self.headers, &self.session)
    }

    fn show(&self, body: &str) -> Response {
        self.respond(StatusCode::OK, self.title, body)
    }

    fn stop(&self, status: StatusCode, message: &str) -> Stop {
        Stop(Box::new(self.respond(status, self.title, &alert(message))))
    }

    fn fail(&self, fail: Fail) -> Stop {
        self.stop(fail.status, fail.message)
    }

    /// Ends the request with the page for a failed call.
    fn or_stop<T>(&self, result: Result<T, Fail>) -> Result<T, Stop> {
        result.map_err(|fail| self.fail(fail))
    }

    /// A bad path value is an unknown page. It never reaches the service URL.
    fn require(&self, valid: bool) -> Result<(), Stop> {
        if valid { Ok(()) } else { Err(self.stop(StatusCode::NOT_FOUND, "That package was not found.")) }
    }

    fn form<T>(&self, form: Submitted<T>) -> Result<T, Stop> {
        form.map(|Form(value)| value).map_err(|rejection| {
            if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
                self.stop(StatusCode::PAYLOAD_TOO_LARGE, "The form is too large. Nothing was changed.")
            } else {
                self.stop(StatusCode::BAD_REQUEST, "The form was not accepted. Nothing was changed.")
            }
        })
    }

    fn mint(&self, action: &str, target: &str) -> Option<String> {
        mint_confirm(action, &self.user_id, target, &self.session)
    }

    fn spend(&self, token: Option<&str>, action: &str, target: &str) -> Result<(), Stop> {
        if token.is_some_and(|token| spend_confirm(token, action, &self.user_id, target, &self.session)) {
            return Ok(());
        }
        Err(self.stop(StatusCode::FORBIDDEN, "This confirmation was already used or has expired. Start the action again."))
    }

    async fn send(&self, op: Op, method: Method, path: String, body: Vec<u8>) -> Result<Vec<u8>, Fail> {
        let request = json_request(method, &path, body);
        let installs = self.plugins.not_activated.installs();
        let changes_package = matches!(op, Op::Enable | Op::Disable | Op::Uninstall);
        let reply = deliver(&self.plugins.exchange, &self.plugins.forward, &self.session, request).await;
        if changes_package {
            self.plugins.not_activated.package_changed();
        }
        let reply = reply.map_err(|error| {
            let status = StatusCode::SERVICE_UNAVAILABLE;
            match error {
                Undelivered::SessionRefused => {
                    Fail { status: StatusCode::FORBIDDEN, message: "Auth refused this session. Nothing was changed. Sign in again." }
                }
                Undelivered::AuthUnreachable => Fail { status, message: "Auth cannot be reached. Nothing was changed. Try again later." },
                Undelivered::Forward(ForwardError::NotSent) => {
                    Fail { status, message: "The plugin service cannot be reached. Nothing was changed. Try again later." }
                }
                Undelivered::Forward(ForwardError::Unknown) => Fail { status, message: op.unknown() },
                Undelivered::Forward(ForwardError::TooLarge) => op.unexpected(),
            }
        })?;
        self.plugins.observe(installs, &path, &reply);
        if (200..300).contains(&reply.status) {
            return Ok(reply.body);
        }
        let mut fail = op.refused(&reply.body);
        if draft_path(&path)
            && let Some(message) = error_code(&reply.body).and_then(|code| op.draft_refused(&code))
        {
            fail.message = message;
        }
        Err(fail)
    }

    async fn read<T: DeserializeOwned>(&self, path: String) -> Result<T, Fail> {
        let body = self.send(Op::Read, Method::Get, path, vec![]).await?;
        serde_json::from_slice(&body).map_err(|_| Op::Read.unexpected())
    }

    async fn inventory(&self) -> Result<Inventory, Fail> {
        let inventory: Inventory = self.read(SERVICE.to_owned()).await?;
        if inventory.packages.iter().all(|entry| valid_id(&entry.package) && valid_digest(&entry.digest)) {
            Ok(inventory)
        } else {
            Err(Op::Read.unexpected())
        }
    }

    async fn detail(&self, package: &str, digest: &str) -> Result<Detail, Fail> {
        let wire: DetailWire = self.read(format!("{SERVICE}/{package}/{digest}")).await?;
        let manifest = if is_draft(package) {
            AppInfo::read(wire.manifest).map(Shown::App)
        } else {
            Manifest::parse(wire.manifest.to_string().as_bytes()).ok().filter(|manifest| manifest.id() == package).map(Shown::Plugin)
        };
        let manifest = manifest.filter(|_| wire.package == package && wire.digest == digest).ok_or_else(|| Op::Read.unexpected())?;
        Ok(Detail {
            manifest,
            destination: wire.destination,
            state: wire.state,
            approval_current: wire.approval_current,
            uninstall_pending: wire.uninstall_pending,
        })
    }

    /// The Draft version of this release, when it is not the installed one.
    /// The service gives details for that version only, not for one from an older release.
    /// shortcut: one request for each older version, filter in the service when a firm has many.
    async fn new_draft(&self, inventory: &Inventory) -> Option<(String, Detail)> {
        for entry in inventory.packages.iter().filter(|entry| is_draft(&entry.package) && !entry.state.installed()) {
            if let Ok(detail) = self.detail(&entry.package, &entry.digest).await {
                return Some((entry.digest.clone(), detail));
            }
        }
        None
    }

    async fn keys(&self, package: &str) -> Result<Vec<Key>, Fail> {
        let list: KeyList = self.read(format!("{SERVICE}/{package}/keys")).await?;
        if list.keys.iter().all(|key| valid_id(&key.id)) { Ok(list.keys) } else { Err(Op::Read.unexpected()) }
    }

    async fn staff_with_access(&self, package: &str) -> Result<Vec<String>, Fail> {
        let list: AccessList = self.read(format!("{SERVICE}/{package}/access")).await?;
        if list.staff.iter().all(|id| valid_staff(id)) { Ok(list.staff) } else { Err(Op::Read.unexpected()) }
    }

    /// The signed catalogue; `None` when it is not configured. Only the Available and review pages read it.
    async fn catalogue(&self) -> Option<Result<Arc<Index>, Unavailable>> {
        let catalogue = self.plugins.catalogue.clone()?;
        Some(tokio::task::spawn_blocking(move || catalogue.current()).await.unwrap_or(Err(Unavailable)))
    }

    /// `None` when Auth cannot give the member list.
    async fn member_list(&self) -> Option<Vec<Member>> {
        let members = self.members.clone()?;
        let session = Secret::from_string(self.session.clone());
        tokio::task::spawn_blocking(move || members.list(&session)).await.ok()?.ok()
    }
}

fn framed(status: StatusCode, title: &str, heading: &str, shell: &Shell, body: &str, headers: &HeaderMap, session: &str) -> Response {
    let places: String =
        [(HOME, "Installed", "External Plugins"), (AVAILABLE, "Available", "Available plugins"), (UPLOAD, "Upload", "Upload a plugin")]
            .iter()
            .map(|(href, name, page)| format!("<li><a href=\"{href}\"{}>{name}</a></li>", if *page == title { " aria-current=\"page\"" } else { "" }))
            .collect();
    let main = format!("<h1>{}</h1><nav aria-label=\"External Plugins\"><ul>{places}</ul></nav>{body}", html_escape(heading));
    navigation(page(status, title, HOME, shell, &main), headers, &session_tag(session))
}

pub(super) fn alert(message: &str) -> String {
    Message::bad(&html_escape(message)).to_string()
}

// ── plugin service ───────────────────────────────────────────────────────────

/// Why a request has no reply. Only `Forward` with `Unknown` or `TooLarge` can follow a delivered request.
pub(super) enum Undelivered {
    SessionRefused,
    AuthUnreachable,
    Forward(ForwardError),
}

/// A JSON request for `deliver`, which adds the token.
fn json_request(method: Method, path: &str, body: Vec<u8>) -> Upstream {
    Upstream { method, path: path.to_owned(), content_type: "application/json", bearer: String::new(), headers: vec![], body: body.into() }
}

/// Exchanges the session for a delegated token and sends one request with it.
pub(super) async fn deliver(
    exchange: &Arc<dyn PluginExchange>,
    forward: &Arc<dyn PluginForward>,
    session: &str,
    request: Upstream,
) -> Result<Reply, Undelivered> {
    let (exchange, forward, session) = (exchange.clone(), forward.clone(), Secret::from_string(session.to_owned()));
    let sent = tokio::task::spawn_blocking(move || {
        let token = exchange.delegate(session).map_err(|error| match error {
            AuthError::Rejected | AuthError::Expired | AuthError::AccountDisabled | AuthError::DeviceRevoked => Undelivered::SessionRefused,
            _ => Undelivered::AuthUnreachable,
        })?;
        forward.forward(Upstream { bearer: token.expose().to_owned(), ..request }).map_err(Undelivered::Forward)
    });
    sent.await.unwrap_or(Err(Undelivered::Forward(ForwardError::Unknown)))
}

/// The error code in a service reply, if it has one.
fn error_code(body: &[u8]) -> Option<String> {
    #[derive(Deserialize)]
    struct Refusal {
        error: Code,
    }
    #[derive(Deserialize)]
    struct Code {
        code: String,
    }
    serde_json::from_slice::<Refusal>(body).ok().map(|refusal| refusal.error.code)
}

struct Fail {
    status: StatusCode,
    message: &'static str,
}

#[derive(Clone, Copy)]
enum Op {
    Read,
    Upload,
    Approve,
    Enable,
    Disable,
    Uninstall,
    Access,
    SaveKey,
    DeleteKey,
}

impl Op {
    fn unknown(self) -> &'static str {
        match self {
            Self::Read => "The plugin service did not answer. Load the page again.",
            Self::SaveKey | Self::DeleteKey => {
                "The result is not known. Check the key status on the package page first. If the key shows \"Not finished\", save or delete the key again."
            }
            _ => "The result is not known. Check the package state before you try again.",
        }
    }

    fn unexpected(self) -> Fail {
        let message = match self {
            Self::Read => "The plugin service returned an unexpected response.",
            _ => "The plugin service returned an unexpected response. Check the package state before you try again.",
        };
        Fail { status: StatusCode::BAD_GATEWAY, message }
    }

    /// Draft has its own licence, and no keys or destination, so some messages differ.
    fn draft_refused(self, code: &str) -> Option<&'static str> {
        Some(match (code, self) {
            ("module_not_activated" | "module_inactive", _) => {
                "Draft has no current licence. Nothing was changed. You can still disable or uninstall Draft and remove staff access."
            }
            ("unavailable", Self::Read) => {
                "Draft is not available now. Nothing was changed. Try again later. If this continues, ask the person who installed Linchpin to check Draft on the server."
            }
            ("unavailable", Self::Enable) => "Draft was not enabled. Its licence or its files could not be checked. Try again later.",
            ("operation_unavailable", Self::Approve) => "The approval does not match this version of Draft. Review the version again.",
            ("operation_unavailable", Self::Enable) => "Draft was not enabled. This version has no approval. Review the version again.",
            ("rejected", Self::Enable) => UNINSTALL_PENDING,
            _ => return None,
        })
    }

    /// Maps the service's error code. The reply text itself is never shown.
    fn refused(self, body: &[u8]) -> Fail {
        let Some(code) = error_code(body) else { return self.unexpected() };
        let (status, message) = match code.as_str() {
            "invalid_input" => (
                StatusCode::BAD_REQUEST,
                match self {
                    Self::Upload => "The manifest was not accepted. It must be one valid schema 2 manifest in JSON format.",
                    Self::SaveKey => "The key was not accepted. A key has 1 to 4096 visible ASCII characters and no spaces.",
                    _ => "The request was not accepted. Nothing was changed.",
                },
            ),
            "not_authorized" => (StatusCode::FORBIDDEN, "The plugin service refused this request. Nothing was changed."),
            "app_plugin_not_allowed" => {
                (StatusCode::BAD_REQUEST, "This file is for a Linchpin app plugin. App plugins come with Linchpin and cannot be uploaded.")
            }
            "not_found" => (
                StatusCode::NOT_FOUND,
                match self {
                    Self::SaveKey | Self::DeleteKey => "That key was not found, or the package is not installed.",
                    Self::Disable | Self::Uninstall | Self::Access => "That package is not installed.",
                    _ => "That package was not found.",
                },
            ),
            "operation_unavailable" => (
                StatusCode::NOT_FOUND,
                match self {
                    Self::Approve => "The approval does not match the manifest and the configured destination. Review the version again.",
                    Self::Enable => {
                        "This version was not enabled. It has no approval for the configured destination, or the destination is not ready. Review the version again."
                    }
                    _ => "This operation is not available for the package.",
                },
            ),
            "rejected" => (
                StatusCode::CONFLICT,
                match self {
                    Self::Enable => {
                        "This version was not enabled. A key change is not finished, or a saved key is not declared by this version. Open the installed package, finish the change or delete that key, and then enable this version again."
                    }
                    _ => "The plugin service rejected this change. Check the package state before you try again.",
                },
            ),
            "module_not_activated" | "module_inactive" => (
                StatusCode::SERVICE_UNAVAILABLE,
                "External Plugins has no current activation. Nothing was changed. You can still disable, uninstall, delete keys and remove access.",
            ),
            "setup_required" => (StatusCode::SERVICE_UNAVAILABLE, "A required key is missing, or a key change is not finished."),
            "outcome_unknown" => (StatusCode::SERVICE_UNAVAILABLE, self.unknown()),
            "unavailable" => (
                StatusCode::SERVICE_UNAVAILABLE,
                match self {
                    Self::Read => "The plugin service is not available. Try again later.",
                    Self::Enable => {
                        "This version was not enabled. The plugin service could not verify the activation, its storage or the destination."
                    }
                    // These changes can stop after the first step.
                    Self::SaveKey | Self::DeleteKey => {
                        "The key change did not finish. Check the key status on the package page. If the key shows \"Not finished\", save or delete the key again."
                    }
                    Self::Uninstall => "The uninstall did not finish. Check the package state. Uninstall again to finish.",
                    _ => "The plugin service could not make this change. Check the package state before you try again.",
                },
            ),
            _ => return self.unexpected(),
        };
        Fail { status, message }
    }
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Activation {
    Active,
    NotActivated,
    #[serde(alias = "inactive")]
    Expired,
    #[serde(other)]
    Unavailable,
}

impl Activation {
    fn notice(self) -> String {
        let text = match self {
            Self::Active => return String::new(),
            Self::NotActivated => "Not activated: enter an activation code to use External Plugins.",
            Self::Expired => "Expired: External Plugins activation has expired. Plugins do not run.",
            Self::Unavailable => "Unavailable: the activation receipt cannot be read or is not valid. Plugins do not run.",
        };
        Message::info(&format!("{text} Keys, approvals and access are kept. You can disable, uninstall, delete keys and remove access. Install, enable, key changes and new access are not offered. Use the activation controls on the Installed page.")).to_string()
    }
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum InstallState {
    Uploaded,
    Approved,
    Ready,
    Disabled,
    Removed,
    #[serde(other)]
    Unknown,
}

impl InstallState {
    fn installed(self) -> bool {
        matches!(self, Self::Ready | Self::Disabled)
    }

    /// Text for a version that is not installed.
    fn label(self) -> &'static str {
        match self {
            Self::Uploaded => "Needs approval",
            Self::Approved => "Approved, not enabled",
            Self::Ready => "Enabled",
            Self::Disabled => "Disabled",
            Self::Removed => "Uninstalled",
            Self::Unknown => "Unknown state",
        }
    }
}

#[derive(Deserialize)]
struct Inventory {
    activation: Activation,
    packages: Vec<Entry>,
    /// Empty when the firm does not have Draft. An older plugin service does not send it.
    #[serde(default)]
    apps: Vec<App>,
}

#[derive(Deserialize)]
struct App {
    package: String,
    activation: Activation,
}

impl Inventory {
    /// The service keeps at most one installed version of a package.
    fn installed(&self, package: &str) -> Option<&Entry> {
        self.packages.iter().find(|entry| entry.package == package && entry.state.installed())
    }

    /// The Draft licence; `None` when this server does not have Draft.
    fn draft(&self) -> Option<Activation> {
        self.apps.iter().find(|app| is_draft(&app.package)).map(|app| app.activation)
    }

    /// The licence that this package needs.
    fn licence(&self, package: &str) -> Activation {
        if is_draft(package) { self.draft().unwrap_or(Activation::Unavailable) } else { self.activation }
    }
}

#[derive(Deserialize)]
struct Entry {
    package: String,
    digest: String,
    state: InstallState,
}

#[derive(Deserialize)]
struct DetailWire {
    package: String,
    digest: String,
    manifest: Value,
    destination: Option<String>,
    state: InstallState,
    approval_current: bool,
    uninstall_pending: bool,
}

/// What a review page can show: a plugin, or an app that comes with Linchpin.
enum Shown {
    Plugin(Manifest),
    App(AppInfo),
}

impl Shown {
    fn label(&self) -> &str {
        match self {
            Self::Plugin(manifest) => manifest.label(),
            Self::App(app) => &app.label,
        }
    }

    fn version(&self) -> &str {
        match self {
            Self::Plugin(manifest) => manifest.version(),
            Self::App(app) => &app.version,
        }
    }
}

/// The Draft manifest. The service checks its signature before it sends it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AppInfo {
    schema: u32,
    r#type: String,
    id: String,
    version: String,
    label: String,
    app: String,
}

impl AppInfo {
    fn read(manifest: Value) -> Option<Self> {
        serde_json::from_value::<Self>(manifest).ok().filter(|app| {
            app.schema == 2
                && app.r#type == "app"
                && is_draft(&app.id)
                && app.app == AppPlugin::Draft.name()
                && !app.label.trim().is_empty()
                && !app.version.is_empty()
        })
    }
}

struct Detail {
    manifest: Shown,
    destination: Option<String>,
    state: InstallState,
    approval_current: bool,
    /// An uninstall started and did not finish. The service blocks the package until it does.
    uninstall_pending: bool,
}

impl Detail {
    fn secrets(&self) -> &[linchpin_plugin_contract::manifest::Secret] {
        let Shown::Plugin(manifest) = &self.manifest else { return &[] };
        match manifest.backend() {
            Backend::Existing { secrets } | Backend::Container { secrets, .. } => secrets,
        }
    }

    /// Staff with access can open Draft: this version is enabled and approved.
    fn draft_opens(&self) -> bool {
        self.state == InstallState::Ready && self.approval_current && !self.uninstall_pending
    }
}

#[derive(Deserialize)]
struct KeyList {
    keys: Vec<Key>,
}

#[derive(Deserialize)]
struct Key {
    id: String,
    status: KeyStatus,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum KeyStatus {
    Configured,
    Missing,
    Incomplete,
}

#[derive(Deserialize)]
struct AccessList {
    staff: Vec<String>,
}

/// The contract crate's identifier rule, which is private there.
pub(super) fn valid_id(value: &str) -> bool {
    value.len() <= 64
        && value.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && value.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.'))
}

pub(super) fn valid_digest(value: &str) -> bool {
    lower_hex(value, 64)
}

fn valid_staff(value: &str) -> bool {
    valid_hex32(value)
}

// ── installed and available ──────────────────────────────────────────────────

/// The status of an installed package. It names the first problem that stops the plugin.
fn installed_status(activation: Activation, state: InstallState, detail: Option<&Detail>, keys: Option<&[Key]>) -> &'static str {
    if detail.is_some_and(|detail| detail.uninstall_pending) {
        return "Uninstall not finished";
    }
    match (state, activation) {
        (InstallState::Ready, Activation::Active) => {}
        (InstallState::Ready, Activation::NotActivated) => return "Not activated",
        (InstallState::Ready, Activation::Expired) => return "Paused: activation expired",
        (InstallState::Ready, Activation::Unavailable) => return "Unavailable",
        _ => return state.label(),
    }
    let (Some(detail), Some(keys)) = (detail, keys) else { return "Status not available" };
    if !detail.approval_current {
        return "Needs approval";
    }
    if keys.iter().any(|key| key.status == KeyStatus::Incomplete) {
        return "Key change not finished";
    }
    let missing = |id: &str| keys.iter().any(|key| key.id == id && key.status == KeyStatus::Missing);
    if detail.secrets().iter().any(|secret| secret.required && missing(&secret.id)) {
        return "Key missing";
    }
    "Ready"
}

/// The status of the installed Draft. `newer`: the installed version is from an older release, and this one replaces it.
fn draft_status(licence: Activation, state: InstallState, detail: Option<&Detail>, newer: Option<&Detail>) -> &'static str {
    if detail.or(newer).is_some_and(|detail| detail.uninstall_pending) {
        return "Uninstall not finished";
    }
    match (detail, state) {
        (None, _) if newer.is_some() => "New version needs approval",
        (Some(detail), InstallState::Ready) if !detail.approval_current => "Needs approval",
        (_, InstallState::Ready) => match licence {
            Activation::Active if detail.is_some() => "Ready",
            Activation::Active => "Status not available",
            Activation::NotActivated => "Not activated",
            Activation::Expired => "Limited: licence expired",
            Activation::Unavailable => "Limited: licence not checked",
        },
        _ => state.label(),
    }
}

/// `opens`: staff with access can open Draft, so they keep their drafts without a current licence (ADR 0026).
fn draft_notice(licence: Activation, installed: bool, opens: bool) -> String {
    let (problem, next) = match licence {
        Activation::Active => return String::new(),
        Activation::NotActivated => ("Draft is not activated.", "Enter an activation code for Draft"),
        Activation::Expired => ("The Draft licence has expired.", "Renew the Draft licence"),
        Activation::Unavailable => (
            "The Draft licence could not be checked. If this continues, ask the person who installed Linchpin for help.",
            "Get the current Draft receipt",
        ),
    };
    let staff = match licence {
        // The service gives this state for damaged Draft files too, and then staff cannot open drafts.
        Activation::Unavailable if opens => " Staff cannot create or change drafts.",
        _ if opens => " Staff with access can still open, download, delete and recover drafts. They cannot create or change drafts.",
        _ => "",
    };
    let limits = if installed { " You can still disable or uninstall Draft and remove staff access. You cannot give new access." } else { "" };
    Message::info(&format!("{problem}{staff}{limits} <a href=\"{HOME}#h-draft-activation\">{next}</a>.")).to_string()
}

async fn installed(State(s): State<AppState>, headers: HeaderMap) -> Page {
    let admin = Admin::open(&s, headers, "External Plugins", false).await?;
    let inventory = match admin.inventory().await {
        Ok(inventory) => inventory,
        Err(fail) => {
            return Ok(admin.respond(
                fail.status,
                admin.title,
                &format!("{}{}", alert(fail.message), activation_controls(s.licence.is_some(), Module::ExternalPlugins)),
            ));
        }
    };
    installed_page(&admin, &inventory, s.licence.is_some(), StatusCode::OK, "").await
}

async fn installed_page(admin: &Admin, inventory: &Inventory, configured: bool, status: StatusCode, notice: &str) -> Page {
    let mut rows = String::new();
    let (mut draft_installed, mut draft_opens) = (false, false);
    for entry in inventory.packages.iter().filter(|entry| entry.state.installed()) {
        let draft = is_draft(&entry.package);
        if draft && inventory.draft().is_none() {
            continue;
        }
        let detail = admin.detail(&entry.package, &entry.digest).await.ok();
        let status = if draft {
            draft_installed = true;
            draft_opens = detail.as_ref().is_some_and(Detail::draft_opens);
            let newer = if detail.is_none() { admin.new_draft(inventory).await } else { None };
            draft_status(inventory.licence(&entry.package), entry.state, detail.as_ref(), newer.as_ref().map(|(_, detail)| detail))
        } else {
            let keys = admin.keys(&entry.package).await.ok();
            installed_status(inventory.activation, entry.state, detail.as_ref(), keys.as_deref())
        };
        let (label, version) = detail.as_ref().map_or((entry.package.as_str(), "not available"), |d| (d.manifest.label(), d.manifest.version()));
        rows.push_str(&format!(
            "<li><a href=\"{PACKAGES}/{package}\">{}</a> ({package}), version {}, digest <code>{}</code> <span class=\"status\">{}</span></li>",
            html_escape(label),
            html_escape(version),
            entry.digest,
            status,
            package = entry.package,
        ));
    }
    let list = if rows.is_empty() { "<p>No plugins are installed.</p>".to_owned() } else { format!("<ul>{rows}</ul>") };
    let draft = inventory.draft().map_or(String::new(), |licence| {
        // Without a licence connection, the message for External Plugins is also true for Draft.
        let controls = if configured { activation_controls(true, Module::Draft) } else { String::new() };
        format!("{}{controls}", draft_notice(licence, draft_installed, draft_opens))
    });
    Ok(admin.respond(
        status,
        admin.title,
        &format!(
            "{notice}{}{}{draft}<section class=\"card\" aria-labelledby=\"h-installed\"><h2 id=\"h-installed\">Installed</h2>{list}</section>\
         <p><a href=\"{AUDIT}\" download>Download the audit list</a> (JSON, latest 500 events)</p>",
            inventory.activation.notice(),
            activation_controls(configured, Module::ExternalPlugins)
        ),
    ))
}

// Both controls stay available in every activation state, including active.
fn activation_controls(configured: bool, module: Module) -> String {
    let (name, prefix, action) = match module {
        Module::ExternalPlugins => ("External Plugins", "", HOME.to_owned()),
        Module::Draft => ("Draft", "draft-", format!("{HOME}/draft")),
    };
    if !configured {
        return Message::info("The person who installed Linchpin must connect the licence before you can activate or renew a plugin.").to_string();
    }
    let about = match module {
        Module::ExternalPlugins => "",
        Module::Draft => "<p>Draft has its own licence. It does not need External Plugins.</p>",
    };
    format!(
        "<section class=\"card\" aria-labelledby=\"h-{prefix}activation\"><h2 id=\"h-{prefix}activation\">Activate or renew {name}</h2>{about}\
         <form method=\"post\" action=\"{action}/activate\">{code}\
         <p>{activate_or_renew}</p></form>\
         <form method=\"post\" action=\"{action}/receipt\"><p>{get_the_current_receipt}</p></form>\
         <p>Get the current receipt after a lost answer. It does not renew the term. Retrying the same code also returns the current receipt without adding time.</p></section>",
        code = field(
            &format!("{prefix}activation-code"),
            "Activation code",
            &format!(
                "<input id=\"{prefix}activation-code\" name=\"code\" type=\"text\" required maxlength=\"256\" autocomplete=\"off\" spellcheck=\"false\">"
            ),
            ""
        ),
        activate_or_renew = Button::main("Activate or renew").submit(),
        get_the_current_receipt = Button::soft("Get the current receipt").submit()
    )
}

async fn activate_module(State(s): State<AppState>, headers: HeaderMap, form: Submitted<Vec<(String, String)>>) -> Page {
    module_action(s, headers, form, Module::ExternalPlugins, false).await
}

async fn fetch_module(State(s): State<AppState>, headers: HeaderMap, form: Submitted<Vec<(String, String)>>) -> Page {
    module_action(s, headers, form, Module::ExternalPlugins, true).await
}

async fn activate_draft(State(s): State<AppState>, headers: HeaderMap, form: Submitted<Vec<(String, String)>>) -> Page {
    module_action(s, headers, form, Module::Draft, false).await
}

async fn fetch_draft(State(s): State<AppState>, headers: HeaderMap, form: Submitted<Vec<(String, String)>>) -> Page {
    module_action(s, headers, form, Module::Draft, true).await
}

async fn module_action(s: AppState, headers: HeaderMap, submitted: Submitted<Vec<(String, String)>>, module: Module, fetch: bool) -> Page {
    let admin = Admin::open(&s, headers, "External Plugins", true).await?;
    let Some(licence) = s.licence.as_ref() else {
        return Ok(admin.respond(StatusCode::SERVICE_UNAVAILABLE, admin.title, &activation_controls(false, module)));
    };
    let values = admin.form(submitted)?;
    let code = match (fetch, values.as_slice()) {
        (true, []) => None,
        (false, [(name, code)]) if name == "code" => Some(code.trim().to_owned()),
        _ => return Err(admin.stop(StatusCode::BAD_REQUEST, "The form was not accepted.")),
    };
    if code
        .as_ref()
        .is_some_and(|code| code.is_empty() || code.len() > 256 || !code.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b' ' | b'-')))
    {
        return Err(admin.stop(StatusCode::BAD_REQUEST, "Enter a valid activation code."));
    }
    let inventory = admin.or_stop(admin.inventory().await)?;
    if module == Module::Draft && inventory.draft().is_none() {
        return Err(admin.stop(StatusCode::NOT_FOUND, "Draft is not set up on this server. Nothing was changed."));
    }
    let path = match module {
        Module::ExternalPlugins => RECEIPT,
        Module::Draft => DRAFT_RECEIPT,
    };
    // The service must accept this administrator for the install itself before a code is spent.
    admin.or_stop(admin.send(Op::Read, Method::Get, path.to_owned(), vec![]).await)?;
    let authority = licence.authority.clone();
    let result = tokio::task::spawn_blocking(move || match code {
        Some(code) => authority.activate_module(module, &code),
        None => authority.fetch_module(module),
    })
    .await
    .unwrap_or(Err(LicenceError::Unavailable));
    let (status, message) = match result {
        Ok(receipt) => install_receipt(&admin, module, path, &receipt.receipt, fetch).await,
        Err(error) => licence_refused(error, fetch),
    };
    let current = admin.inventory().await.unwrap_or_else(|_| Inventory {
        activation: Activation::Unavailable,
        packages: inventory.packages,
        apps: inventory.apps.into_iter().map(|app| App { activation: Activation::Unavailable, ..app }).collect(),
    });
    let notice = Message::info(&html_escape(message)).focused().to_string();
    installed_page(&admin, &current, true, status, &notice).await
}

/// Sends the receipt to the plugin service. The result is the status and the message for the administrator.
async fn install_receipt(admin: &Admin, module: Module, path: &str, receipt: &str, fetch: bool) -> (StatusCode, &'static str) {
    let request = json_request(Method::Put, path, json!({"receipt": receipt}).to_string().into_bytes());
    let installed = deliver(&admin.plugins.exchange, &admin.plugins.forward, &admin.session, request).await;
    if module == Module::ExternalPlugins {
        admin.plugins.not_activated.install_sent(matches!(&installed, Ok(reply) if reply.status == 204));
    }
    match installed {
        Ok(Reply { status: 204, ref body }) if body.is_empty() => {
            let message = match module {
                Module::ExternalPlugins => "The current receipt was installed. External Plugins is active.",
                Module::Draft => "The current receipt was installed. Draft is active.",
            };
            (StatusCode::OK, message)
        }
        // A definite refusal repeats until the operator corrects the configuration.
        Ok(Reply { status: 400 | 409, ref body }) if matches!(error_code(body).as_deref(), Some("invalid_input" | "rejected")) => (
            StatusCode::SERVICE_UNAVAILABLE,
            if fetch {
                "The plugin service refused the receipt. The installed receipt was not changed. Ask the person who installed Linchpin to check the deployment ID and the receipt keys."
            } else {
                "The licensing service accepted the code, but the plugin service refused the receipt. The installed receipt was not changed. Ask the person who installed Linchpin to check the deployment ID and the receipt keys. Do not use a new code. Use Get the current receipt after the correction."
            },
        ),
        _ => (
            StatusCode::SERVICE_UNAVAILABLE,
            if fetch {
                "The licensing service returned a receipt. Its install is not confirmed. Use Get the current receipt to try the install again."
            } else {
                "The licensing service accepted the code and returned a receipt. Its install is not confirmed. Use Get the current receipt to finish."
            },
        ),
    }
}

/// The status and the message when the licensing service gave no receipt.
fn licence_refused(error: LicenceError, fetch: bool) -> (StatusCode, &'static str) {
    match error {
        LicenceError::CodeRefused => (
            StatusCode::FORBIDDEN,
            "The activation code or the deployment credential was refused. Check the code, or ask the person who installed Linchpin to check the linked credential.",
        ),
        LicenceError::NotLinked | LicenceError::CredentialMismatch => (
            StatusCode::FORBIDDEN,
            "This deployment has no linked receipt, or its credential was refused. Ask the person who installed Linchpin to check its enrolment.",
        ),
        LicenceError::NotRenewable => {
            (StatusCode::CONFLICT, "Renewal would exceed the five-year term limit. Use Get the current receipt, or contact support.")
        }
        LicenceError::RateLimited => (StatusCode::TOO_MANY_REQUESTS, "Too many requests. Wait a moment, then try again."),
        LicenceError::Unavailable => (
            StatusCode::SERVICE_UNAVAILABLE,
            if fetch {
                "The licensing service is unavailable, or its answer was lost. Use Get the current receipt to try again."
            } else {
                "The licensing service did not return a usable answer. The code may already be used. Use Get the current receipt before you try a new code."
            },
        ),
    }
}

/// The audit list as a file. It stays available without an active module.
async fn audit(State(s): State<AppState>, headers: HeaderMap) -> Page {
    let admin = Admin::open(&s, headers, "Audit list", false).await?;
    let events: Value = admin.or_stop(admin.read("/management/v1/audit".to_owned()).await)?;
    let file = [
        (header::CONTENT_TYPE, "application/json"),
        (header::CONTENT_DISPOSITION, "attachment; filename=\"external-plugins-audit.json\""),
        (header::CACHE_CONTROL, "no-store"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    ];
    Ok((file, events.to_string()).into_response())
}

/// The catalogue list. A failure never hides the uploads.
fn catalogue_section(catalogue: Option<&Result<Arc<Index>, Unavailable>>, inventory: &Inventory) -> String {
    let content = match catalogue {
        None => "<p>The Linchpin catalogue is not configured. You can upload a private plugin.</p>".to_owned(),
        Some(Err(Unavailable)) => {
            Message::info("The Linchpin catalogue is not available now. Installed plugins and private uploads continue to work.").to_string()
        }
        Some(Ok(index)) if index.entries().is_empty() => empty("The catalogue has no plugins."),
        Some(Ok(index)) => {
            let rows = index.entries().iter().map(|entry| {
                let (package, digest) = (entry.manifest.id(), &entry.digest);
                let (label, version) = (html_escape(entry.manifest.label()), html_escape(entry.manifest.version()));
                let known = inventory.packages.iter().find(|known| known.package == package && known.digest == *digest);
                let next = match known {
                    Some(known) => format!(
                        "<a href=\"{PACKAGES}/{package}/versions/{digest}\">Review this version</a> <span class=\"status\">{}</span>",
                        known.state.label()
                    ),
                    None if inventory.activation == Activation::Active => format!(
                        "<form method=\"post\" action=\"{CATALOGUE_ADD}\" data-guard><input type=\"hidden\" name=\"digest\" value=\"{digest}\">\
                         {add_for_review}</form>",
                        add_for_review = Button::soft("Add for review").submit().named(&format!(
                            "Add for review: {}, version {}",
                            entry.manifest.label(),
                            entry.manifest.version()
                        ))
                    ),
                    None => String::new(),
                };
                format!("<li><strong>{label}</strong> ({package}), version {version}, digest <code>{digest}</code> {next}</li>")
            });
            format!("<p>A catalogue entry is not an approval. Review each version before you approve it.</p><ul>{}</ul>", rows.collect::<String>())
        }
    };
    format!("<section class=\"card\" aria-labelledby=\"h-catalogue\"><h2 id=\"h-catalogue\">Linchpin catalogue</h2>{content}</section>")
}

/// Draft comes with Linchpin, so it is not an upload or a catalogue entry.
async fn draft_section(admin: &Admin, inventory: &Inventory) -> String {
    let Some(licence) = inventory.draft() else { return String::new() };
    let package = AppPlugin::Draft.package_id();
    let installed = inventory.installed(package);
    let content = match (admin.new_draft(inventory).await, installed) {
        (Some((digest, detail)), _) => format!(
            "<ul><li><a href=\"{PACKAGES}/{package}/versions/{digest}\">{}</a> ({package}), version {}, digest <code>{digest}</code> \
             <span class=\"status\">{}</span></li></ul>",
            html_escape(detail.manifest.label()),
            html_escape(detail.manifest.version()),
            if installed.is_some() { "New version" } else { detail.state.label() }
        ),
        (None, Some(_)) => format!("<p>Draft is installed. <a href=\"{PACKAGES}/{package}\">Open Draft</a></p>"),
        (None, None) => {
            Message::info("Draft cannot be installed now. Ask the person who installed Linchpin to check Draft on the server.").to_string()
        }
    };
    let notice = if installed.is_some() { String::new() } else { draft_notice(licence, false, false) };
    format!(
        "<section class=\"card\" aria-labelledby=\"h-draft\"><h2 id=\"h-draft\">Draft</h2>\
         <p>Draft comes with Linchpin. Staff use it to prepare court documents.</p>{notice}{content}</section>"
    )
}

async fn available(State(s): State<AppState>, headers: HeaderMap) -> Page {
    let admin = Admin::open(&s, headers, "Available plugins", false).await?;
    let inventory = admin.or_stop(admin.inventory().await)?;
    let rows = inventory
        .packages
        .iter()
        .filter(|entry| !entry.state.installed() && !is_draft(&entry.package))
        .map(|entry| {
            format!(
                "<li><a href=\"{PACKAGES}/{package}/versions/{digest}\">{package}, digest <code>{digest}</code></a> <span class=\"status\">{}</span></li>",
                entry.state.label(),
                package = entry.package,
                digest = entry.digest,
            )
        })
        .collect::<String>();
    let list = if rows.is_empty() { "<p>No uploaded versions are waiting.</p>".to_owned() } else { format!("<ul>{rows}</ul>") };
    let upload = if inventory.activation == Activation::Active { format!("<p><a href=\"{UPLOAD}\">Upload a plugin</a></p>") } else { String::new() };
    Ok(admin.show(&format!(
        "{}{}{}{upload}\
         <section class=\"card\" aria-labelledby=\"h-available\"><h2 id=\"h-available\">Uploaded versions</h2>{list}</section>",
        inventory.activation.notice(),
        draft_section(&admin, &inventory).await,
        catalogue_section(admin.catalogue().await.as_ref(), &inventory)
    )))
}

// ── upload ───────────────────────────────────────────────────────────────────

async fn upload_form(State(s): State<AppState>, headers: HeaderMap) -> Page {
    let admin = Admin::open(&s, headers, "Upload a plugin", false).await?;
    let inventory = admin.or_stop(admin.inventory().await)?;
    if inventory.activation != Activation::Active {
        return Ok(admin.show(&inventory.activation.notice()));
    }
    Ok(admin.show(&format!(
        "<form method=\"post\" action=\"{UPLOAD}\" data-guard>{field}\
         <p>{upload_and_review}</p></form>", field = field("manifest", "Manifest (JSON, maximum 32 KiB)", "<textarea id=\"manifest\" name=\"manifest\" rows=\"16\" spellcheck=\"false\" aria-describedby=\"manifest-hint\" required></textarea>", "<p id=\"manifest-hint\" class=\"muted\">The digest is calculated from the pasted text, with one line feed at each line end. Compare it with the publisher's digest on the review page.</p>"), upload_and_review = Button::main("Upload and review").submit())))
}

#[derive(Deserialize)]
struct UploadForm {
    manifest: String,
}

async fn upload(State(s): State<AppState>, headers: HeaderMap, form: Submitted<UploadForm>) -> Page {
    let admin = Admin::open(&s, headers, "Upload a plugin", true).await?;
    // Browsers change each line end in a text area to CRLF, which would change the digest.
    let manifest = admin.form(form)?.manifest.replace("\r\n", "\n");
    if manifest.len() > MAX_MANIFEST {
        return Err(admin.stop(StatusCode::PAYLOAD_TOO_LARGE, "The manifest is larger than 32 KiB. Nothing was uploaded."));
    }
    let uploaded = store(&admin, manifest).await?;
    Ok(uploaded_page(&admin, &uploaded))
}

#[derive(Deserialize)]
struct Uploaded {
    package: String,
    digest: String,
}

/// Sends the exact manifest text to the service.
async fn store(admin: &Admin, manifest: String) -> Result<Uploaded, Stop> {
    let body = admin.or_stop(admin.send(Op::Upload, Method::Post, SERVICE.to_owned(), manifest.into_bytes()).await)?;
    serde_json::from_slice::<Uploaded>(&body)
        .ok()
        .filter(|uploaded| valid_id(&uploaded.package) && valid_digest(&uploaded.digest))
        .ok_or_else(|| admin.fail(Op::Upload.unexpected()))
}

fn uploaded_page(admin: &Admin, Uploaded { package, digest }: &Uploaded) -> Response {
    admin.show(&format!(
        "{message}<p>Digest: <code>{digest}</code></p>\
         <p><a href=\"{PACKAGES}/{package}/versions/{digest}\">Review this version</a></p>",
        message = Message::info(&format!("Uploaded {package}. Uploading does not approve or install a version."))
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CatalogueForm {
    digest: String,
}

/// Uploads one catalogue version. The browser sends only its digest, never manifest text.
async fn catalogue_add(State(s): State<AppState>, headers: HeaderMap, form: Submitted<CatalogueForm>) -> Page {
    let admin = Admin::open(&s, headers, "Available plugins", true).await?;
    let digest = admin.form(form)?.digest;
    if !valid_digest(&digest) {
        return Err(admin.stop(StatusCode::BAD_REQUEST, "The form was not accepted. Nothing was changed."));
    }
    let index = match admin.catalogue().await {
        Some(Ok(index)) => index,
        Some(Err(Unavailable)) => {
            return Err(admin.stop(StatusCode::SERVICE_UNAVAILABLE, "The Linchpin catalogue is not available now. Nothing was changed."));
        }
        None => return Err(admin.stop(StatusCode::SERVICE_UNAVAILABLE, "The Linchpin catalogue is not configured. Nothing was changed.")),
    };
    let Some(entry) = index.find(&digest) else {
        return Err(admin.stop(StatusCode::NOT_FOUND, "That version is not in the current catalogue. Nothing was changed."));
    };
    let uploaded = store(&admin, entry.text.clone()).await?;
    if uploaded.package != entry.manifest.id() || uploaded.digest != entry.digest {
        return Err(admin.fail(Op::Upload.unexpected()));
    }
    Ok(uploaded_page(&admin, &uploaded))
}

// ── review, approval and enable ──────────────────────────────────────────────

struct Review {
    activation: Activation,
    /// The service accepts an approval and an enable.
    can_change: bool,
    installed: Option<String>,
    detail: Detail,
}

async fn read_review(admin: &Admin, package: &str, digest: &str) -> Result<Review, Stop> {
    let inventory = admin.or_stop(admin.inventory().await)?;
    admin.require(!is_draft(package) || inventory.draft().is_some())?;
    let detail = admin.or_stop(admin.detail(package, digest).await)?;
    let activation = inventory.licence(package);
    let installed = inventory.installed(package);
    // Staff need the new version to open their drafts, so an enabled Draft can be updated without a current licence.
    let can_change = activation == Activation::Active || (is_draft(package) && installed.is_some_and(|entry| entry.state == InstallState::Ready));
    Ok(Review { activation, can_change, installed: installed.map(|entry| entry.digest.clone()), detail })
}

impl Review {
    fn notice(&self) -> String {
        match self.detail.manifest {
            Shown::Plugin(_) => self.activation.notice(),
            Shown::App(_) => draft_notice(self.activation, self.installed.is_some(), self.detail.draft_opens()),
        }
    }

    /// The destination that an approval can name, or why there is none. Draft has no destination.
    fn approvable(&self) -> Result<&str, &'static str> {
        let Shown::Plugin(manifest) = &self.detail.manifest else { return Ok("") };
        if matches!(manifest.backend(), Backend::Container { .. }) {
            return Err("This version needs a container. This server cannot run plugin containers yet, so you cannot approve it.");
        }
        self.detail.destination.as_deref().ok_or(
            "No destination is configured for this package. The person who installed Linchpin must configure it on the server before you can approve this version.",
        )
    }
}

fn approve_target(package: &str, digest: &str, destination: &str) -> String {
    format!("{package}:{digest}:{destination}")
}

fn installed_link(package: &str) -> String {
    format!("<p><a href=\"{PACKAGES}/{package}\">Open the installed package</a></p>")
}

fn enable_form(package: &str, digest: &str, installed: Option<&str>) -> String {
    let replaces = installed.filter(|current| *current != digest).map_or(String::new(), |current| {
        let kept = if is_draft(package) { "Drafts" } else { "Saved keys" };
        format!("<p>Another version is installed, digest <code>{current}</code>. This version replaces it. {kept} and staff access are kept.</p>")
    });
    format!(
        "{replaces}<form method=\"post\" action=\"{PACKAGES}/{package}/versions/{digest}/enable\"><p>{enable_this_version}</p></form>",
        enable_this_version = Button::main("Enable this version").submit()
    )
}

fn list(items: impl IntoIterator<Item = String>) -> String {
    let items = items.into_iter().map(|item| format!("<li>{}</li>", html_escape(&item))).collect::<String>();
    if items.is_empty() { "<p>None</p>".to_owned() } else { format!("<ul>{items}</ul>") }
}

/// Where this exact version comes from.
async fn source(admin: &Admin, package: &str, digest: &str) -> &'static str {
    if is_draft(package) {
        return "Source: made and signed by Linchpin. It comes with your version of Linchpin. This is not an approval.";
    }
    match admin.catalogue().await {
        Some(Ok(index)) if index.find(digest).is_some() => "Source: signed Linchpin catalogue. This is not an approval.",
        Some(Err(Unavailable)) => "Source: not known. The Linchpin catalogue could not be checked.",
        Some(Ok(_)) | None => "Publisher: private upload. Not reviewed by Linchpin.",
    }
}

/// No keys, destination or actions: Draft has none.
const DRAFT_ABOUT: &str = "<h3>What Draft does</h3><p>Staff use Draft to prepare court documents in the browser. Drafts are saved on your firm's Linchpin server.</p>\
     <h3>Who can use Draft</h3><p>No staff have access by default. After you enable Draft, you choose the staff who can use it.</p>";

/// What an approval of this plugin allows.
fn plugin_about(detail: &Detail, manifest: &Manifest) -> String {
    let actions = manifest.actions().iter().map(|action| {
        let effect = match action.effect() {
            Effect::Read => "reads data",
            Effect::Write => "changes data",
        };
        let inputs = if action.inputs().is_empty() { "none".to_owned() } else { action.inputs().join(", ") };
        format!("{}: {effect}. Operation: {}. Inputs: {inputs}.", action.id(), action.operation())
    });
    let (hosts, image) = match manifest.backend() {
        Backend::Existing { .. } => (vec![], String::new()),
        Backend::Container { image, egress, .. } => (egress.clone(), format!("<p>Image: <code>{}</code></p>", html_escape(image))),
    };
    let keys =
        detail.secrets().iter().map(|secret| format!("{} ({}), {}", secret.label, secret.id, if secret.required { "required" } else { "optional" }));
    format!(
        "<p>Destination: {}</p>{image}<h3>Actions</h3>{}<h3>Internet hosts</h3>{}<h3>Link hosts</h3>{}<h3>Keys</h3>{}",
        detail.destination.as_deref().map_or("not configured".to_owned(), html_escape),
        list(actions),
        list(hosts),
        list(manifest.link_hosts().iter().cloned()),
        list(keys),
    )
}

fn review_body(admin: &Admin, package: &str, digest: &str, review: &Review, source: &str) -> String {
    let detail = &review.detail;
    let approval = match (detail.approval_current, detail.state) {
        (true, _) if is_draft(package) => "Approved.",
        (false, _) if is_draft(package) => "Not approved.",
        (true, _) => "Approved for the destination on this page.",
        (false, InstallState::Uploaded) => "Not approved.",
        (false, _) => "Not approved for the current configuration.",
    };
    let state = match detail.state {
        InstallState::Ready | InstallState::Disabled if detail.uninstall_pending => "Uninstall not finished.",
        InstallState::Ready => "Installed and enabled.",
        InstallState::Disabled => "Installed and disabled.",
        InstallState::Removed => "Uninstalled.",
        InstallState::Uploaded | InstallState::Approved => "Not installed.",
        InstallState::Unknown => "Unknown state.",
    };
    let about = match &detail.manifest {
        Shown::Plugin(manifest) => plugin_about(detail, manifest),
        Shown::App(_) => DRAFT_ABOUT.to_owned(),
    };
    let next = if detail.uninstall_pending {
        format!("{message}{}", installed_link(package), message = Message::info(UNINSTALL_PENDING))
    } else if !review.can_change {
        String::new()
    } else if detail.approval_current {
        if detail.state == InstallState::Ready { String::new() } else { enable_form(package, digest, review.installed.as_deref()) }
    } else {
        match review.approvable() {
            Err(reason) => Message::info(reason).to_string(),
            Ok(destination) => match admin.mint("plugin-approve", &approve_target(package, digest, destination)) {
                Some(token) => confirm_form(
                    &format!("{PACKAGES}/{package}/versions/{digest}/approve"),
                    &format!("<input type=\"hidden\" name=\"destination\" value=\"{}\">", html_escape(destination)),
                    &token,
                    "Approve this version",
                    AVAILABLE,
                ),
                None => alert("Approval cannot start now. Load this page again."),
            },
        }
    };
    let package_link = if detail.state.installed() && !detail.uninstall_pending { installed_link(package) } else { String::new() };
    format!(
        "{}<section class=\"card\" aria-labelledby=\"h-review\"><h2 id=\"h-review\">{}</h2>\
         <p>{source}</p>\
         <p>Package: {package}. Version: {}.</p><p>Digest: <code>{digest}</code></p>\
         <p>State: {state} {approval}</p>{about}{next}{package_link}</section>",
        review.notice(),
        html_escape(detail.manifest.label()),
        html_escape(detail.manifest.version()),
    )
}

async fn review(State(s): State<AppState>, headers: HeaderMap, Path((package, digest)): Path<(String, String)>) -> Page {
    let admin = Admin::open(&s, headers, "Review a plugin", false).await?;
    admin.require(valid_id(&package) && valid_digest(&digest))?;
    let review = read_review(&admin, &package, &digest).await?;
    let source = source(&admin, &package, &digest).await;
    Ok(admin.show(&review_body(&admin, &package, &digest, &review, source)))
}

#[derive(Deserialize)]
struct ApproveForm {
    confirm: Option<String>,
    destination: String,
}

/// The approval names exactly what the review page showed. The service checks it again.
fn approval(manifest: &Shown, digest: &str, destination: &str) -> Value {
    let manifest = match manifest {
        Shown::Plugin(manifest) => manifest,
        Shown::App(app) => return json!({"schema": 1, "type": "app", "package_id": app.id, "manifest_sha256": digest}),
    };
    let Backend::Existing { secrets } = manifest.backend() else { return Value::Null };
    json!({
        "schema": 1,
        "package_id": manifest.id(),
        "manifest_sha256": digest,
        "grants": manifest.actions().iter().map(|action| json!({
            "action": action.id(),
            "operation": action.operation(),
            "inputs": action.inputs(),
            "effect": match action.effect() { Effect::Read => "read", Effect::Write => "write" },
        })).collect::<Vec<_>>(),
        "backend": {"type": "existing", "destination": destination},
        "egress": [],
        "link_hosts": manifest.link_hosts(),
        "key_ids": secrets.iter().map(|secret| secret.id.as_str()).collect::<Vec<_>>(),
    })
}

async fn approve(
    State(s): State<AppState>,
    headers: HeaderMap,
    Path((package, digest)): Path<(String, String)>,
    form: Submitted<ApproveForm>,
) -> Page {
    let admin = Admin::open(&s, headers, "Review a plugin", true).await?;
    admin.require(valid_id(&package) && valid_digest(&digest))?;
    let form = admin.form(form)?;
    let review = read_review(&admin, &package, &digest).await?;
    if !review.can_change {
        return Ok(admin.respond(StatusCode::SERVICE_UNAVAILABLE, admin.title, &review.notice()));
    }
    if review.detail.uninstall_pending {
        return Err(admin.stop(StatusCode::CONFLICT, UNINSTALL_PENDING));
    }
    if review.approvable() != Ok(form.destination.as_str()) {
        let body = format!(
            "{}{}",
            alert("The destination changed after you opened the review. Nothing was approved. Review this version again."),
            review_body(&admin, &package, &digest, &review, source(&admin, &package, &digest).await)
        );
        return Ok(admin.respond(StatusCode::CONFLICT, admin.title, &body));
    }
    admin.spend(form.confirm.as_deref(), "plugin-approve", &approve_target(&package, &digest, &form.destination))?;
    let body = approval(&review.detail.manifest, &digest, &form.destination).to_string().into_bytes();
    admin.or_stop(admin.send(Op::Approve, Method::Put, format!("{SERVICE}/{package}/{digest}/approval"), body).await)?;
    let next = if review.detail.state == InstallState::Ready {
        installed_link(&package)
    } else {
        format!("<p>It is not enabled yet.</p>{}", enable_form(&package, &digest, review.installed.as_deref()))
    };
    Ok(admin.show(&format!("{message}{next}", message = Message::info(&format!("Approved {package}, digest <code>{digest}</code>.")))))
}

/// The service refuses a version without a current approval, so this page does not repeat that check.
async fn enable(State(s): State<AppState>, headers: HeaderMap, Path((package, digest)): Path<(String, String)>) -> Page {
    let admin = Admin::open(&s, headers, "Enable a plugin", true).await?;
    admin.require(valid_id(&package) && valid_digest(&digest))?;
    admin.or_stop(admin.send(Op::Enable, Method::Post, format!("{SERVICE}/{package}/{digest}/enable"), vec![]).await)?;
    let message = if is_draft(&package) {
        "Enabled. Choose the staff who can use Draft on the Draft page."
    } else {
        "Enabled. Add the keys and give staff access on the package page."
    };
    Ok(done(&admin, &package, message))
}

fn done(admin: &Admin, package: &str, message: &str) -> Response {
    admin.show(&format!("{}<p><a href=\"{PACKAGES}/{package}\">Open {package}</a></p>", Message::good(&html_escape(message))))
}

// ── package page ─────────────────────────────────────────────────────────────

async fn package_page(State(s): State<AppState>, headers: HeaderMap, Path(package): Path<String>) -> Page {
    let admin = Admin::open(&s, headers, "Plugin", false).await?;
    admin.require(valid_id(&package))?;
    let inventory = admin.or_stop(admin.inventory().await)?;
    let known = !is_draft(&package) || inventory.draft().is_some();
    let Some(entry) = inventory.installed(&package).filter(|_| known) else {
        let body = format!("{}<p><a href=\"{AVAILABLE}\">See the uploaded versions</a></p>", alert("That package is not installed."));
        return Ok(admin.respond(StatusCode::NOT_FOUND, admin.title, &body));
    };
    let digest = &entry.digest;
    let draft = is_draft(&package);
    let licence = inventory.licence(&package);
    let detail = admin.detail(&package, digest).await.ok();
    let new_version = if draft && detail.is_none() { admin.new_draft(&inventory).await } else { None };
    let newer = new_version.as_ref().map(|(_, detail)| detail);
    let pending = detail.as_ref().or(newer).is_some_and(|detail| detail.uninstall_pending);
    // Only a repeated uninstall can finish an uninstall, so nothing new is offered.
    let active = licence == Activation::Active && !pending;
    let keys = if draft { None } else { admin.keys(&package).await.ok() };
    let access = admin.staff_with_access(&package).await.ok();
    let members = admin.member_list().await;

    let about = package_about(&package, detail.as_ref(), new_version.as_ref(), pending);
    let review_link = if draft && detail.is_none() {
        String::new()
    } else {
        format!("<p><a href=\"{PACKAGES}/{package}/versions/{digest}\">Review this version</a></p>")
    };
    let actions = package_actions(&package, entry, licence, detail.as_ref(), pending);
    let keys_card = if draft {
        String::new()
    } else {
        let content = if pending {
            "<p>Uninstall the plugin again to delete its saved keys.</p>".to_owned()
        } else {
            keys_section(&package, active, detail.as_ref(), keys.as_deref())
        };
        format!("<section class=\"card\" aria-labelledby=\"h-keys\"><h2 id=\"h-keys\">Keys</h2>{content}</section>")
    };
    let heading = detail.as_ref().or(newer).map_or(package.as_str(), |detail| detail.manifest.label());
    let body = format!(
        "{}<section class=\"card\" aria-labelledby=\"h-state\"><h2 id=\"h-state\">State</h2><p>Status: <strong>{}</strong></p>\
         <p>Package: {package}. Digest: <code>{digest}</code></p>{about}{review_link}{actions}</section>\
         {keys_card}\
         <section class=\"card\" aria-labelledby=\"h-access\"><h2 id=\"h-access\">Staff access</h2>{}</section>",
        if draft { draft_notice(licence, true, detail.as_ref().is_some_and(Detail::draft_opens)) } else { licence.notice() },
        if draft {
            draft_status(licence, entry.state, detail.as_ref(), newer)
        } else {
            installed_status(licence, entry.state, detail.as_ref(), keys.as_deref())
        },
        access_section(&package, active, access.as_deref(), members.as_deref()),
    );
    Ok(admin.respond(StatusCode::OK, heading, &body))
}

/// The version of the installed package, or why it is not known.
fn package_about(package: &str, detail: Option<&Detail>, new_version: Option<&(String, Detail)>, pending: bool) -> String {
    match detail {
        Some(detail) if is_draft(package) => format!("<p>Version: {}.</p>", html_escape(detail.manifest.version())),
        Some(detail) => format!(
            "<p>Version: {}. Destination: {}.</p>",
            html_escape(detail.manifest.version()),
            detail.destination.as_deref().map_or("not configured".to_owned(), html_escape)
        ),
        None if pending => String::new(),
        None => match new_version {
            Some((new, detail)) => format!(
                "{}<p><a href=\"{PACKAGES}/{package}/versions/{new}\">Review the new version</a></p>",
                Message::info(&format!(
                    "Linchpin was updated and has a new version of Draft. Staff cannot open drafts until you approve and enable version {}. Drafts and staff access are kept.",
                    html_escape(detail.manifest.version())
                ))
            ),
            None => alert("The package details could not be read. Load the page again."),
        },
    }
}

/// The changes that this package can have now, and what each problem means for staff.
fn package_actions(package: &str, entry: &Entry, licence: Activation, detail: Option<&Detail>, pending: bool) -> String {
    let current = detail.is_some_and(|detail| detail.approval_current);
    let mut actions = String::new();
    if pending {
        actions.push_str("<p>An uninstall started and did not finish. Staff cannot use this plugin. Uninstall it again to finish.</p>");
    }
    if detail.is_some() && !current {
        actions.push_str("<p>This version is not approved for the current configuration. Staff cannot use it. Review this version again.</p>");
    }
    if is_draft(package) && licence != Activation::Active && detail.is_some_and(Detail::draft_opens) {
        actions.push_str(
            "<p>If you disable or uninstall Draft now, staff cannot open their drafts. You need a current licence to enable or install Draft again.</p>",
        );
    }
    if entry.state == InstallState::Ready {
        actions.push_str(&format!(
            "<form method=\"post\" action=\"{PACKAGES}/{package}/disable\"><p>{disable}</p></form>",
            disable = Button::danger("Disable").submit()
        ));
    } else if licence == Activation::Active && !pending && current {
        actions.push_str(&enable_form(package, &entry.digest, None));
    }
    actions.push_str(&format!(
        "<form method=\"post\" action=\"{PACKAGES}/{package}/uninstall\"><p>{uninstall}</p></form>",
        uninstall = Button::danger("Uninstall").submit()
    ));
    actions
}

fn keys_section(package: &str, active: bool, detail: Option<&Detail>, keys: Option<&[Key]>) -> String {
    let Some(keys) = keys else { return alert("The key status could not be read. Load the page again.") };
    if keys.is_empty() {
        return empty("This plugin does not use keys.");
    }
    let rows = keys
        .iter()
        .map(|key| {
            let id = &key.id;
            let declared = detail.and_then(|detail| detail.secrets().iter().find(|secret| secret.id == *id));
            let words = declared.map_or(id.as_str(), |secret| secret.label.as_str());
            let label = html_escape(words);
            let need = declared.map_or("", |secret| if secret.required { ", required" } else { ", optional" });
            let status = match key.status {
                KeyStatus::Configured => "Configured",
                KeyStatus::Missing => "Missing",
                KeyStatus::Incomplete => "Not finished",
            };
            let help = match key.status {
                KeyStatus::Incomplete if active => {
                    "<p>The last key change did not finish. Save or delete the key again, or uninstall the plugin.</p>"
                }
                KeyStatus::Incomplete => "<p>The last key change did not finish. Delete the key again, or uninstall the plugin.</p>",
                _ => "",
            };
            let save = if active {
                format!(
                    "<form method=\"post\" action=\"{PACKAGES}/{package}/keys/{id}\" data-guard>{field}<p>{save_label}</p></form>",
                    field = field(
                        &format!("key-{id}"),
                        &format!("New key for {label}"),
                        &format!("<input id=\"key-{id}\" name=\"value\" type=\"password\" autocomplete=\"off\" maxlength=\"4096\" required>"),
                        ""
                    ),
                    save_label = Button::soft(&format!("Save {words}")).submit()
                )
            } else {
                String::new()
            };
            let delete = if key.status == KeyStatus::Missing {
                String::new()
            } else {
                format!(
                    "<form method=\"post\" action=\"{PACKAGES}/{package}/keys/{id}/delete\"><p>{delete_label}</p></form>",
                    delete_label = Button::danger(&format!("Delete {words}")).submit()
                )
            };
            format!("<li>{label} ({id}{need}) <span class=\"status\">{status}</span>{help}{save}{delete}</li>")
        })
        .collect::<String>();
    format!("<p>A saved key is never shown again.</p><ul>{rows}</ul>")
}

fn access_section(package: &str, active: bool, access: Option<&[String]>, members: Option<&[Member]>) -> String {
    let Some(access) = access else { return alert("The staff access list could not be read. Load the page again.") };
    let row = |id: &str, name: &str, granted: bool| {
        let (status, change) = if granted { ("Has access", "Remove access for") } else { ("No access", "Give access to") };
        let form = if granted || active {
            format!(
                "<form method=\"post\" action=\"{PACKAGES}/{package}/access\"><input type=\"hidden\" name=\"staff\" value=\"{id}\">\
                 <input type=\"hidden\" name=\"allow\" value=\"{}\"><p>{change_name}</p></form>",
                !granted,
                change_name = Button::soft(&format!("{change} {name}")).submit()
            )
        } else {
            String::new()
        };
        format!("<li>{} <span class=\"status\">{status}</span>{form}</li>", html_escape(name))
    };
    let mut rows = String::new();
    for member in members.unwrap_or_default().iter().filter(|member| valid_staff(&member.id)) {
        let granted = access.contains(&member.id);
        // A disabled member cannot use a plugin. Show the member only to remove access.
        if granted || member.active {
            rows.push_str(&row(&member.id, &format!("{} ({})", member.display_name, member.email), granted));
        }
    }
    // A removed member can still have saved access.
    for id in access.iter().filter(|id| !members.unwrap_or_default().iter().any(|member| member.id == **id)) {
        rows.push_str(&row(id, &format!("staff ID {id}"), true));
    }
    let note = if members.is_none() { alert("The member list could not be read. Only staff IDs that have access are shown.") } else { String::new() };
    let list = if rows.is_empty() { empty("No staff have access.") } else { format!("<ul>{rows}</ul>") };
    format!("{note}{list}")
}

// ── package changes ──────────────────────────────────────────────────────────

async fn disable(State(s): State<AppState>, headers: HeaderMap, Path(package): Path<String>) -> Page {
    let admin = Admin::open(&s, headers, "Disable a plugin", true).await?;
    admin.require(valid_id(&package))?;
    admin.or_stop(admin.send(Op::Disable, Method::Post, format!("{SERVICE}/{package}/disable"), vec![]).await)?;
    let message = if is_draft(&package) {
        "Disabled. Staff cannot open Draft now. Drafts, approval and staff access are kept."
    } else {
        "Disabled. Keys, approval and staff access are kept."
    };
    Ok(done(&admin, &package, message))
}

/// The page between a request to delete something and the change itself.
fn confirm_page(admin: &Admin, action: &str, target: &str, question: &str, submit: &str, button: &str, package: &str) -> Page {
    let token = admin
        .mint(action, target)
        .ok_or_else(|| admin.stop(StatusCode::SERVICE_UNAVAILABLE, "The confirmation cannot start now. Nothing was changed. Try again."))?;
    let form = confirm_form(submit, "", &token, button, &format!("{PACKAGES}/{package}"));
    Ok(admin.show(&format!("<p>{question}</p>{form}")))
}

#[derive(Deserialize)]
struct ConfirmForm {
    confirm: Option<String>,
}

async fn uninstall_confirm(State(s): State<AppState>, headers: HeaderMap, Path(package): Path<String>) -> Page {
    let admin = Admin::open(&s, headers, "Uninstall a plugin", true).await?;
    admin.require(valid_id(&package))?;
    let (question, button) = if is_draft(&package) {
        (
            "Uninstall Draft? This removes all staff access, so staff cannot open their drafts. The drafts stay saved on your server. \
             To open them again, install Draft and give staff access again. You need a current Draft licence to do this."
                .to_owned(),
            "Uninstall Draft",
        )
    } else {
        (
            format!("Uninstall {package}? This deletes its saved keys and removes all staff access. You cannot get the keys back."),
            "Uninstall and delete saved keys",
        )
    };
    confirm_page(&admin, "plugin-uninstall", &package, &question, &format!("{PACKAGES}/{package}/uninstall/confirm"), button, &package)
}

async fn uninstall(State(s): State<AppState>, headers: HeaderMap, Path(package): Path<String>, form: Submitted<ConfirmForm>) -> Page {
    let admin = Admin::open(&s, headers, "Uninstall a plugin", true).await?;
    admin.require(valid_id(&package))?;
    admin.spend(admin.form(form)?.confirm.as_deref(), "plugin-uninstall", &package)?;
    admin.or_stop(admin.send(Op::Uninstall, Method::Post, format!("{SERVICE}/{package}/uninstall"), vec![]).await)?;
    let message = if is_draft(&package) {
        "Uninstalled Draft. All staff access was removed. The drafts stay saved on your server.".to_owned()
    } else {
        format!("Uninstalled {package}. Its saved keys and staff access were deleted.")
    };
    Ok(admin.show(&format!("{message_2}<p><a href=\"{HOME}\">See the installed plugins</a></p>", message_2 = Message::info(&message))))
}

#[derive(Deserialize)]
struct AccessForm {
    staff: String,
    allow: bool,
}

async fn access(State(s): State<AppState>, headers: HeaderMap, Path(package): Path<String>, form: Submitted<AccessForm>) -> Page {
    let admin = Admin::open(&s, headers, "Staff access", true).await?;
    admin.require(valid_id(&package))?;
    let AccessForm { staff, allow } = admin.form(form)?;
    if !valid_staff(&staff) {
        return Err(admin.stop(StatusCode::NOT_FOUND, "That staff member was not found."));
    }
    let body = json!({"allow": allow}).to_string().into_bytes();
    admin.or_stop(admin.send(Op::Access, Method::Put, format!("{SERVICE}/{package}/access/{staff}"), body).await)?;
    Ok(done(&admin, &package, if allow { "Access given." } else { "Access removed." }))
}

/// `Secret` keeps the key out of debug output and clears it on drop.
#[derive(Deserialize)]
struct KeyForm {
    value: Secret,
}

async fn key_save(State(s): State<AppState>, headers: HeaderMap, Path((package, secret)): Path<(String, String)>, form: Submitted<KeyForm>) -> Page {
    let admin = Admin::open(&s, headers, "Plugin key", true).await?;
    admin.require(valid_id(&package) && valid_id(&secret))?;
    let key = admin.form(form)?.value;
    let body = json!({"value": key.expose()}).to_string().into_bytes();
    admin.or_stop(admin.send(Op::SaveKey, Method::Put, format!("{SERVICE}/{package}/keys/{secret}"), body).await)?;
    Ok(done(&admin, &package, "Key saved. The next plugin call uses it. It is not shown again."))
}

fn key_target(package: &str, secret: &str) -> String {
    format!("{package}:{secret}")
}

async fn key_delete_confirm(State(s): State<AppState>, headers: HeaderMap, Path((package, secret)): Path<(String, String)>) -> Page {
    let admin = Admin::open(&s, headers, "Delete a plugin key", true).await?;
    admin.require(valid_id(&package) && valid_id(&secret))?;
    confirm_page(
        &admin,
        "plugin-key-delete",
        &key_target(&package, &secret),
        &format!("Delete the key {secret} of {package}? You cannot get the key back."),
        &format!("{PACKAGES}/{package}/keys/{secret}/delete/confirm"),
        "Delete the key",
        &package,
    )
}

async fn key_delete(
    State(s): State<AppState>,
    headers: HeaderMap,
    Path((package, secret)): Path<(String, String)>,
    form: Submitted<ConfirmForm>,
) -> Page {
    let admin = Admin::open(&s, headers, "Delete a plugin key", true).await?;
    admin.require(valid_id(&package) && valid_id(&secret))?;
    admin.spend(admin.form(form)?.confirm.as_deref(), "plugin-key-delete", &key_target(&package, &secret))?;
    admin.or_stop(admin.send(Op::DeleteKey, Method::Delete, format!("{SERVICE}/{package}/keys/{secret}"), vec![]).await)?;
    Ok(done(&admin, &package, "Key deleted."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_plugin_not_allowed_maps_to_bad_request_with_plain_message() {
        let fail = Op::Upload.refused(br#"{"version":2,"error":{"code":"app_plugin_not_allowed"}}"#);
        assert_eq!(fail.status, StatusCode::BAD_REQUEST);
        assert!(fail.message.contains("cannot be uploaded"), "{}", fail.message);
    }

    #[test]
    fn an_app_manifest_must_be_exactly_the_draft_app() {
        let good = json!({"schema": 2, "type": "app", "id": "linchpin.draft", "version": "1.0.0", "label": "Draft", "app": "draft"});
        assert!(AppInfo::read(good.clone()).is_some());
        for (field, value) in [
            ("schema", json!(1)),
            ("type", json!("plugin")),
            ("id", json!("firm.demo")),
            ("app", json!("other")),
            ("label", json!(" ")),
            ("version", json!("")),
            ("actions", json!([])),
        ] {
            let mut bad = good.clone();
            bad[field] = value;
            assert!(AppInfo::read(bad).is_none(), "{field}");
        }
    }
}
