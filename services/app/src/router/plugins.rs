//! External Plugins admin pages: server-rendered, usable without JavaScript.
//!
//! The plugin service decides every change. These pages show its state and send
//! one request per action. An install sends its separate requests in order and
//! stops at the first refusal. Saved keys, submitted keys and delegated tokens
//! are never rendered.

mod apps;

use super::confirm::{confirm_form, mint_confirm, spend_confirm};
use super::icons::{Icon, Tone, icon, state_html};
use super::ui::{Button, Column, Message, empty, field, table};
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
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use linchpin_auth_client::{Error as AuthError, Secret, members::Member};
use linchpin_plugin_contract::{Backend, Effect, Manifest, app::AppPlugin};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::borrow::Cow;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

const HOME: &str = "/app/admin/plugins";
const RECEIPT: &str = "/management/v1/receipt";
/// Requests below this path are about one app, such as Draft.
const APPS: &str = "/management/v1/apps/";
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
/// An install form has the keys and one 39-byte value for each staff member.
const INSTALL_LIMIT: usize = 8 * KEY_LIMIT;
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
        } else if path_app(path).is_some() {
            // The licence of an app says nothing about External Plugins.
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

/// The app that a package is. `None`: it is a plugin.
pub(super) fn app_of(package: &str) -> Option<AppPlugin> {
    AppPlugin::from_package_id(package)
}

/// The app that a plugin service path is about. An app has its own licence.
fn path_app(path: &str) -> Option<AppPlugin> {
    if let Some(name) = path.strip_prefix(APPS).and_then(|rest| rest.split('/').next()) {
        return AppPlugin::ALL.into_iter().find(|app| app.name() == name);
    }
    path.strip_prefix(SERVICE)?.strip_prefix('/')?.split('/').next().and_then(app_of)
}

/// The text of these pages that is different for each app.
struct Words {
    name: &'static str,
    /// What staff do with the app.
    purpose: &'static str,
    /// What staff open in the app.
    work: &'static str,
    /// The same, at the start of a sentence.
    kept: &'static str,
    /// The work of the people who lose access.
    own: &'static str,
    /// The work that an uninstall does not delete.
    stays: &'static str,
    /// Where the work is saved.
    about: &'static str,
    /// What staff with access can still do, for each licence problem.
    expired: &'static str,
    not_activated: &'static str,
    unavailable: &'static str,
}

const DRAFT: Words = Words {
    name: "Draft",
    purpose: "prepare court documents",
    work: "drafts",
    kept: "Drafts",
    own: "their drafts",
    stays: "The drafts stay",
    about: "<h3>What Draft does</h3><p>Staff use Draft to prepare court documents in the browser. Drafts are saved on your firm's Linchpin server.</p>",
    expired: " Staff with access can still open, download, delete and recover drafts. They cannot create or change drafts.",
    not_activated: " Staff with access can still open, download, delete and recover drafts. They cannot create or change drafts.",
    unavailable: " Staff cannot create or change drafts.",
};

const FINANCE: Words = Words {
    name: "Finance",
    purpose: "keep the books of the firm",
    work: "the books",
    kept: "The books",
    own: "the books",
    stays: "The books stay",
    about: "<h3>What Finance does</h3><p>Staff use Finance to keep the books of the firm in the browser. The books are saved on your firm's Linchpin server.</p>",
    expired: " Staff with access can still view and print the books. They cannot change them.",
    not_activated: " Staff cannot open the books.",
    unavailable: " Staff cannot open the books.",
};

const ASSISTANT: Words = Words {
    name: "Assistant",
    purpose: "ask about their work",
    work: "Assistant",
    kept: "Saved work",
    own: "their saved work",
    stays: "Saved work stays",
    about: "<h3>What Assistant does</h3><p>Staff can use Assistant in the right panel after you activate Chat and grant staff access.</p>",
    expired: " Staff cannot use Assistant.",
    not_activated: " Staff cannot use Assistant.",
    unavailable: " Staff cannot use Assistant.",
};

const TIME: Words = Words {
    name: "Time",
    purpose: "record the time that they work on matters",
    work: "their time records",
    kept: "The time records",
    own: "their time records",
    stays: "The time records stay",
    about: "<h3>What Time does</h3><p>Staff use Time to record the time that they work on matters. Each person sees only their own time. The records are saved on your firm's Linchpin server. After you permit a person here, give them access to a company in Time.</p>",
    expired: " Staff with access can still view and export their time, and stop a timer. They cannot add or change time.",
    not_activated: " Staff cannot open their time records.",
    unavailable: " Staff cannot open their time records.",
};

fn words(app: AppPlugin) -> &'static Words {
    match app {
        AppPlugin::Draft => &DRAFT,
        AppPlugin::Finance => &FINANCE,
        AppPlugin::Assistant => &ASSISTANT,
        AppPlugin::Time => &TIME,
    }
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
        .route("/app/admin/plugins/finance/activate", post(activate_finance).layer(small()))
        .route("/app/admin/plugins/finance/receipt", post(fetch_finance).layer(small()))
        .route("/app/admin/plugins/assistant/activate", post(activate_assistant).layer(small()))
        .route("/app/admin/plugins/assistant/receipt", post(fetch_assistant).layer(small()))
        .route("/app/admin/plugins/time/activate", post(activate_time).layer(small()))
        .route("/app/admin/plugins/time/receipt", post(fetch_time).layer(small()))
        .route(AVAILABLE, get(available))
        .route(AUDIT, get(audit))
        .route(UPLOAD, get(upload_form).post(upload).layer(DefaultBodyLimit::max(UPLOAD_LIMIT)))
        .route(CATALOGUE_ADD, post(catalogue_add).layer(small()))
        .route("/app/admin/plugins/packages/{package}", get(package_page))
        .route("/app/admin/plugins/packages/{package}/versions/{digest}", get(review))
        .route("/app/admin/plugins/packages/{package}/versions/{digest}/install", post(install).layer(DefaultBodyLimit::max(INSTALL_LIMIT)))
        .route("/app/admin/plugins/packages/{package}/versions/{digest}/enable", post(enable).layer(small()))
        .route("/app/admin/plugins/packages/{package}/versions/{digest}/revoke", post(revoke_confirm).layer(small()))
        .route("/app/admin/plugins/packages/{package}/versions/{digest}/revoke/confirm", post(revoke).layer(small()))
        .route("/app/admin/plugins/packages/{package}/disable", post(disable).layer(small()))
        .route("/app/admin/plugins/packages/{package}/uninstall", post(uninstall_confirm).layer(small()))
        .route("/app/admin/plugins/packages/{package}/uninstall/confirm", post(uninstall).layer(small()))
        .route("/app/admin/plugins/packages/{package}/access", post(access).layer(small()))
        .route("/app/admin/plugins/packages/{package}/publishers", post(publisher).layer(small()))
        .route("/app/admin/plugins/packages/{package}/keys/{secret}", post(key_save).layer(DefaultBodyLimit::max(KEY_LIMIT)))
        .route("/app/admin/plugins/packages/{package}/keys/{secret}/delete", post(key_delete_confirm).layer(small()))
        .route("/app/admin/plugins/packages/{package}/keys/{secret}/delete/confirm", post(key_delete).layer(small()))
        .merge(apps::routes())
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

/// Uses one delegated token for all the service requests of one page. Auth refuses the 33rd live
/// administrator token of a session, and an install can send more requests than that.
struct OneToken {
    exchange: Arc<dyn PluginExchange>,
    token: Mutex<Option<Secret>>,
}

impl PluginExchange for OneToken {
    fn delegate(&self, session: Secret) -> linchpin_auth_client::Result<Secret> {
        let mut token = self.token.lock().unwrap_or_else(PoisonError::into_inner);
        if token.is_none() {
            *token = Some(self.exchange.delegate(session)?);
        }
        token.as_ref().map(|token| Secret::from_string(token.expose().to_owned())).ok_or(AuthError::Rejected)
    }
}

/// An admitted administrator request, with everything a page needs.
struct Admin {
    title: &'static str,
    headers: HeaderMap,
    session: String,
    user_id: String,
    shell: Shell,
    plugins: Arc<PluginState>,
    exchange: Arc<dyn PluginExchange>,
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
        let exchange = Arc::new(OneToken { exchange: plugins.exchange.clone(), token: Mutex::default() });
        Ok(Self { title, session, user_id, shell, plugins, exchange, members: s.members.clone(), headers })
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
        self.stop(fail.status, &fail.message)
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
        let changes_package = matches!(op, Op::Enable | Op::Disable | Op::Uninstall | Op::RevokeApproval);
        let reply = deliver(&self.exchange, &self.plugins.forward, &self.session, request).await;
        if changes_package {
            self.plugins.not_activated.package_changed();
        }
        let reply = reply.map_err(|error| {
            let status = StatusCode::SERVICE_UNAVAILABLE;
            match error {
                Undelivered::SessionRefused => {
                    Fail { status: StatusCode::FORBIDDEN, message: "Auth refused this session. Nothing was changed. Sign in again.".into() }
                }
                Undelivered::AuthUnreachable => Fail { status, message: "Auth cannot be reached. Nothing was changed. Try again later.".into() },
                Undelivered::Forward(ForwardError::NotSent) => {
                    Fail { status, message: "The plugin service cannot be reached. Nothing was changed. Try again later.".into() }
                }
                Undelivered::Forward(ForwardError::Unknown) => Fail { status, message: op.unknown().into() },
                Undelivered::Forward(ForwardError::TooLarge) => op.unexpected(),
            }
        })?;
        self.plugins.observe(installs, &path, &reply);
        if (200..300).contains(&reply.status) {
            return Ok(reply.body);
        }
        let mut fail = op.refused(&reply.body);
        if let Some(app) = path_app(&path)
            && let Some(message) = error_code(&reply.body).and_then(|code| op.app_refused(app, &code))
        {
            fail.message = message.into();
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
        let manifest = if app_of(package).is_some() {
            AppInfo::read(wire.manifest).filter(|app| app.id == package).map(Shown::App)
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

    /// The version of the app in this release, when it is not the installed one.
    /// The service gives details for that version only, not for one from an older release.
    /// shortcut: one request for each older version, filter in the service when a firm has many.
    async fn new_version(&self, app: AppPlugin, inventory: &Inventory) -> Option<(String, Detail)> {
        for entry in inventory.packages.iter().filter(|entry| entry.package == app.package_id() && !entry.state.installed()) {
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

    async fn staff_with_access(&self, package: &str) -> Result<AccessList, Fail> {
        let list: AccessList = self.read(format!("{SERVICE}/{package}/access")).await?;
        if list.staff.iter().chain(list.publishers.iter().flatten()).all(|id| valid_staff(id)) { Ok(list) } else { Err(Op::Read.unexpected()) }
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

/// The heading of a page and the places of these pages.
fn page_head(title: &str, heading: &str) -> String {
    let places: String =
        [(HOME, "Installed", "Manage plugins"), (AVAILABLE, "Available", "Available plugins"), (UPLOAD, "Upload", "Upload a plugin")]
            .iter()
            .map(|(href, name, page)| format!("<li><a href=\"{href}\"{}>{name}</a></li>", if *page == title { " aria-current=\"page\"" } else { "" }))
            .collect();
    format!("<h1>{}</h1><nav class=\"card\" aria-label=\"Manage plugins\"><ul>{places}</ul></nav>", html_escape(heading))
}

fn framed(status: StatusCode, title: &str, heading: &str, shell: &Shell, body: &str, headers: &HeaderMap, session: &str) -> Response {
    let main = format!("{}{body}", page_head(title, heading));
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
    message: Cow<'static, str>,
}

#[derive(Clone, Copy)]
enum Op {
    Read,
    Upload,
    Approve,
    Enable,
    Disable,
    RevokeApproval,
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
        Fail { status: StatusCode::BAD_GATEWAY, message: message.into() }
    }

    /// An app has its own licence, and no keys or destination, so some messages differ.
    fn app_refused(self, app: AppPlugin, code: &str) -> Option<String> {
        let name = words(app).name;
        Some(match (code, self) {
            ("module_not_activated" | "module_inactive", _) => {
                format!("{name} has no current licence. Nothing was changed. You can still disable or uninstall {name} and remove staff access.")
            }
            ("unavailable", Self::Read) => format!(
                "{name} is not available now. Nothing was changed. Try again later. If this continues, ask the person who installed Linchpin to check {name} on the server."
            ),
            ("unavailable", Self::Enable) => format!("{name} was not enabled. Its licence or its files could not be checked. Try again later."),
            ("operation_unavailable", Self::Approve) => {
                format!("The approval does not match this version of {name}. Review the version again.")
            }
            ("operation_unavailable", Self::Enable) => {
                format!("{name} was not enabled. This version has no approval. Review the version again.")
            }
            ("rejected", Self::Enable) => UNINSTALL_PENDING.to_owned(),
            _ => return None,
        })
    }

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
            "app_plugin_not_allowed" => (StatusCode::BAD_REQUEST, "This file is for a Linchpin app plugin. An app plugin cannot be uploaded."),
            "not_found" => (
                StatusCode::NOT_FOUND,
                match self {
                    Self::SaveKey | Self::DeleteKey => "That key was not found, or the package is not installed.",
                    Self::Disable | Self::Uninstall | Self::Access => "That package is not installed.",
                    Self::RevokeApproval => "That version was not found.",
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
        Fail { status, message: message.into() }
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
    /// The apps on this server, such as Draft. An older plugin service does not send it.
    #[serde(default)]
    apps: Vec<App>,
}

#[derive(Deserialize)]
struct App {
    package: String,
    activation: Activation,
    /// The server does not have the package of the app yet.
    #[serde(default)]
    absent: bool,
    #[serde(default)]
    separate: bool,
}

impl Inventory {
    /// The service keeps at most one installed version of a package.
    fn installed(&self, package: &str) -> Option<&Entry> {
        self.packages.iter().find(|entry| entry.package == package && entry.state.installed())
    }

    /// The licence of an app; `None` when this server does not have the app.
    fn app(&self, app: AppPlugin) -> Option<Activation> {
        self.apps.iter().find(|known| known.package == app.package_id()).map(|known| known.activation)
    }

    /// The app is a separate download, and the server does not have it.
    fn lacks(&self, app: AppPlugin) -> bool {
        self.apps.iter().any(|known| known.package == app.package_id() && known.absent)
    }

    /// False for an app that is not set up on this server.
    fn knows(&self, package: &str) -> bool {
        app_of(package).is_none_or(|app| self.app(app).is_some())
    }

    /// The licence that this package needs.
    fn licence(&self, package: &str) -> Activation {
        app_of(package).map_or(self.activation, |app| self.app(app).unwrap_or(Activation::Unavailable))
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

/// The manifest of an app. The service checks its signature before it sends it.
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
                && app_of(&app.id).is_some_and(|known| app.app == known.name())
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
    fn hosted_legalx(&self) -> bool {
        matches!(&self.manifest, Shown::Plugin(m) if m.id() == "firm.legalx")
            && self.destination.as_deref() == Some("https://plugins.linchpinpractice.com/legalx/v2/action")
    }

    fn secrets(&self) -> &[linchpin_plugin_contract::manifest::Secret] {
        let Shown::Plugin(manifest) = &self.manifest else { return &[] };
        match manifest.backend() {
            Backend::Existing { secrets } | Backend::Container { secrets, .. } => secrets,
        }
    }

    /// Staff with access can open the app: this version is enabled and approved.
    fn app_opens(&self) -> bool {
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
    publishers: Option<Vec<String>>,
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

// ── shared parts of these pages ──────────────────────────────────────────────

/// The words of a status, with an icon and a tone from the catalog. A status that stops a plugin is a warning.
fn state_label(words: &'static str) -> String {
    let (which, tone) = match words {
        "Ready" | "Enabled" | "Configured" | "Has access" => (Icon::Check, Tone::Good),
        "New version" | "Other version installed" => (Icon::Info, Tone::Info),
        "Disabled" | "Uninstalled" | "Not installed" | "No access" | "Not saved" => (Icon::Cross, Tone::Plain),
        _ => (Icon::Warn, Tone::Warn),
    };
    state_html(words, which, tone)
}

/// Puts actions beside each other. They wrap when there is no room.
fn action_line(actions: &str) -> String {
    format!("<div class=\"product-actions\">{actions}</div>")
}

/// A form with only a button.
fn button_form(action: &str, fields: &str, button: Button) -> String {
    format!("<form method=\"post\" action=\"{action}\">{fields}{}</form>", button.submit())
}

/// The name of a plugin in a list, with its version below it. `label` is plain text.
fn plugin_name(href: Option<&str>, label: &str, version: &str) -> String {
    let label = html_escape(label);
    let name = href.map_or(label.clone(), |href| format!("<a href=\"{href}\">{label}</a>"));
    format!("{name}<div>Version {}</div>", html_escape(version))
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

/// The status of an installed app. `newer`: the installed version is from an older release, and this one replaces it.
fn app_status(licence: Activation, state: InstallState, detail: Option<&Detail>, newer: Option<&Detail>) -> &'static str {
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

/// `opens`: staff with access can open the app, so they keep their work without a current licence (ADR 0026).
fn app_notice(app: AppPlugin, licence: Activation, installed: bool, opens: bool) -> String {
    let words = words(app);
    let name = words.name;
    let (problem, next, staff) = match licence {
        Activation::Active => return String::new(),
        Activation::NotActivated => (format!("{name} is not activated."), format!("Enter an activation code for {name}"), words.not_activated),
        Activation::Expired => (format!("The {name} licence has expired."), format!("Renew the {name} licence"), words.expired),
        // The service gives this state for damaged files of the app too, and then staff cannot open it.
        Activation::Unavailable => (
            format!("The {name} licence could not be checked. If this continues, ask the person who installed Linchpin for help."),
            format!("Get the current {name} receipt"),
            words.unavailable,
        ),
    };
    let staff = if opens { staff } else { "" };
    let limits = if installed {
        format!(" You can still disable or uninstall {name} and remove staff access. You cannot give new access.")
    } else {
        String::new()
    };
    Message::info(&format!("{problem}{staff}{limits} <a href=\"{HOME}#h-{}-activation\">{next}</a>.", app.name())).to_string()
}

async fn installed(State(s): State<AppState>, headers: HeaderMap) -> Page {
    let admin = Admin::open(&s, headers, "Manage plugins", false).await?;
    let inventory = match admin.inventory().await {
        Ok(inventory) => inventory,
        Err(fail) => {
            return Ok(admin.respond(
                fail.status,
                admin.title,
                &format!("{}{}", alert(&fail.message), activation_controls(s.licence.is_some(), Module::ExternalPlugins, true)),
            ));
        }
    };
    installed_page(&admin, &inventory, s.licence.is_some(), StatusCode::OK, "").await
}

async fn installed_page(admin: &Admin, inventory: &Inventory, configured: bool, status: StatusCode, notice: &str) -> Page {
    let mut rows = vec![];
    // The installed apps, and whether staff can open each one.
    let mut opens: Vec<(AppPlugin, bool)> = vec![];
    for entry in inventory.packages.iter().filter(|entry| entry.state.installed()) {
        if !inventory.knows(&entry.package) {
            continue;
        }
        let detail = admin.detail(&entry.package, &entry.digest).await.ok();
        let status = if let Some(app) = app_of(&entry.package) {
            opens.push((app, detail.as_ref().is_some_and(Detail::app_opens)));
            let newer = if detail.is_none() { admin.new_version(app, inventory).await } else { None };
            app_status(inventory.licence(&entry.package), entry.state, detail.as_ref(), newer.as_ref().map(|(_, detail)| detail))
        } else {
            let keys = admin.keys(&entry.package).await.ok();
            installed_status(inventory.activation, entry.state, detail.as_ref(), keys.as_deref())
        };
        let (label, version) = detail.as_ref().map_or((entry.package.as_str(), "not available"), |d| (d.manifest.label(), d.manifest.version()));
        rows.push(vec![plugin_name(Some(&format!("{PACKAGES}/{}", entry.package)), label, version), state_label(status)]);
    }
    let list = if rows.is_empty() {
        empty(&format!("No plugins are installed. <a href=\"{AVAILABLE}\">Choose a plugin</a>."))
    } else {
        table("h-installed", &[Column::Name("Plugin"), Column::State("Status")], rows)
    };
    // A licence that needs a code comes before the list. A current one stays closed below it.
    let (mut first, mut last) = (inventory.activation.notice(), String::new());
    if inventory.activation == Activation::Active && configured {
        last += &activation_controls(true, Module::ExternalPlugins, false);
    } else {
        first += &activation_controls(configured, Module::ExternalPlugins, true);
    }
    for app in AppPlugin::ALL {
        let Some(licence) = inventory.app(app) else { continue };
        let module = app_module(app);
        let installed = opens.iter().find(|(known, _)| *known == app).map(|(_, opens)| *opens);
        first += &app_notice(app, licence, installed.is_some(), installed.unwrap_or(false));
        // Without a licence connection, the message for External Plugins is also true for an app.
        if configured {
            let open = licence != Activation::Active;
            let place = if open { &mut first } else { &mut last };
            *place += &activation_controls(true, module, open);
        }
    }
    Ok(admin.respond(
        status,
        admin.title,
        &format!(
            "{notice}{first}<section class=\"card\" aria-labelledby=\"h-installed\"><h2 id=\"h-installed\">Installed</h2>{list}</section>{last}\
             <p><a href=\"{AUDIT}\" download>Download the audit list</a> (JSON, latest 500 events)</p>"
        ),
    ))
}

fn app_module(app: AppPlugin) -> Module {
    match app {
        AppPlugin::Draft => Module::Draft,
        AppPlugin::Finance => Module::Finance,
        AppPlugin::Assistant => Module::Chat,
        AppPlugin::Time => Module::Time,
    }
}

/// External Plugins has no first-party app.
fn module_app(module: Module) -> Option<AppPlugin> {
    AppPlugin::ALL.into_iter().find(|app| app_module(*app) == module)
}

fn module_name(module: Module) -> &'static str {
    module_app(module).map_or("External Plugins", |app| words(app).name)
}

// Both controls stay available in every activation state, including active.
// `open`: the licence needs a code now. If not, the form stays closed until a person asks for it.
fn activation_controls(configured: bool, module: Module, open: bool) -> String {
    let name = module_name(module);
    let (prefix, action) =
        module_app(module).map_or((String::new(), HOME.to_owned()), |app| (format!("{}-", app.name()), format!("{HOME}/{}", app.name())));
    if !configured {
        return Message::info("The person who installed Linchpin must connect the licence before you can activate or renew a plugin.").to_string();
    }
    // The page can have a form for each licence, and a page has one main button.
    let (about, look): (_, fn(&str) -> Button) = match module_app(module) {
        None => (String::new(), Button::main),
        Some(_) => (format!("<p>{name} has its own licence. It does not need External Plugins.</p>"), Button::soft),
    };
    let form = format!(
        "{about}<form id=\"{prefix}receipt-form\" method=\"post\" action=\"{action}/receipt\"></form>\
         <form method=\"post\" action=\"{action}/activate\">{code}{buttons}</form>\
         <p class=\"muted\">Get the current receipt after a lost answer. It does not renew the term. Retrying the same code also returns the current receipt without adding time.</p>",
        code = field(
            &format!("{prefix}activation-code"),
            "Activation code",
            &format!(
                "<input id=\"{prefix}activation-code\" name=\"code\" type=\"text\" required maxlength=\"256\" autocomplete=\"off\" spellcheck=\"false\">"
            ),
            ""
        ),
        // The second button sends the empty form above, so that both stand on one line.
        buttons = action_line(&format!(
            "{}{}",
            look("Activate or renew").submit(),
            Button::soft("Get the current receipt").submit().attr("form", &format!("{prefix}receipt-form"))
        ))
    );
    let id = format!("h-{prefix}activation");
    if open {
        format!("<section class=\"card\" aria-labelledby=\"{id}\"><h2 id=\"{id}\">Activate or renew {name}</h2>{form}</section>")
    } else {
        format!("<details class=\"card reveal\"><summary class=\"quiet-button\" id=\"{id}\">Activate or renew {name}</summary>{form}</details>")
    }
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

async fn activate_finance(State(s): State<AppState>, headers: HeaderMap, form: Submitted<Vec<(String, String)>>) -> Page {
    module_action(s, headers, form, Module::Finance, false).await
}

async fn fetch_finance(State(s): State<AppState>, headers: HeaderMap, form: Submitted<Vec<(String, String)>>) -> Page {
    module_action(s, headers, form, Module::Finance, true).await
}

async fn activate_assistant(State(s): State<AppState>, headers: HeaderMap, form: Submitted<Vec<(String, String)>>) -> Page {
    module_action(s, headers, form, Module::Chat, false).await
}

async fn fetch_assistant(State(s): State<AppState>, headers: HeaderMap, form: Submitted<Vec<(String, String)>>) -> Page {
    module_action(s, headers, form, Module::Chat, true).await
}

async fn activate_time(State(s): State<AppState>, headers: HeaderMap, form: Submitted<Vec<(String, String)>>) -> Page {
    module_action(s, headers, form, Module::Time, false).await
}

async fn fetch_time(State(s): State<AppState>, headers: HeaderMap, form: Submitted<Vec<(String, String)>>) -> Page {
    module_action(s, headers, form, Module::Time, true).await
}

async fn module_action(s: AppState, headers: HeaderMap, submitted: Submitted<Vec<(String, String)>>, module: Module, fetch: bool) -> Page {
    let admin = Admin::open(&s, headers, "Manage plugins", true).await?;
    let Some(licence) = s.licence.as_ref() else {
        return Ok(admin.respond(StatusCode::SERVICE_UNAVAILABLE, admin.title, &activation_controls(false, module, true)));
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
    let app = module_app(module);
    let name = module_name(module);
    if app.is_some_and(|app| inventory.app(app).is_none()) {
        return Err(admin.stop(StatusCode::NOT_FOUND, &format!("{name} is not set up on this server. Nothing was changed.")));
    }
    let path = app.map_or(RECEIPT.to_owned(), |app| format!("{APPS}{}/receipt", app.name()));
    // The service must accept this administrator for the install itself before a code is spent.
    admin.or_stop(admin.send(Op::Read, Method::Get, path.clone(), vec![]).await)?;
    let authority = licence.authority.clone();
    let result = tokio::task::spawn_blocking(move || match code {
        Some(code) => authority.activate_module(module, &code),
        None => authority.fetch_module(module),
    })
    .await
    .unwrap_or(Err(LicenceError::Unavailable));
    let (status, message) = match result {
        Ok(receipt) => install_receipt(&admin, module, &path, &receipt.receipt, fetch).await,
        Err(error) => licence_refused(error, fetch),
    };
    let current = admin.inventory().await.unwrap_or_else(|_| Inventory {
        activation: Activation::Unavailable,
        packages: inventory.packages,
        apps: inventory.apps.into_iter().map(|app| App { activation: Activation::Unavailable, ..app }).collect(),
    });
    let mut notice = Message::info(&html_escape(&message)).focused().to_string();
    if let Some(app) = app.filter(|app| status == StatusCode::OK && current.lacks(*app)) {
        notice += &apps::link(app, false);
    }
    installed_page(&admin, &current, true, status, &notice).await
}

/// Sends the receipt to the plugin service. The result is the status and the message for the administrator.
async fn install_receipt(admin: &Admin, module: Module, path: &str, receipt: &str, fetch: bool) -> (StatusCode, Cow<'static, str>) {
    let request = json_request(Method::Put, path, json!({"receipt": receipt}).to_string().into_bytes());
    let installed = deliver(&admin.exchange, &admin.plugins.forward, &admin.session, request).await;
    if module == Module::ExternalPlugins {
        admin.plugins.not_activated.install_sent(matches!(&installed, Ok(reply) if reply.status == 204));
    }
    match installed {
        Ok(Reply { status: 204, ref body }) if body.is_empty() => {
            (StatusCode::OK, format!("The current receipt was installed. {} is active.", module_name(module)).into())
        }
        // A definite refusal repeats until the operator corrects the configuration.
        Ok(Reply { status: 400 | 409, ref body }) if matches!(error_code(body).as_deref(), Some("invalid_input" | "rejected")) => (
            StatusCode::SERVICE_UNAVAILABLE,
            if fetch {
                "The plugin service refused the receipt. The installed receipt was not changed. Ask the person who installed Linchpin to check the deployment ID and the receipt keys."
            } else {
                "The licensing service accepted the code, but the plugin service refused the receipt. The installed receipt was not changed. Ask the person who installed Linchpin to check the deployment ID and the receipt keys. Do not use a new code. Use Get the current receipt after the correction."
            }
            .into(),
        ),
        _ => (
            StatusCode::SERVICE_UNAVAILABLE,
            if fetch {
                "The licensing service returned a receipt. Its install is not confirmed. Use Get the current receipt to try the install again."
            } else {
                "The licensing service accepted the code and returned a receipt. Its install is not confirmed. Use Get the current receipt to finish."
            }
            .into(),
        ),
    }
}

/// The status and the message when the licensing service gave no receipt.
fn licence_refused(error: LicenceError, fetch: bool) -> (StatusCode, Cow<'static, str>) {
    let (status, message) = match error {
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
    };
    (status, message.into())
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
        None => empty("The Linchpin catalogue is not configured. You can upload a private plugin."),
        Some(Err(Unavailable)) => {
            Message::info("The Linchpin catalogue is not available now. Installed plugins and private uploads continue to work.").to_string()
        }
        Some(Ok(index)) if index.entries().is_empty() => empty("The catalogue has no plugins."),
        Some(Ok(index)) => {
            let rows = index.entries().iter().map(|entry| {
                let (package, digest) = (entry.manifest.id(), &entry.digest);
                let (label, version) = (entry.manifest.label(), entry.manifest.version());
                let other = if inventory.installed(package).is_some() { "Other version installed" } else { "Not installed" };
                let known = inventory.packages.iter().find(|known| known.package == package && known.digest == *digest);
                let (state, action) = match known {
                    Some(known) => (
                        state_label(known.state.label()),
                        format!(
                            "<a class=\"row-action\" href=\"{PACKAGES}/{package}/versions/{digest}\" aria-label=\"Review this version: {}, version {}\">Review this version</a>",
                            html_escape(label),
                            html_escape(version)
                        ),
                    ),
                    None if inventory.activation == Activation::Active => (
                        state_label(other),
                        format!(
                            "<form method=\"post\" action=\"{CATALOGUE_ADD}\" data-guard><input type=\"hidden\" name=\"digest\" value=\"{digest}\">{}</form>",
                            Button::soft("Review and install").submit().named(&format!("Review and install: {label}, version {version}"))
                        ),
                    ),
                    None => (state_label(other), String::new()),
                };
                vec![plugin_name(None, label, version), state, action]
            });
            format!(
                "<p>A catalogue entry is not an approval. You review each version before you install it.</p>{}",
                table("h-catalogue", &[Column::Name("Plugin"), Column::State("Status"), Column::Actions("Actions")], rows)
            )
        }
    };
    format!("<section class=\"card\" aria-labelledby=\"h-catalogue\"><h2 id=\"h-catalogue\">Linchpin catalogue</h2>{content}</section>")
}

/// An app comes with Linchpin or is a separate download, so it is not an upload or a catalogue entry.
async fn app_section(admin: &Admin, inventory: &Inventory, app: AppPlugin) -> String {
    let Some(licence) = inventory.app(app) else { return String::new() };
    let (id, package, Words { name, purpose, .. }) = (app.name(), app.package_id(), words(app));
    let installed = inventory.installed(package);
    let content = match (admin.new_version(app, inventory).await, installed) {
        (Some((digest, detail)), _) => table(
            &format!("h-{id}"),
            &[Column::Name("Version"), Column::State("Status")],
            [vec![
                plugin_name(Some(&format!("{PACKAGES}/{package}/versions/{digest}")), detail.manifest.label(), detail.manifest.version()),
                state_label(if installed.is_some() { "New version" } else { detail.state.label() }),
            ]],
        ),
        _ if inventory.lacks(app) && licence == Activation::Active => apps::link(app, false),
        _ if inventory.lacks(app) => String::new(),
        (None, Some(_)) => format!("<p>{name} is installed. <a href=\"{PACKAGES}/{package}\">Open {name}</a></p>"),
        (None, None) => {
            Message::info(&format!("{name} cannot be installed now. Ask the person who installed Linchpin to check {name} on the server."))
                .to_string()
        }
    };
    let notice = if installed.is_some() { String::new() } else { app_notice(app, licence, false, false) };
    let (origin, update) = if apps::is_separate(app) || inventory.apps.iter().any(|known| known.package == app.package_id() && known.separate) {
        let update = if inventory.lacks(app) || licence != Activation::Active { String::new() } else { apps::link(app, true) };
        ("is a separate download for a firm with a licence", update)
    } else {
        ("comes with Linchpin", String::new())
    };
    format!(
        "<section class=\"card\" aria-labelledby=\"h-{id}\"><h2 id=\"h-{id}\">{name}</h2>\
         <p>{name} {origin}. Staff use it to {purpose}.</p>{notice}{content}{update}</section>"
    )
}

async fn available(State(s): State<AppState>, headers: HeaderMap) -> Page {
    let admin = Admin::open(&s, headers, "Available plugins", false).await?;
    let inventory = admin.or_stop(admin.inventory().await)?;
    let mut rows = vec![];
    for entry in inventory.packages.iter().filter(|entry| !entry.state.installed() && app_of(&entry.package).is_none()) {
        let (package, digest) = (&entry.package, &entry.digest);
        let detail = admin.detail(package, digest).await.ok();
        let (label, version) = detail.as_ref().map_or((package.as_str(), "not available"), |d| (d.manifest.label(), d.manifest.version()));
        // Two uploads can have the same name and version. The start of the digest tells them apart.
        let name = plugin_name(Some(&format!("{PACKAGES}/{package}/versions/{digest}")), label, version);
        rows.push(vec![format!("{name}<div>Digest starts with <code>{}</code></div>", &digest[..12]), state_label(entry.state.label())]);
    }
    let list = if rows.is_empty() {
        empty("No uploaded versions are waiting.")
    } else {
        table("h-available", &[Column::Name("Plugin"), Column::State("Status")], rows)
    };
    let upload = if inventory.activation == Activation::Active { format!("<p><a href=\"{UPLOAD}\">Upload a plugin</a></p>") } else { String::new() };
    let mut apps = String::new();
    for app in AppPlugin::ALL {
        apps.push_str(&app_section(&admin, &inventory, app).await);
    }
    Ok(admin.show(&format!(
        "{}{apps}{}\
         <section class=\"card\" aria-labelledby=\"h-available\"><h2 id=\"h-available\">Uploaded versions</h2>{list}{upload}</section>",
        inventory.activation.notice(),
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
    Ok(open_review(&uploaded))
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

/// An upload does not approve or install a version. The review page is the next step.
fn open_review(Uploaded { package, digest }: &Uploaded) -> Response {
    Redirect::to(&format!("{PACKAGES}/{package}/versions/{digest}")).into_response()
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
    Ok(open_review(&uploaded))
}

// ── review and install ──────────────────────────────────────────────

struct Review {
    app: Option<AppPlugin>,
    activation: Activation,
    /// The service accepts an approval and an enable.
    can_change: bool,
    installed: Option<String>,
    detail: Detail,
}

async fn read_review(admin: &Admin, package: &str, digest: &str) -> Result<Review, Stop> {
    let inventory = admin.or_stop(admin.inventory().await)?;
    admin.require(inventory.knows(package))?;
    let detail = admin.or_stop(admin.detail(package, digest).await)?;
    let activation = inventory.licence(package);
    let installed = inventory.installed(package);
    // Staff need the new version to open their work, so an enabled app can be updated without a current licence.
    let can_change =
        activation == Activation::Active || (app_of(package).is_some() && installed.is_some_and(|entry| entry.state == InstallState::Ready));
    let app = app_of(package);
    Ok(Review { app, activation, can_change, installed: installed.map(|entry| entry.digest.clone()), detail })
}

impl Review {
    fn notice(&self) -> String {
        match self.app {
            None => self.activation.notice(),
            Some(app) => app_notice(app, self.activation, self.installed.is_some(), self.detail.app_opens()),
        }
    }

    /// The destination that an approval can name, or why there is none. An app has no destination.
    fn approvable(&self, digest: &str) -> Result<&str, &'static str> {
        let Shown::Plugin(manifest) = &self.detail.manifest else { return Ok("") };
        if self.detail.hosted_legalx() && !super::research::approved(manifest.id(), digest) {
            return Err("This version cannot use the LegalX server. Choose the current LegalX version in Available.");
        }
        if matches!(manifest.backend(), Backend::Container { .. }) {
            return Err("This version needs a container. This server cannot run plugin containers yet, so you cannot approve it.");
        }
        self.detail.destination.as_deref().ok_or(
            "No destination is configured for this package. The person who installed Linchpin must configure it on the server before you can approve this version.",
        )
    }
}

fn install_target(package: &str, digest: &str, destination: &str) -> String {
    format!("{package}:{digest}:{destination}")
}

fn installed_link(package: &str) -> String {
    format!("<p><a href=\"{PACKAGES}/{package}\">Open the installed package</a></p>")
}

/// The approval, the keys that are not saved and the staff without access, in one form.
async fn install_form(admin: &Admin, package: &str, digest: &str, review: &Review, destination: &str) -> String {
    let Some(token) = admin.mint("plugin-install", &install_target(package, digest, destination)) else {
        return alert("The install cannot start now. Load this page again.");
    };
    let replaces = review.installed.as_deref().filter(|current| *current != digest).map_or(String::new(), |current| {
        let kept = app_of(package).map_or("Saved keys", |app| words(app).kept);
        format!("<p>Another version is installed, digest <code>{current}</code>. This version replaces it. {kept} and staff access are kept.</p>")
    });
    // Keys and access are kept in an update, so the form asks only for what is new.
    let (saved, access) = if review.installed.is_some() {
        let saved = if app_of(package).is_some() { Some(vec![]) } else { admin.keys(package).await.ok() };
        (saved, admin.staff_with_access(package).await.ok().map(|access| access.staff))
    } else {
        (Some(vec![]), Some(vec![]))
    };
    let choices = match (saved, access) {
        // An app can be updated without a current licence, but new access needs one.
        _ if review.activation != Activation::Active => String::new(),
        (Some(saved), Some(access)) => {
            format!("{}{}", key_fields(&review.detail, &saved), staff_fields(admin.member_list().await.as_deref(), &access))
        }
        _ => alert("The saved keys or the staff access could not be read. Check them on the plugin page after the install."),
    };
    confirm_form(
        &format!("{PACKAGES}/{package}/versions/{digest}/install"),
        &format!(
            "<input type=\"hidden\" name=\"destination\" value=\"{}\"><h3>Install this version</h3>{replaces}{choices}<p class=\"muted\">You can use this form for 5 minutes. After that, load the page again.</p>",
            html_escape(destination)
        ),
        &token,
        "Approve and install",
        AVAILABLE,
    )
}

fn key_fields(detail: &Detail, saved: &[Key]) -> String {
    let configured = |id: &str| saved.iter().any(|key| key.id == id && key.status == KeyStatus::Configured);
    detail
        .secrets()
        .iter()
        .filter(|secret| !configured(&secret.id))
        .map(|secret| {
            let id = &secret.id;
            let note = if detail.hosted_legalx() {
                "Enter your firm’s LegalX key starting with lxf_. You can add it later. Staff need this key to search."
            } else if secret.required {
                "Staff cannot use the plugin without this key. You can also add it after the install."
            } else {
                "Optional. You can also add it after the install."
            };
            field(
                &format!("key-{id}"),
                &html_escape(&secret.label),
                &format!(
                    "<input id=\"key-{id}\" name=\"{KEY_FIELD}{id}\" type=\"password\" autocomplete=\"off\" maxlength=\"4096\" aria-describedby=\"key-{id}-hint\">"
                ),
                &format!("<p id=\"key-{id}-hint\" class=\"muted\">{note} A saved key is never shown again.</p>"),
            )
        })
        .collect()
}

fn staff_fields(members: Option<&[Member]>, access: &[String]) -> String {
    let Some(members) = members else {
        return alert("The member list could not be read. Give staff access on the plugin page after the install.");
    };
    let rows = members
        .iter()
        .filter(|member| member.active && valid_staff(&member.id) && !access.contains(&member.id))
        .map(|member| {
            let name = html_escape(&format!("{} ({})", member.display_name, member.email));
            format!("<p><label><input type=\"checkbox\" name=\"staff\" value=\"{}\"> {name}</label></p>", member.id)
        })
        .collect::<String>();
    if rows.is_empty() { String::new() } else { format!("<fieldset><legend>Give access to</legend>{rows}</fieldset>") }
}

fn list(items: impl IntoIterator<Item = String>) -> String {
    let items = items.into_iter().map(|item| format!("<div>{}</div>", html_escape(&item))).collect::<String>();
    if items.is_empty() { "None".to_owned() } else { items }
}

/// Where this exact version comes from.
async fn source(admin: &Admin, package: &str, digest: &str) -> &'static str {
    match app_of(package) {
        Some(app) if apps::is_separate(app) => {
            return "Source: made and signed by Linchpin. It is a separate download for your licence. This is not an approval.";
        }
        Some(_) => return "Source: made and signed by Linchpin. This is not an approval.",
        None => {}
    }
    match admin.catalogue().await {
        Some(Ok(index)) if index.find(digest).is_some() => "Source: signed Linchpin catalogue. This is not an approval.",
        Some(Err(Unavailable)) => "Source: not known. The Linchpin catalogue could not be checked.",
        Some(Ok(_)) | None => "Publisher: private upload. Not reviewed by Linchpin.",
    }
}

/// As `plugin_about`, without keys, a destination or actions: an app has none.
fn app_about(app: AppPlugin) -> String {
    let Words { name, about, .. } = words(app);
    format!("</dl>{about}<h3>Who can use {name}</h3><p>No staff have access by default. You choose the staff who can use it.</p>")
}

/// The last facts of the list on the review page, and then what an approval of this plugin allows.
fn plugin_about(detail: &Detail, manifest: &Manifest) -> String {
    let actions = manifest.actions().iter().map(|action| {
        let effect = match action.effect() {
            Effect::Read => "Reads data",
            Effect::Write => "Changes data",
        };
        let inputs = if action.inputs().is_empty() { "none".to_owned() } else { action.inputs().join(", ") };
        let name = format!(
            "{}<div>Operation: {}</div><div>Inputs: {}</div>",
            html_escape(action.id()),
            html_escape(action.operation()),
            html_escape(&inputs)
        );
        vec![name, effect.to_owned()]
    });
    let (hosts, image) = match manifest.backend() {
        Backend::Existing { .. } => (vec![], String::new()),
        Backend::Container { image, egress, .. } => (egress.clone(), format!("<dt>Image</dt><dd><code>{}</code></dd>", html_escape(image))),
    };
    let keys =
        detail.secrets().iter().map(|secret| format!("{} ({}), {}", secret.label, secret.id, if secret.required { "required" } else { "optional" }));
    format!(
        "<dt>Destination</dt><dd>{}</dd>{image}<dt>Internet hosts</dt><dd>{}</dd><dt>Link hosts</dt><dd>{}</dd><dt>Keys</dt><dd>{}</dd></dl>\
         <h3 id=\"h-actions\">Actions</h3>{}",
        detail.destination.as_deref().map_or("not configured".to_owned(), html_escape),
        list(hosts),
        list(manifest.link_hosts().iter().cloned()),
        list(keys),
        table("h-actions", &[Column::Name("Action"), Column::Fact("Effect")], actions),
    )
}

async fn review_body(admin: &Admin, package: &str, digest: &str, review: &Review, source: &str) -> String {
    let detail = &review.detail;
    let approval = match (detail.approval_current, detail.state) {
        (true, _) if review.app.is_some() => "Approved.",
        (false, _) if review.app.is_some() => "Not approved.",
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
        Shown::Plugin(manifest) => {
            let placement = if super::research::approved(package, digest) {
                "<dt>Placement</dt><dd>Research throughout the staff app, including citation insertion in Draft, and the Plugins page.</dd>"
            } else {
                ""
            };
            let hosting = if detail.hosted_legalx() {
                "<dt>Runs on</dt><dd>LegalX server. Each lookup sends the search fields and your firm’s saved key to this destination. Approval keeps existing keys and staff access.</dd>"
            } else {
                ""
            };
            format!("{placement}{hosting}{}", plugin_about(detail, manifest))
        }
        Shown::App(_) => review.app.map_or(String::new(), app_about),
    };
    let next = if detail.uninstall_pending {
        format!("{message}{}", installed_link(package), message = Message::info(UNINSTALL_PENDING))
    } else if !review.can_change || (detail.approval_current && detail.state == InstallState::Ready) {
        String::new()
    } else {
        match review.approvable(digest) {
            Err(reason) => Message::info(reason).to_string(),
            Ok(destination) => install_form(admin, package, digest, review, destination).await,
        }
    };
    let package_link = if detail.state.installed() && !detail.uninstall_pending { installed_link(package) } else { String::new() };
    let revoke = if detail.approval_current {
        button_form(&format!("{PACKAGES}/{package}/versions/{digest}/revoke"), "", Button::soft("Revoke approval"))
    } else {
        String::new()
    };
    format!(
        "{}<section class=\"card\" aria-labelledby=\"h-review\"><h2 id=\"h-review\">{}</h2>\
         <p>{source}</p>\
         <dl><dt>State</dt><dd>{state} {approval}</dd><dt>Version</dt><dd>{}</dd><dt>Package</dt><dd>{package}</dd>\
         <dt>Digest</dt><dd><code>{digest}</code></dd>{about}{next}{revoke}{package_link}</section>",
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
    Ok(admin.show(&review_body(&admin, &package, &digest, &review, source).await))
}

/// The name of a key field is this prefix and the key ID.
const KEY_FIELD: &str = "key.";

#[derive(Default)]
struct InstallForm {
    confirm: Option<Secret>,
    destination: String,
    keys: Vec<(String, Secret)>,
    staff: Vec<String>,
}

impl InstallForm {
    /// `None` for a field that the form does not have. An empty key field means that the key comes later.
    fn read(fields: Vec<(String, Secret)>) -> Option<Self> {
        let mut form = Self::default();
        for (name, value) in fields {
            match (name.as_str(), name.strip_prefix(KEY_FIELD)) {
                ("confirm", _) => form.confirm = Some(value),
                ("destination", _) => form.destination = value.expose().to_owned(),
                ("staff", _) if valid_staff(value.expose()) => form.staff.push(value.expose().to_owned()),
                (_, Some(id)) if valid_id(id) => {
                    if !value.expose().is_empty() {
                        form.keys.push((id.to_owned(), value));
                    }
                }
                _ => return None,
            }
        }
        Some(form)
    }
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

async fn install(
    State(s): State<AppState>,
    headers: HeaderMap,
    Path((package, digest)): Path<(String, String)>,
    form: Submitted<Vec<(String, Secret)>>,
) -> Page {
    let admin = Admin::open(&s, headers, "Review a plugin", true).await?;
    admin.require(valid_id(&package) && valid_digest(&digest))?;
    let refused = || admin.stop(StatusCode::BAD_REQUEST, "The form was not accepted. Nothing was changed.");
    let form = InstallForm::read(admin.form(form)?).ok_or_else(refused)?;
    let review = read_review(&admin, &package, &digest).await?;
    if !review.can_change {
        return Ok(admin.respond(StatusCode::SERVICE_UNAVAILABLE, admin.title, &review.notice()));
    }
    if review.detail.uninstall_pending {
        return Err(admin.stop(StatusCode::CONFLICT, UNINSTALL_PENDING));
    }
    if review.approvable(&digest) != Ok(form.destination.as_str()) {
        let body = format!(
            "{}{}",
            alert("The destination changed after you opened the review. Nothing was approved. Review this version again."),
            review_body(&admin, &package, &digest, &review, source(&admin, &package, &digest).await).await
        );
        return Ok(admin.respond(StatusCode::CONFLICT, admin.title, &body));
    }
    if form.keys.iter().any(|(id, _)| !review.detail.secrets().iter().any(|secret| secret.id == *id)) {
        return Err(refused());
    }
    admin.spend(form.confirm.as_ref().map(Secret::expose), "plugin-install", &install_target(&package, &digest, &form.destination))?;

    let body = approval(&review.detail.manifest, &digest, &form.destination).to_string().into_bytes();
    admin.or_stop(admin.send(Op::Approve, Method::Put, format!("{SERVICE}/{package}/{digest}/approval"), body).await)?;
    if let Err(fail) = admin.send(Op::Enable, Method::Post, format!("{SERVICE}/{package}/{digest}/enable"), vec![]).await {
        let body = format!(
            "{}<p><a href=\"{PACKAGES}/{package}/versions/{digest}\">Review this version again</a></p>",
            alert(&format!("The approval was saved, but the install did not finish. {}", fail.message))
        );
        return Ok(admin.respond(fail.status, admin.title, &body));
    }
    let label = review.detail.manifest.label();
    Ok(match set_up(&admin, &package, &review.detail, form).await {
        Ok(()) => changed(&admin, &package, StatusCode::OK, Message::good(&html_escape(&format!("{label} is installed.")))).await,
        Err((step, fail)) => {
            let text = format!(
                "{label} is installed, but the setup stopped at this step: {step}. {} Check the keys and the staff access on this page.",
                fail.message
            );
            changed(&admin, &package, fail.status, Message::bad(&html_escape(&text))).await
        }
    })
}

/// Saves the keys, then gives access. An error has the step that did not finish; later steps were not sent.
async fn set_up(admin: &Admin, package: &str, detail: &Detail, form: InstallForm) -> Result<(), (String, Fail)> {
    for (id, key) in form.keys {
        let label = detail.secrets().iter().find(|secret| secret.id == id).map_or(id.as_str(), |secret| secret.label.as_str());
        save_key(admin, package, &id, &key).await.map_err(|fail| (format!("save {label}"), fail))?;
    }
    let count = form.staff.len();
    for (index, staff) in form.staff.iter().enumerate() {
        set_access(admin, package, staff, true).await.map_err(|fail| (format!("give staff access, {index} of {count} done"), fail))?;
    }
    Ok(())
}

/// The service refuses a version without a current approval, so this page does not repeat that check.
async fn enable(State(s): State<AppState>, headers: HeaderMap, Path((package, digest)): Path<(String, String)>) -> Page {
    let admin = Admin::open(&s, headers, "Enable a plugin", true).await?;
    admin.require(valid_id(&package) && valid_digest(&digest))?;
    admin.or_stop(admin.send(Op::Enable, Method::Post, format!("{SERVICE}/{package}/{digest}/enable"), vec![]).await)?;
    let message = app_of(&package).map_or("Enabled. Check the keys and the staff access.".to_owned(), |app| {
        format!("Enabled. Choose the staff who can use {}.", words(app).name)
    });
    Ok(done(&admin, &package, &message).await)
}

async fn done(admin: &Admin, package: &str, message: &str) -> Response {
    changed(admin, package, StatusCode::OK, Message::good(&html_escape(message))).await
}

/// The package page with the result of a change. A failed read after the change must not hide the result.
async fn changed(admin: &Admin, package: &str, status: StatusCode, result: Message) -> Response {
    let result = result.focused().to_string();
    match admin.inventory().await {
        Ok(inventory) if inventory.installed(package).is_some() => package_view(admin, package, &inventory, status, &result).await,
        _ => admin.respond(status, admin.title, &format!("{result}<p><a href=\"{PACKAGES}/{package}\">Open {package}</a></p>")),
    }
}

// ── package page ─────────────────────────────────────────────────────────────

async fn package_page(State(s): State<AppState>, headers: HeaderMap, Path(package): Path<String>) -> Page {
    let admin = Admin::open(&s, headers, "Plugin", false).await?;
    admin.require(valid_id(&package))?;
    let inventory = admin.or_stop(admin.inventory().await)?;
    Ok(package_view(&admin, &package, &inventory, StatusCode::OK, "").await)
}

async fn package_view(admin: &Admin, package: &str, inventory: &Inventory, status: StatusCode, result: &str) -> Response {
    let Some(entry) = inventory.installed(package).filter(|_| inventory.knows(package)) else {
        let body = format!("{}<p><a href=\"{AVAILABLE}\">See the uploaded versions</a></p>", alert("That package is not installed."));
        return admin.respond(StatusCode::NOT_FOUND, admin.title, &body);
    };
    let digest = &entry.digest;
    let app = app_of(package);
    let licence = inventory.licence(package);
    let detail = admin.detail(package, digest).await.ok();
    let new_version = match app {
        Some(app) if detail.is_none() => admin.new_version(app, inventory).await,
        _ => None,
    };
    let newer = new_version.as_ref().map(|(_, detail)| detail);
    let pending = detail.as_ref().or(newer).is_some_and(|detail| detail.uninstall_pending);
    // Only a repeated uninstall can finish an uninstall, so nothing new is offered.
    let active = licence == Activation::Active && !pending;
    let keys = if app.is_some() { None } else { admin.keys(package).await.ok() };
    let access = admin.staff_with_access(package).await.ok();
    let members = admin.member_list().await;

    let heading = detail.as_ref().or(newer).map_or(package, |detail| detail.manifest.label());
    let body = package_body(&Package {
        entry,
        licence,
        detail: detail.as_ref(),
        new_version: new_version.as_ref(),
        pending,
        active,
        keys: keys.as_deref(),
        access: access.as_ref(),
        members: members.as_deref(),
    });
    admin.respond(status, heading, &format!("{result}{body}"))
}

/// What the page of an installed package shows. `None`: it could not be read.
struct Package<'a> {
    entry: &'a Entry,
    licence: Activation,
    detail: Option<&'a Detail>,
    new_version: Option<&'a (String, Detail)>,
    /// An uninstall started and did not finish.
    pending: bool,
    /// New keys and new access are possible.
    active: bool,
    keys: Option<&'a [Key]>,
    access: Option<&'a AccessList>,
    members: Option<&'a [Member]>,
}

fn package_body(shown: &Package<'_>) -> String {
    let Package { entry, licence, detail, new_version, pending, active, keys, access, members } = *shown;
    let Entry { package, digest, state } = entry;
    let app = app_of(package);
    let (notice, status) = if let Some(app) = app {
        let newer = new_version.map(|(_, detail)| detail);
        (app_notice(app, licence, true, detail.is_some_and(Detail::app_opens)), app_status(licence, *state, detail, newer))
    } else {
        (licence.notice(), installed_status(licence, *state, detail, keys))
    };
    let facts = detail.map_or(String::new(), |detail| {
        let destination = if app.is_some() {
            String::new()
        } else {
            format!("<dt>Destination</dt><dd>{}</dd>", detail.destination.as_deref().map_or("not configured".to_owned(), html_escape))
        };
        format!("<dt>Version</dt><dd>{}</dd>{destination}", html_escape(detail.manifest.version()))
    });
    let about = if detail.is_none() && !pending { new_version_notice(package, new_version) } else { String::new() };
    let actions = package_actions(entry, licence, detail, pending);
    let keys_card = if app.is_some() {
        String::new()
    } else {
        let content = if pending {
            "<p>Uninstall the plugin again to delete its saved keys.</p>".to_owned()
        } else {
            keys_section(package, active, detail, keys)
        };
        format!("<section class=\"card\" aria-labelledby=\"h-keys\"><h2 id=\"h-keys\">Keys</h2>{content}</section>")
    };
    format!(
        "{notice}<section class=\"card\" aria-labelledby=\"h-state\"><h2 id=\"h-state\">State</h2>\
         <dl><dt>Status</dt><dd>{}</dd>{facts}</dl>{about}{actions}\
         <details class=\"reveal\"><summary class=\"quiet-button\">Technical details</summary>\
         <dl><dt>Package</dt><dd>{package}</dd><dt>Digest</dt><dd><code>{digest}</code></dd></dl></details></section>\
         {keys_card}\
         <section class=\"card\" aria-labelledby=\"h-access\"><h2 id=\"h-access\">Staff access</h2>{}</section>",
        state_label(status),
        access_section(package, active, access, members),
    )
}

/// Why the page cannot show the installed version.
fn new_version_notice(package: &str, new_version: Option<&(String, Detail)>) -> String {
    match new_version.zip(app_of(package).map(words)) {
        Some(((new, detail), Words { name, work, kept, .. })) => format!(
            "{}<p><a href=\"{PACKAGES}/{package}/versions/{new}\">Review the new version</a></p>",
            Message::info(&format!(
                "Linchpin was updated and has a new version of {name}. Staff cannot open {work} until you approve and enable version {}. {kept} and staff access are kept.",
                html_escape(detail.manifest.version())
            ))
        ),
        None => alert("The package details could not be read. Load the page again."),
    }
}

/// The changes that this package can have now, and what each problem means for staff.
fn package_actions(entry: &Entry, licence: Activation, detail: Option<&Detail>, pending: bool) -> String {
    let Entry { package, digest, state } = entry;
    let current = detail.is_some_and(|detail| detail.approval_current);
    let mut notes = String::new();
    if pending {
        notes.push_str("<p>An uninstall started and did not finish. Staff cannot use this plugin. Uninstall it again to finish.</p>");
    }
    if detail.is_some() && !current {
        notes.push_str("<p>This version is not approved for the current configuration. Staff cannot use it. Review this version again.</p>");
    }
    if let Some(app) = app_of(package).filter(|_| licence != Activation::Active && detail.is_some_and(Detail::app_opens)) {
        let Words { name, own, .. } = words(app);
        notes.push_str(&format!(
            "<p>If you disable or uninstall {name} now, staff cannot open {own}. You need a current licence to enable or install {name} again.</p>"
        ));
    }
    let change = |path: &str, button| button_form(&format!("{PACKAGES}/{package}/{path}"), "", button);
    let mut actions = String::new();
    if *state == InstallState::Ready {
        // It can be enabled again, so it has no confirmation page and is not a danger button.
        actions += &change("disable", Button::soft("Disable"));
    } else if licence == Activation::Active && !pending && current {
        actions += &change(&format!("versions/{digest}/enable"), Button::main("Enable this version"));
    }
    if current {
        actions += &change(&format!("versions/{digest}/revoke"), Button::soft("Revoke approval"));
    }
    actions += &change("uninstall", Button::danger("Uninstall"));
    if app_of(package).is_none() || detail.is_some() {
        actions += &format!("<a href=\"{PACKAGES}/{package}/versions/{digest}\">Review this version</a>");
    }
    notes + &action_line(&actions)
}

fn keys_section(package: &str, active: bool, detail: Option<&Detail>, keys: Option<&[Key]>) -> String {
    let Some(keys) = keys else { return alert("The key status could not be read. Load the page again.") };
    if keys.is_empty() {
        return empty("This plugin does not use keys.");
    }
    let mut forms = String::new();
    let mut rows = vec![];
    for key in keys {
        let id = &key.id;
        let declared = detail.and_then(|detail| detail.secrets().iter().find(|secret| secret.id == *id));
        let words = declared.map_or(id.as_str(), |secret| secret.label.as_str());
        let label = html_escape(words);
        let required = declared.is_some_and(|secret| secret.required);
        let need = declared.map_or("", |_| if required { "<div>Required</div>" } else { "<div>Optional</div>" });
        let status = match key.status {
            KeyStatus::Configured => "Configured",
            KeyStatus::Missing if required => "Missing",
            KeyStatus::Missing => "Not saved",
            KeyStatus::Incomplete => "Not finished",
        };
        let help = match key.status {
            KeyStatus::Incomplete if active => {
                "<div>The last key change did not finish. Save or delete the key again, or uninstall the plugin.</div>"
            }
            KeyStatus::Incomplete => "<div>The last key change did not finish. Delete the key again, or uninstall the plugin.</div>",
            _ => "",
        };
        let delete = if key.status == KeyStatus::Missing {
            String::new()
        } else {
            button_form(&format!("{PACKAGES}/{package}/keys/{id}/delete"), "", Button::danger("Delete").named(&format!("Delete {words}")))
        };
        rows.push(vec![format!("{label}{need}{help}"), state_label(status), delete]);
        if active {
            // A missing key is the next step, so its form is open. A saved key stays as it is until a person asks.
            let (open, act) = if key.status == KeyStatus::Configured { ("", "Replace") } else { (" open", "Enter") };
            forms += &format!(
                "<details class=\"reveal\"{open}><summary class=\"quiet-button\">{}{act} {label}</summary>\
                 <form method=\"post\" action=\"{PACKAGES}/{package}/keys/{id}\" data-guard>{field}{save}</form></details>",
                icon(Icon::Draft),
                field = field(
                    &format!("key-{id}"),
                    &format!("New key for {label}"),
                    &format!("<input id=\"key-{id}\" name=\"value\" type=\"password\" autocomplete=\"off\" maxlength=\"4096\" required>"),
                    "<p class=\"muted\">A saved key is never shown again.</p>"
                ),
                save = Button::soft(&format!("Save {words}")).submit()
            );
        }
    }
    let columns = [Column::Name("Key"), Column::State("Status"), Column::Actions("Actions")];
    format!("{}{forms}", table("h-keys", &columns, rows))
}

fn access_section(package: &str, active: bool, access: Option<&AccessList>, members: Option<&[Member]>) -> String {
    let Some(access) = access else { return alert("The staff access list could not be read. Load the page again.") };
    // `name` and `detail` are plain text.
    let row = |id: &str, name: &str, detail: &str, granted: bool, member_active: bool| {
        let (status, change, to) = if granted { ("Has access", "Remove access", "for") } else { ("No access", "Give access", "to") };
        let form = if granted || active {
            button_form(
                &format!("{PACKAGES}/{package}/access"),
                &format!("<input type=\"hidden\" name=\"staff\" value=\"{id}\"><input type=\"hidden\" name=\"allow\" value=\"{}\">", !granted),
                Button::soft(change).named(format!("{change} {to} {name} {detail}").trim_end()),
            )
        } else {
            String::new()
        };
        let publisher = if app_of(package) == Some(AppPlugin::Draft) && granted {
            access.publishers.as_ref().map_or_else(String::new, |publishers| {
                let publishes = publishers.iter().any(|staff| staff == id);
                if !(publishes || active && member_active) {
                    return String::new();
                }
                let checked = if publishes { " checked" } else { "" };
                let accessible_name = html_escape(format!("Publishes templates: {name} {detail}").trim_end());
                let save = Button::soft("Save publishing access").named(format!("Save publishing access for {name} {detail}").trim_end()).submit();
                format!(
                    "<form method=\"post\" action=\"{PACKAGES}/{package}/publishers\">\
                     <input type=\"hidden\" name=\"staff\" value=\"{id}\">\
                     <label><input type=\"checkbox\" name=\"allow\" value=\"true\" aria-label=\"{accessible_name}\"{checked}> Publishes templates</label> {save}</form>"
                )
            })
        } else {
            String::new()
        };
        let below = if detail.is_empty() { String::new() } else { format!("<div>{}</div>", html_escape(detail)) };
        vec![format!("{}{below}", html_escape(name)), state_label(status), format!("{form}{publisher}")]
    };
    let mut rows = vec![];
    for member in members.unwrap_or_default().iter().filter(|member| valid_staff(&member.id)) {
        let granted = access.staff.contains(&member.id);
        // A disabled member cannot use a plugin. Show the member only to remove access.
        if granted || member.active {
            rows.push(row(&member.id, &member.display_name, &member.email, granted, member.active));
        }
    }
    // A removed member can still have saved access.
    for id in access.staff.iter().filter(|id| !members.unwrap_or_default().iter().any(|member| member.id == **id)) {
        rows.push(row(id, &format!("staff ID {id}"), "", true, false));
    }
    let note = if members.is_none() { alert("The member list could not be read. Only staff IDs that have access are shown.") } else { String::new() };
    let columns = [Column::Name("Person"), Column::State("Status"), Column::Actions("Actions")];
    let list = if rows.is_empty() { empty("No staff have access.") } else { table("h-access", &columns, rows) };
    format!("{note}{list}")
}

#[cfg(any(test, feature = "catalog"))]
fn example_members() -> [Member; 2] {
    let member = |id: &str, name: &str, email: &str| Member {
        id: id.repeat(32),
        email: email.to_owned(),
        display_name: name.to_owned(),
        is_admin: false,
        active: true,
        created_at: 0,
    };

    [member("a", "Harper Bell", "harper@example.com"), member("b", "Alexandra Montgomery-Whitfield", "alexandra.montgomery@example.com")]
}

#[cfg(any(test, feature = "catalog"))]
pub(super) fn assistant_access_example() -> String {
    access_section(AppPlugin::Assistant.package_id(), true, Some(&AccessList { staff: vec![], publishers: None }), Some(&example_members()))
}

/// The page of an installed plugin with synthetic data, for the catalog.
#[cfg(any(test, feature = "catalog"))]
pub(super) fn example() -> String {
    let vectors: Value =
        serde_json::from_str(include_str!("../../../../linchpin/contracts/firm-apps/fixtures/external-plugins/approval-vectors.json"))
            .expect("the test vectors are JSON");
    let manifest = Manifest::parse(vectors["manifests"]["existing_read"].as_str().expect("a manifest").as_bytes()).expect("a valid manifest");
    let (package, label) = (manifest.id().to_owned(), manifest.label().to_owned());
    let detail = Detail {
        manifest: Shown::Plugin(manifest),
        destination: Some("https://research.example.invalid".to_owned()),
        state: InstallState::Ready,
        approval_current: true,
        uninstall_pending: false,
    };
    let keys: Vec<Key> = detail.secrets().iter().map(|secret| Key { id: secret.id.clone(), status: KeyStatus::Configured }).collect();
    let members = example_members();
    let body = package_body(&Package {
        entry: &Entry { package, digest: "0".repeat(64), state: InstallState::Ready },
        licence: Activation::Active,
        detail: Some(&detail),
        new_version: None,
        pending: false,
        active: true,
        keys: Some(&keys),
        access: Some(&AccessList { staff: vec!["a".repeat(32)], publishers: None }),
        members: Some(&members),
    });
    format!("{}{body}", page_head("Plugin", &label))
}

// ── package changes ──────────────────────────────────────────────────────────

async fn disable(State(s): State<AppState>, headers: HeaderMap, Path(package): Path<String>) -> Page {
    let admin = Admin::open(&s, headers, "Disable a plugin", true).await?;
    admin.require(valid_id(&package))?;
    admin.or_stop(admin.send(Op::Disable, Method::Post, format!("{SERVICE}/{package}/disable"), vec![]).await)?;
    let message =
        app_of(&package).map(words).map_or("Disabled. Keys, approval and staff access are kept.".to_owned(), |Words { name, kept, .. }| {
            format!("Disabled. Staff cannot open {name} now. {kept}, approval and staff access are kept.")
        });
    Ok(done(&admin, &package, &message).await)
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
    let (question, button) = if let Some(app) = app_of(&package) {
        let Words { name, own, stays, .. } = words(app);
        (
            format!(
                "Uninstall {name}? This removes all staff access, so staff cannot open {own}. {stays} saved on your server. \
                 To open them again, install {name} and give staff access again. You need a current {name} licence to do this."
            ),
            format!("Uninstall {name}"),
        )
    } else {
        (
            format!("Uninstall {package}? This deletes its saved keys and removes all staff access. You cannot get the keys back."),
            "Uninstall and delete saved keys".to_owned(),
        )
    };
    confirm_page(&admin, "plugin-uninstall", &package, &question, &format!("{PACKAGES}/{package}/uninstall/confirm"), &button, &package)
}

async fn uninstall(State(s): State<AppState>, headers: HeaderMap, Path(package): Path<String>, form: Submitted<ConfirmForm>) -> Page {
    let admin = Admin::open(&s, headers, "Uninstall a plugin", true).await?;
    admin.require(valid_id(&package))?;
    admin.spend(admin.form(form)?.confirm.as_deref(), "plugin-uninstall", &package)?;
    admin.or_stop(admin.send(Op::Uninstall, Method::Post, format!("{SERVICE}/{package}/uninstall"), vec![]).await)?;
    let message = match app_of(&package).map(words) {
        Some(Words { name, stays, .. }) => format!("Uninstalled {name}. All staff access was removed. {stays} saved on your server."),
        None => format!("Uninstalled {package}. Its saved keys and staff access were deleted."),
    };
    Ok(admin.show(&format!("{message_2}<p><a href=\"{HOME}\">See the installed plugins</a></p>", message_2 = Message::info(&message))))
}

fn revoke_target(package: &str, digest: &str) -> String {
    format!("{package}:{digest}")
}

async fn revoke_confirm(State(s): State<AppState>, headers: HeaderMap, Path((package, digest)): Path<(String, String)>) -> Page {
    let admin = Admin::open(&s, headers, "Revoke approval", true).await?;
    admin.require(valid_id(&package) && valid_digest(&digest))?;
    let question = format!(
        "Revoke approval of {package}, version {digest}? This version cannot be enabled until an administrator approves it again. If it is in use, it is disabled now. Keys and staff access are kept."
    );
    confirm_page(
        &admin,
        "plugin-revoke-approval",
        &revoke_target(&package, &digest),
        &question,
        &format!("{PACKAGES}/{package}/versions/{digest}/revoke/confirm"),
        "Revoke approval",
        &package,
    )
}

async fn revoke(
    State(s): State<AppState>,
    headers: HeaderMap,
    Path((package, digest)): Path<(String, String)>,
    form: Submitted<ConfirmForm>,
) -> Page {
    let admin = Admin::open(&s, headers, "Revoke approval", true).await?;
    admin.require(valid_id(&package) && valid_digest(&digest))?;
    admin.spend(admin.form(form)?.confirm.as_deref(), "plugin-revoke-approval", &revoke_target(&package, &digest))?;
    admin.or_stop(admin.send(Op::RevokeApproval, Method::Delete, format!("{SERVICE}/{package}/{digest}/approval"), vec![]).await)?;
    Ok(done(&admin, &package, "Approval revoked. This version cannot be enabled until it is approved again. Keys and staff access are kept.").await)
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
    admin.or_stop(set_access(&admin, &package, &staff, allow).await)?;
    Ok(done(&admin, &package, if allow { "Access given." } else { "Access removed." }).await)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PublisherForm {
    staff: String,
    #[serde(default)]
    allow: bool,
}

async fn publisher(State(s): State<AppState>, headers: HeaderMap, Path(package): Path<String>, form: Submitted<PublisherForm>) -> Page {
    let admin = Admin::open(&s, headers, "Template publishing access", true).await?;
    admin.require(app_of(&package) == Some(AppPlugin::Draft))?;
    let PublisherForm { staff, allow } = admin.form(form)?;
    if !valid_staff(&staff) {
        return Err(admin.stop(StatusCode::NOT_FOUND, "That staff member was not found."));
    }
    let body = json!({"allow": allow}).to_string().into_bytes();
    admin.or_stop(admin.send(Op::Access, Method::Put, format!("{SERVICE}/{package}/publishers/{staff}"), body).await)?;
    Ok(done(&admin, &package, if allow { "Template publishing access given." } else { "Template publishing access removed." }).await)
}

async fn set_access(admin: &Admin, package: &str, staff: &str, allow: bool) -> Result<(), Fail> {
    let body = json!({"allow": allow}).to_string().into_bytes();
    admin.send(Op::Access, Method::Put, format!("{SERVICE}/{package}/access/{staff}"), body).await.map(|_| ())
}

async fn save_key(admin: &Admin, package: &str, id: &str, key: &Secret) -> Result<(), Fail> {
    let body = json!({"value": key.expose()}).to_string().into_bytes();
    admin.send(Op::SaveKey, Method::Put, format!("{SERVICE}/{package}/keys/{id}"), body).await.map(|_| ())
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
    admin.or_stop(save_key(&admin, &package, &secret, &key).await)?;
    Ok(done(&admin, &package, "Key saved. The next plugin call uses it. It is not shown again.").await)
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
    Ok(done(&admin, &package, "Key deleted.").await)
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
    fn an_app_manifest_must_be_exactly_a_known_app() {
        let good = json!({"schema": 2, "type": "app", "id": "linchpin.draft", "version": "1.0.0", "label": "Draft", "app": "draft"});
        assert!(AppInfo::read(good.clone()).is_some());
        let finance = json!({"schema": 2, "type": "app", "id": "linchpin.finance", "version": "1.0.0", "label": "Finance", "app": "finance"});
        assert!(AppInfo::read(finance).is_some());
        for (field, value) in [
            ("schema", json!(1)),
            ("type", json!("plugin")),
            ("id", json!("firm.demo")),
            ("app", json!("other")),
            // The ID of one app, and the name of another.
            ("app", json!("finance")),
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
