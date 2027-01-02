//! Axum router for the staff browser PWA (#274, #276, #277, #311).
//!
//! Every request is first checked against the configured hostname (ADR 0014);
//! a wrong `Host` returns 421 so the service never acts for a different firm.
//!
//! # Route map
//! | Path | Auth | Notes |
//! |------|------|-------|
//! | `GET /` | — | Redirect → `/login` |
//! | `GET /health` | — | Loopback probe |
//! | `GET /app/{manifest.webmanifest,sw.js,shell.js,shell.css,offline,icon-*.png}` | — | Public PWA assets |
//! | `GET /app/` | session | Home |
//! | `GET /app/profile` | session | Signed-in profile |
//! | `GET /app/admin` | admin | Settings directory only (no forms) |
//! | `GET /app/settings` | session | Personal settings and, for administrators, firm settings |
//! | `GET /app/admin/firm` | admin | Firm details (firm-name form) |
//! | `GET /app/admin/plan` | admin | Plan and usage + licence controls |
//! | `GET /app/admin/onboarding` | admin | Setup guidance |
//! | `POST /app/admin/{sign,share}/activate` | session | Receipt activation |
//! | `POST /app/admin/sign/invitation[/reset]` | admin | Firm default invitation subject and message (#384) |
//! | `GET /app/sign/api/defaults` | session | Firm default message for new drafts (#384) |
//! | `POST /app/admin/licence/code` | session | Activate by licence code (#311) |
//! | `POST /app/admin/licence/check` | session | Fetch licence receipt (#311) |
//! | `/app/admin/people/*` | admin | Member list, record, role, state, devices, recovery, Sign links, Draft access (#385) |
//! | `GET /app/{sign,share}` | session | Workspace frame; Share renders the compose page when configured |
//! | `GET /app/sign/{boot.js,sign.js,sign_bg.wasm}` | — | Sign module (404 when unconfigured) |
//! | `GET /app/share/{boot.js,share.js,share_bg.wasm}` | — | Share module (404 when unconfigured) |
//! | `GET /app/share/api/shares` | session | Proxy: list own shares (no Origin needed; absent or same-origin) |
//! | `DELETE /app/share/api/shares/{id}` | session | Proxy: delete own share (exact same-origin `Origin`) |
//! | `POST /app/share/api/shares` | session | Proxy: create share (64 KiB body) |
//! | `PUT /app/share/api/shares/{id}/objects/{o}/parts/{p}` | session | Proxy: upload part (8 MiB body) |
//! | `POST /app/share/api/shares/{id}/commit` | session | Proxy: commit share (4 KiB body) |
//! | `GET /app/draft` | session | Draft list (ADR 0026) |
//! | `POST /app/draft/*` | session | Draft pages for one item; IDs are in the form, never in the address |
//! | `POST /app/draft/api/{call}` | session | Calls of the editor page script |
//! | `GET /app/convert` | session | The Convert workspace |
//! | `GET /app/convert/{boot.js,worker-client.js,page-worker.js,convert.js,convert_bg.wasm}` | — | Convert module (404 when unconfigured) |
//! | `POST /app/convert/api/files` | session | One file in, its text out; the host keeps nothing (ADR 0020) |
//! | `GET /app/draft/{page.js,list.js,editor/*}` | — | Editor script and program files (404 when unconfigured) |

use crate::firm_sign::{FirmError, FirmForward};
use crate::licence::{LicenceAuthority, LicenceError, Receipt, licence_error_message};
use crate::people::{Members, ShareManagement};
use crate::plan::{PlanBridgeError, PlanExchange, product_name, render_plan_result};
use crate::share::{self, ForwardError, Method, ShareExchange, ShareForward, Upstream};
use axum::{
    Form, Router,
    body::{Body, Bytes},
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{HeaderMap, HeaderName, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
};
use icons::Icon;
use linchpin_auth_client::{
    Error as AuthError, MailStatus, Result as AuthResult, Secret, TlsMode,
    admission::{AdmissionError, Phase, PlanProduct, SignAdmission, SignGrant, SignOperation},
    plan::PlanSnapshot,
    session_bridge::{SessionBridge, SignProfile},
};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use ui::{Button, Message, field};

mod ai;
mod app_service;
mod assistant_admin;
mod assistant_plugin;
mod capture;
#[cfg(any(test, feature = "catalog"))]
pub mod catalog;
mod chat;
pub use assistant_admin::AssistantAdminGateway;
pub use assistant_plugin::AssistantGateway;
mod confirm;
mod convert;
mod draft;
pub(crate) mod firm_details;
pub(crate) mod icons;
mod menu;
mod onboarding;
mod people;
mod plugin_pages;
mod plugins;
mod research;
mod search;
mod share_sent;
pub(crate) mod sign;
mod signing;
pub(crate) mod ui;

/// Abstraction over session exchange so tests can inject a stub without
/// calling the network.
pub trait Exchange: Send + Sync + 'static {
    fn exchange(&self, token: Secret) -> AuthResult<()>;
    /// As `exchange`, also returning the user id and administrator role.
    /// Distinct from `Rejected`/`Expired`: `Denied` means role-based refusal.
    fn exchange_identity(&self, token: Secret) -> AuthResult<(String, bool)>;
    /// Auth TLS mode for this deployment. Fakes default to unavailable.
    fn tls_mode(&self) -> AuthResult<TlsMode> {
        Err(AuthError::Unavailable)
    }
    /// Whether Auth can send sign-in email now, and its last results. Fakes default to unavailable.
    fn mail_status(&self) -> AuthResult<MailStatus> {
        Err(AuthError::Unavailable)
    }
}

impl Exchange for SessionBridge {
    fn exchange(&self, token: Secret) -> AuthResult<()> {
        self.exchange(token).map(|_| ())
    }

    fn exchange_identity(&self, token: Secret) -> AuthResult<(String, bool)> {
        self.exchange_identity(token)
    }

    fn tls_mode(&self) -> AuthResult<TlsMode> {
        SessionBridge::tls_mode(self)
    }

    fn mail_status(&self) -> AuthResult<MailStatus> {
        SessionBridge::mail_status(self)
    }
}

/// Session-derived Sign credential and its validated self identity.
pub struct SignIdentity {
    pub delegated: Arc<Secret>,
    pub user_id: String,
    pub profile: SignProfile,
}

pub trait SignExchange: Send + Sync + 'static {
    fn exchange(&self, session: Secret) -> AuthResult<SignIdentity>;
}

impl SignExchange for SessionBridge {
    fn exchange(&self, session: Secret) -> AuthResult<SignIdentity> {
        self.exchange_sign_profile(session).map(|(delegated, user_id, profile)| SignIdentity {
            delegated: Arc::new(delegated.token),
            user_id,
            profile,
        })
    }
}

pub trait SignAuthorize: Send + Sync + 'static {
    fn check(
        &self,
        subject: &Secret,
        operation: SignOperation,
        phase: Phase,
        target_id: &str,
        owner: Option<&str>,
    ) -> Result<SignGrant, AdmissionError>;
}

impl SignAuthorize for SignAdmission {
    fn check(
        &self,
        subject: &Secret,
        operation: SignOperation,
        phase: Phase,
        target_id: &str,
        owner: Option<&str>,
    ) -> Result<SignGrant, AdmissionError> {
        self.check(subject, operation, phase, target_id, owner)
    }
}

#[derive(Clone)]
pub struct AppState {
    pub bridge: Arc<dyn Exchange>,
    /// Exact expected `Host` header value, e.g. `firm.example.ts.net`.
    pub expected_hostname: Arc<str>,
    /// `None` when plan management is not configured; plan routes then say so.
    pub plan: Option<Arc<dyn PlanExchange>>,
    /// `None` when browser Share is not configured.
    pub share: Option<Arc<ShareState>>,
    pub capture: Option<crate::capture::Capture>,
    /// `None` when browser Sign is not configured.
    pub sign: Option<Arc<SignState>>,
    /// The firm mail; `None` without a setting. It can also be off; see [`AppState::mail_on`].
    pub mail: Option<Arc<linchpin_sendmail::FirmMail>>,
    /// `None` when licence delivery is not configured.
    pub licence: Option<Arc<LicenceState>>,
    /// `None` when neither `firm_settings` nor `sign` is configured.
    pub firm_settings: Option<Arc<crate::firm_settings::FirmSettingsStore>>,
    /// Pending firm-name reviews; each one is used once, then removed.
    pub firm_reviews: Arc<FirmNameReviews>,
    /// Successful startup credential reads, shown on the admin page.
    pub credential_checks: CredentialChecks,
    /// Opaque deployment UUID from config (shown in admin, never a secret).
    pub deployment_id: Option<String>,
    /// Auth installation ID (shown in admin).
    pub auth_installation_id: String,
    /// Sign product installation ID (shown in admin, `None` when Sign is not configured).
    pub sign_installation_id: Option<String>,
    /// `None` when member administration is not configured; People then says so.
    pub members: Option<Arc<dyn Members>>,
    /// `None` when Share sender management is not configured.
    pub share_management: Option<Arc<dyn ShareManagement>>,
    /// Staff assistant (`answer-from-sources`); `None` fails closed with `not_entitled`.
    pub assistant: Option<Arc<crate::assistant::AssistantState>>,
    /// External Plugins management; `None` when it is not configured.
    pub plugins: Option<Arc<PluginState>>,
    /// `None` when browser Draft is not configured.
    pub draft: Option<Arc<crate::draft::DraftState>>,
    /// `None` when Convert is off.
    pub convert: Option<Arc<crate::convert::Convert>>,
    /// `None` when Finance is not configured.
    pub finance: Option<Arc<crate::app_service::AppService>>,
    /// `None` when Time is not configured.
    pub time: Option<Arc<crate::app_service::AppService>>,
}

pub use plugins::PluginState;

/// One startup credential read: whether it succeeded and when it was checked.
/// `None` means not checked (the read was not attempted or failed).
#[derive(Clone, Copy, Debug)]
pub struct CredentialCheck {
    /// Unix seconds of the successful read.
    pub checked_at: u64,
}

/// Current Unix time in seconds; 0 if the clock is before the epoch.
pub fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Unix seconds as a `<time>` element. It reads in UTC until the shell script shows the person's own time.
pub(crate) fn time_html(seconds: impl TryInto<i64>) -> String {
    let time = seconds.try_into().ok().and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0));
    time.map_or_else(
        || "unavailable".to_owned(),
        |time| format!("<time datetime=\"{}\" data-local>{}</time>", time.format("%Y-%m-%dT%H:%M:%SZ"), time.format("%Y-%m-%d %H:%M UTC")),
    )
}

/// Startup credential metadata for the admin page. Only successful reads are recorded.
#[derive(Clone, Debug, Default)]
pub struct CredentialChecks {
    pub auth: Option<CredentialCheck>,
    pub sign: Option<CredentialCheck>,
    pub share: Option<CredentialCheck>,
    pub plan_sign: Option<CredentialCheck>,
    pub plan_share: Option<CredentialCheck>,
    pub licence: Option<CredentialCheck>,
}

/// Licence delivery wiring: the authority and the deployment credential fingerprint.
pub struct LicenceState {
    pub authority: Arc<dyn LicenceAuthority>,
    /// First 16 hex chars of SHA-256(credential) for operator display.
    pub fingerprint: String,
    /// `None` when the stack has no folders for the installer.
    pub installer: Option<Arc<crate::installer::Installer>>,
}

/// Browser Sign wiring: Auth admission, hosted firm relay and page module.
pub struct SignState {
    pub exchange: Arc<dyn SignExchange>,
    pub admission: Arc<dyn SignAuthorize>,
    pub firm: Arc<dyn FirmForward>,
    pub files: Arc<share::ModuleFiles>,
    pub installation_id: String,
    pub drafts: Option<Arc<crate::sign_drafts::DraftStore>>,
    pub mail: Option<Arc<dyn linchpin_sendmail::MailTransport>>,
    pub records: Option<Arc<crate::sign_records::RecordStore>>,
    pub registration: Option<Arc<crate::sign_registration::Registrar>>,
}

impl SignState {
    /// The mail transport, if mail is on now.
    pub(crate) fn mail_on(&self) -> Option<&dyn linchpin_sendmail::MailTransport> {
        self.mail.as_deref().filter(|mail| mail.is_on())
    }
}

async fn registration_state(s: &AppState, user: &str) -> crate::sign_registration::SignState {
    use crate::sign_registration::SignState;
    let Some(sign) = &s.sign else { return SignState::NotRegistered };
    let mail_on = sign.mail_on().is_some();
    let Some(registration) = sign.registration.clone() else {
        return if mail_on { SignState::Ready { email: None, allowance: None } } else { SignState::EmailNeeded { email: None } };
    };
    let user = user.to_owned();
    tokio::task::spawn_blocking(move || registration.state(&user, mail_on)).await.unwrap_or(SignState::Unavailable)
}

fn staff_sign_available(sign: &SignState) -> bool {
    sign.registration.as_ref().is_none_or(|registration| registration.staff_may_use())
}

impl AppState {
    /// Whether firm mail is on now.
    fn mail_on(&self) -> bool {
        self.mail.as_deref().is_some_and(linchpin_sendmail::MailTransport::is_on)
    }
}

/// Browser Share wiring: session exchange, staff forwarder and the module.
pub struct ShareState {
    pub exchange: Arc<dyn ShareExchange>,
    pub forward: Arc<dyn ShareForward>,
    /// Recipient origin, emitted into `data-public-origin`.
    pub public_origin: String,
    pub files: Arc<share::ModuleFiles>,
}

/// Largest invitation form body. Each character is at most 4 UTF-8 bytes and each byte may be `%xx` (3 bytes),
/// so 12 bytes per character, for the subject and message limits, plus field names and the review token.
const INVITE_FORM_MAX: usize = (crate::invite_template::MESSAGE_MAX_CHARS + crate::invite_template::SUBJECT_MAX_CHARS) * 12 + 256;

pub fn routes(state: AppState) -> Router {
    routes_with_chat_pilot(state, false)
}

/// Enable only the synthetic Chat pilot. Requests still require a licensed loopback assistant.
pub fn routes_with_chat_pilot(state: AppState, enabled: bool) -> Router {
    routes_with_assistant_gateway(state, enabled, None)
}

pub fn routes_with_assistant_gateway(state: AppState, pilot: bool, assistant: Option<Arc<AssistantGateway>>) -> Router {
    routes_with_assistant_admin(state, pilot, assistant, None)
}

pub fn routes_with_assistant_admin(
    state: AppState,
    pilot: bool,
    assistant: Option<Arc<AssistantGateway>>,
    assistant_admin: Option<Arc<AssistantAdminGateway>>,
) -> Router {
    let admin_integration = assistant.as_ref().map(|_| assistant_admin::Integration(assistant_admin));
    let app = Router::new()
        .route("/", get(root))
        .route("/health", get(health))
        .route("/app/manifest.webmanifest", get(public))
        .route("/app/sw.js", get(public))
        .route("/app/shell.js", get(public))
        .route("/app/shell.css", get(public))
        .route("/app/offline", get(public))
        .route("/app/linchpin-favicon.svg", get(public))
        .route("/app/icon-192.png", get(public))
        .route("/app/icon-512.png", get(public))
        .route("/app/fonts/Geist-Regular.woff2", get(public))
        .route("/app/fonts/Geist-Medium.woff2", get(public))
        .route("/app/fonts/Geist-SemiBold.woff2", get(public))
        .route("/app/", get(home))
        .route("/app/search", get(search::form).post(search::results).layer(DefaultBodyLimit::max(4096)))
        .route("/app/profile", get(profile))
        .route("/app/settings", get(settings))
        .route("/app/admin", get(admin))
        .route("/app/admin/firm", get(firm_details::show))
        // Fifty lawyers with the longest values, each one typed and as the page showed it.
        .route("/app/admin/firm/save", post(firm_details::save).layer(DefaultBodyLimit::max(512 * 1024)))
        .route("/app/admin/firm/lawyer/remove", get(firm_details::remove_confirm).post(firm_details::remove).layer(DefaultBodyLimit::max(4096)))
        .route("/app/admin/plan", get(admin_plan))
        .route("/app/admin/onboarding", get(onboarding::show))
        .route("/app/admin/signing", get(admin_signing).post(signing::submit).layer(DefaultBodyLimit::max(4096)))
        .route("/app/admin/signing/confirm", get(signing::confirm_action))
        .route("/app/admin/sharing", get(admin_sharing))
        .route("/app/admin/email", get(admin_email))
        .route("/app/admin/ai", get(ai::settings))
        .route("/app/admin/ai/configure", post(ai::configure).layer(DefaultBodyLimit::max(8192)))
        .route("/app/admin/ai/test", post(ai::test).layer(DefaultBodyLimit::max(256)))
        .route("/app/admin/system", get(admin_system))
        // Specific licence routes BEFORE the {product} wildcard.
        .route("/app/admin/licence/code", post(licence_code).layer(DefaultBodyLimit::max(8192)))
        .route("/app/admin/licence/check", post(licence_check).layer(DefaultBodyLimit::max(8192)))
        .route("/app/admin/sign/invitation/review", post(invite_review).layer(DefaultBodyLimit::max(INVITE_FORM_MAX)))
        .route("/app/admin/sign/invitation/confirm", post(invite_confirm).layer(DefaultBodyLimit::max(INVITE_FORM_MAX)))
        .route("/app/admin/sign/invitation/reset", post(invite_reset).layer(DefaultBodyLimit::max(1024)))
        .route("/app/admin/sign/invitation/reset/confirm", post(invite_reset_confirm).layer(DefaultBodyLimit::max(1024)))
        .route("/app/admin/{product}/activate", post(activate).layer(DefaultBodyLimit::max(8192)))
        .merge(capture::routes(state.clone()))
        .route("/app/sign", get(sign_frame))
        .route("/app/sign/drafts", get(sign::lists::drafts).post(sign::lists::drafts_filtered).layer(DefaultBodyLimit::max(4096)))
        .route("/app/sign/records", get(sign::lists::records).post(sign::lists::records_filtered).layer(DefaultBodyLimit::max(4096)))
        .route("/app/sign/records/{id}/delete", get(sign::lists::delete_confirm).post(sign::lists::delete).layer(DefaultBodyLimit::max(1024)))
        .route("/app/sign/boot.js", get(sign_asset))
        .route("/app/sign/sign.js", get(sign_asset))
        .route("/app/sign/sign_bg.wasm", get(sign_asset))
        .route("/app/sign/worker-client.js", get(sign_asset))
        .route("/app/sign/page-worker.js", get(sign_asset))
        .route("/app/sign/api/destination", get(sign::destination))
        .route("/app/sign/api/defaults", get(sign::defaults))
        .route("/app/sign/api/drafts", get(sign::list).post(sign::create))
        .route("/app/sign/api/drafts/{id}", get(sign::read).put(sign::save).delete(sign::delete))
        .route("/app/sign/api/drafts/{id}/send", post(sign::send))
        .route("/app/sign/api/drafts/{id}/status", get(sign::status))
        .route("/app/sign/api/drafts/{id}/invitations", post(sign::invitations))
        .route("/app/sign/api/records", get(sign::records_list))
        .route("/app/sign/api/records/{id}", get(sign::record_meta).delete(sign::record_delete))
        .route("/app/sign/api/records/{id}/{kind}", get(sign::record_artifact))
        .route("/app/share", get(share_frame))
        .route("/app/share/sent", get(share_sent::list))
        .route("/app/share/sent/{id}/delete", get(share_sent::delete_confirm).post(share_sent::delete).layer(DefaultBodyLimit::max(1024)))
        .route("/app/share/boot.js", get(share_asset))
        .route("/app/share/share.js", get(share_asset))
        .route("/app/share/share_bg.wasm", get(share_asset))
        .route("/app/share/api/shares", get(share_list).post(share_create).layer(DefaultBodyLimit::max(65_536)))
        .route("/app/share/api/shares/{id}", delete(share_delete))
        .route("/app/share/api/shares/{id}/objects/{o}/parts/{p}", put(share_part).layer(DefaultBodyLimit::max(8_325_104)))
        .route("/app/share/api/shares/{id}/commit", post(share_commit).layer(DefaultBodyLimit::max(4096)))
        .merge(people::routes())
        .merge(plugins::routes())
        .merge(plugin_pages::routes())
        .merge(research::routes(assistant.clone()))
        .merge(draft::routes())
        .merge(app_service::routes());
    let app = if assistant.is_none() {
        app.route("/app/assistant/api/preflight", post(crate::assistant::preflight).layer(DefaultBodyLimit::max(65536)))
            .route("/app/assistant/api/runs", post(crate::assistant::runs).layer(DefaultBodyLimit::max(65536)))
    } else {
        app
    };
    let app = match assistant {
        Some(gateway) => app
            .merge(assistant_plugin::routes(Arc::clone(&gateway)))
            .layer(axum::middleware::from_fn_with_state((state.clone(), gateway), assistant_plugin::menu)),
        None if pilot => app.merge(chat::routes(&state)).layer(axum::middleware::from_fn_with_state(state.clone(), chat::menu)),
        None => app,
    };
    let app = app
        .merge(convert::routes())
        .route("/app/{*path}", get(not_found))
        .layer(axum::middleware::from_fn_with_state(state.clone(), menu::find))
        .with_state(state);
    match admin_integration {
        Some(integration) => app.layer(axum::Extension(integration)),
        None => app,
    }
}

// ── host and origin guards ───────────────────────────────────────────────────

/// `true` when the `Host` header matches the configured hostname exactly.
/// Absent or multi-valued host is always rejected.
fn host_ok(headers: &HeaderMap, expected: &str) -> bool {
    let mut values = headers.get_all(header::HOST).iter();
    let Some(v) = values.next() else { return false };
    if values.next().is_some() {
        return false;
    }
    v.to_str().map(|s| s == expected).unwrap_or(false)
}

/// Every POST requires exactly one same-origin `Origin` value.
fn exact_origin(headers: &HeaderMap, host: &str) -> bool {
    let mut values = headers.get_all(header::ORIGIN).iter();
    let Some(value) = values.next() else { return false };
    values.next().is_none() && value.to_str().is_ok_and(|origin| origin == format!("https://{host}"))
}

fn single_header_is(headers: &HeaderMap, name: header::HeaderName, expected: &str) -> bool {
    let mut values = headers.get_all(name).iter();
    let Some(value) = values.next() else { return false };
    values.next().is_none() && value.to_str().is_ok_and(|value| value == expected)
}

fn misdirected() -> Response {
    (StatusCode::MISDIRECTED_REQUEST, "misdirected request").into_response()
}

// ── session gate ─────────────────────────────────────────────────────────────

/// Host check, cookie parse and session exchange for every protected route.
/// Returns `(token, is_admin)`, or the response to send.
/// A rejected session is 401; an unreachable Auth is 503, so a staff
/// member can tell "signed out" from "disconnected".
async fn gate(s: &AppState, headers: &HeaderMap) -> Result<(String, bool), Box<Response>> {
    identity(s, headers).await.map(|(token, _, is_admin)| (token, is_admin))
}

/// As `gate`, also returning the Auth user id: `(token, user_id, is_admin)`.
async fn identity(s: &AppState, headers: &HeaderMap) -> Result<(String, String, bool), Box<Response>> {
    if !host_ok(headers, &s.expected_hostname) {
        return Err(Box::new(misdirected()));
    }
    let Some(token) = session_cookie(headers) else { return Err(Box::new(signed_out())) };
    let bridge = s.bridge.clone();
    let copy = token.clone();
    match tokio::task::spawn_blocking(move || bridge.exchange_identity(Secret::from_string(copy))).await {
        Ok(Ok((user_id, is_admin))) => Ok((token, user_id, is_admin)),
        Ok(Err(AuthError::Rejected | AuthError::Expired | AuthError::AccountDisabled | AuthError::DeviceRevoked)) => Err(Box::new(signed_out())),
        // A role refusal from Auth is 403, not "disconnected".
        Ok(Err(AuthError::Denied)) => Err(Box::new(admin_only())),
        Ok(Err(_)) | Err(_) => Err(Box::new(disconnected())),
    }
}

/// Host check, cookie parse and admin-role session exchange for every `/app/admin/*` route.
/// Returns `(session_token, user_id)`, or the response to send.
/// A rejected session is 401; a staff (non-admin) session is 403; Auth unavailable is 503.
/// Every `/app/admin/*` route MUST call this instead of `gate`.
async fn admin_gate(s: &AppState, headers: &HeaderMap) -> Result<(String, String), Box<Response>> {
    match identity(s, headers).await? {
        (token, user_id, true) => Ok((token, user_id)),
        (_, _, false) => Err(Box::new(admin_only())),
    }
}

fn admin_only() -> Response {
    bare(
        StatusCode::FORBIDDEN,
        "Administrators only",
        "<h1>Administrators only</h1><p>This area requires a firm administrator account.</p><p><a href=\"/app/\">Back to home</a></p>",
    )
}

pub(crate) fn session_cookie(headers: &HeaderMap) -> Option<String> {
    const NAME: &str = "__Host-auth-session";
    let mut found: Option<String> = None;
    for line in headers.get_all(header::COOKIE) {
        for entry in line.to_str().ok()?.split(';') {
            let Some((key, value)) = entry.trim().split_once('=') else { continue };
            if key == NAME {
                if found.is_some() {
                    return None;
                } // duplicate — reject
                if value.is_empty() || value.len() > 256 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return None;
                }
                found = Some(value.to_owned());
            }
        }
    }
    found
}

// ── plain handlers ───────────────────────────────────────────────────────────

async fn root(State(s): State<AppState>, headers: HeaderMap) -> Response {
    if !host_ok(&headers, &s.expected_hostname) {
        return misdirected();
    }
    (StatusCode::FOUND, [(header::LOCATION, "/login")]).into_response()
}

async fn health() -> Response {
    // No host check: only reachable on loopback by the operator.
    (StatusCode::OK, "ok").into_response()
}

async fn not_found(State(s): State<AppState>, headers: HeaderMap) -> Response {
    match gate(&s, &headers).await {
        Ok((token, _)) => missing(&Shell::read(&s).await.signed_in(&token)),
        Err(r) => *r,
    }
}

fn missing(shell: &Shell) -> Response {
    page(StatusCode::NOT_FOUND, "Page not found", "", shell, "<h1>Page not found</h1><p><a href=\"/app/\">Go to the home page</a></p>")
}

// ── public assets ────────────────────────────────────────────────────────────

const MANIFEST: &str = include_str!("../assets/manifest.webmanifest");
const SERVICE_WORKER: &str = include_str!("../assets/sw.js");
const SHELL_JS: &str = concat!("(function () {\n", include_str!("../assets/choices.js"), "\n", include_str!("../assets/shell.js"), "\n})();");
// Browser chrome needs literal colours even though the page uses CSS variables.
static CANVAS_COLOURS: std::sync::LazyLock<[&str; 2]> = std::sync::LazyLock::new(|| {
    let mut colours = include_str!("../../../assets/browser-tokens.css")
        .lines()
        .filter_map(|line| line.trim().strip_prefix("--surface-canvas: ")?.split_once(';').map(|(value, _)| value));
    [colours.next().expect("light canvas"), colours.next().expect("dark canvas")]
});
const SHELL_CSS: &str = concat!(include_str!("../../../assets/browser-tokens.css"), "\n", include_str!("../assets/shell.css"));
const OFFLINE: &str = include_str!("../assets/offline.html");
const BRAND_MARK: &str = include_str!("../assets/linchpin-favicon.svg");
const ICON_192: &[u8] = include_bytes!("../assets/icon-192.png");
const ICON_512: &[u8] = include_bytes!("../assets/icon-512.png");
const GEIST_REGULAR_WOFF2: &[u8] = include_bytes!("../assets/fonts/Geist-Regular.woff2");
const GEIST_MEDIUM_WOFF2: &[u8] = include_bytes!("../assets/fonts/Geist-Medium.woff2");
const GEIST_SEMIBOLD_WOFF2: &[u8] = include_bytes!("../assets/fonts/Geist-SemiBold.woff2");

/// One handler for every public asset. None of them carries user data.
async fn public(State(s): State<AppState>, headers: HeaderMap, uri: axum::http::Uri) -> Response {
    if !host_ok(&headers, &s.expected_hostname) {
        return misdirected();
    }
    let (kind, cache, body): (&str, &str, Vec<u8>) = match uri.path() {
        "/app/manifest.webmanifest" => ("application/manifest+json", "no-store", MANIFEST.into()),
        // The cache name carries the version, so each release is a new worker.
        "/app/sw.js" => ("text/javascript; charset=utf-8", "no-store", SERVICE_WORKER.replace("__VERSION__", env!("CARGO_PKG_VERSION")).into()),
        "/app/shell.js" => ("text/javascript; charset=utf-8", "no-cache", SHELL_JS.into()),
        "/app/shell.css" => ("text/css; charset=utf-8", "no-cache", SHELL_CSS.into()),
        "/app/offline" => ("text/html; charset=utf-8", "no-cache", OFFLINE.into()),
        "/app/linchpin-favicon.svg" => ("image/svg+xml", "no-cache", BRAND_MARK.into()),
        "/app/icon-192.png" => ("image/png", "no-cache", ICON_192.into()),
        "/app/icon-512.png" => ("image/png", "no-cache", ICON_512.into()),
        "/app/fonts/Geist-Regular.woff2" => ("font/woff2", "no-cache", GEIST_REGULAR_WOFF2.into()),
        "/app/fonts/Geist-Medium.woff2" => ("font/woff2", "no-cache", GEIST_MEDIUM_WOFF2.into()),
        "/app/fonts/Geist-SemiBold.woff2" => ("font/woff2", "no-cache", GEIST_SEMIBOLD_WOFF2.into()),
        _ => return (StatusCode::NOT_FOUND, [(header::CONTENT_TYPE, "text/plain")], Vec::new()).into_response(),
    };
    let mut res = (StatusCode::OK, [(header::CONTENT_TYPE, kind), (header::CACHE_CONTROL, cache), (NOSNIFF, "nosniff")], body).into_response();
    if uri.path() == "/app/sw.js" {
        // Lets the worker control all of /app/.
        res.headers_mut().insert("Service-Worker-Allowed", "/app/".parse().expect("static header value"));
    }
    res
}

// ── session pages ────────────────────────────────────────────────────────────

async fn home(State(s): State<AppState>, headers: HeaderMap) -> Response {
    let (token, user, is_admin) = match identity(&s, &headers).await {
        Ok(identity) => identity,
        Err(r) => return *r,
    };
    if let Some(store) = s.firm_settings.clone() {
        // The first visit ends an invitation. A failure only leaves the old status in People.
        let _ = tokio::task::spawn_blocking(move || store.record_visit(&user)).await;
    }
    let shell = Shell::read(&s).await.signed_in(&token);
    let mut tasks = String::new();
    let mut missing = String::new();
    for (set_up, href, label, hint, name) in [
        (shell.share, "/app/share", "Share files", "Send a protected link", "Share"),
        (shell.sign, "/app/sign", "Request signatures", "Prepare a document for signing", "Sign"),
    ] {
        if set_up {
            tasks.push_str(&format!("<li><a class=\"workspace-item\" href=\"{href}\"><strong>{label}</strong><span>{hint}</span></a></li>"));
        } else {
            missing.push_str(&format!("<p class=\"muted\">{name} is not set up on this server.</p>"));
        }
    }
    if shell.draft {
        tasks.push_str("<li><a class=\"workspace-item\" href=\"/app/draft\"><strong>Draft a court document</strong><span>Choose a document, then write in the editor</span></a></li>");
    }
    if shell.convert {
        tasks.push_str("<li><a class=\"workspace-item\" href=\"/app/convert\"><strong>Convert a file to text</strong><span>Get the text from a PDF or Word file</span></a></li>");
    }
    if shell.record {
        tasks.push_str("<li><a class=\"workspace-item\" href=\"/app/capture\" data-open-tool=\"record\"><strong>Record a meeting</strong><span>Record, transcribe and find what was said</span></a></li>");
    }
    let tasks = if tasks.is_empty() { tasks } else { format!("<ul class=\"workspace-items\">{tasks}</ul>") };
    let search = search::search_box("", "");
    let setup = if is_admin { onboarding::next(&s, &token).await } else { String::new() };
    let main = format!("<h1>Linchpin</h1>{search}{setup}<h2>What do you want to do?</h2>{tasks}{missing}");
    let response = page(StatusCode::OK, "Home", "home", &shell, &main);
    navigation(response, &headers, &session_tag(&token))
}

// Equality only: this tag cannot authenticate a request. A different browser
// session must never be able to reopen another session's in-memory draft.
pub(crate) fn session_tag(token: &str) -> String {
    Sha256::digest(token.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect()
}

fn navigation(mut response: Response, headers: &HeaderMap, tag: &str) -> Response {
    if single_header_is(headers, HeaderName::from_static("x-linchpin-navigation"), "1")
        && let Ok(value) = tag.parse()
    {
        response.headers_mut().insert("x-linchpin-session-tag", value);
    }
    response
}

async fn profile(State(s): State<AppState>, headers: HeaderMap) -> Response {
    let (token, is_admin) = match gate(&s, &headers).await {
        Ok(identity) => identity,
        Err(r) => return *r,
    };
    // shortcut: Auth returns no display name to the session bridge; show the
    // state and send the person to Auth for account, passkeys and sign-out.
    let shell = Shell::read(&s).await.signed_in(&token);
    let response = page(
        StatusCode::OK,
        "Profile",
        "profile",
        &shell,
        &format!(
            "<h1>Profile</h1><p>You are signed in.</p>\
             <p><a href=\"/\">Manage your account, passkeys and sign out</a></p>{}",
            if is_admin { "<p><a href=\"/app/settings\">Settings</a></p>" } else { "" }
        ),
    );
    navigation(response, &headers, &session_tag(&token))
}

async fn settings(State(s): State<AppState>, headers: HeaderMap) -> Response {
    let (token, is_admin) = match gate(&s, &headers).await {
        Ok(identity) => identity,
        Err(r) => return *r,
    };
    render_settings(&s, &headers, token, is_admin).await
}

// Shell navigation rejects redirects. Keep the old address behind its admin gate.
async fn admin(State(s): State<AppState>, headers: HeaderMap) -> Response {
    let (token, _) = match admin_gate(&s, &headers).await {
        Ok(identity) => identity,
        Err(r) => return *r,
    };
    render_settings(&s, &headers, token, true).await
}

async fn render_settings(s: &AppState, headers: &HeaderMap, token: String, is_admin: bool) -> Response {
    let firm = read_firm_name(s).await;
    let mut personal = Vec::new();
    if let Some(status) = assistant_plugin::personal_settings_status(&token) {
        personal.push(("/app/settings/ai", "My AI connections", status));
    }
    if s.capture.is_some() {
        personal.push((capture::RETENTION_PAGE, "My recordings", "Audio retention"));
    }
    let mut body = String::new();
    if !personal.is_empty() {
        body = format!(r#"<section class="card"><h2>My settings</h2>{}</section>"#, settings_list(&personal));
    }
    if is_admin {
        body += &settings_directory(s, &firm);
    } else if body.is_empty() {
        body += "<p>Workspace settings are not available yet.</p>";
    }
    let current = if is_admin { "/app/settings" } else { "settings" };
    let shell = Shell::new(s, firm).signed_in(&token);
    let main = format!("<h1>Settings</h1>{body}");
    navigation(page(StatusCode::OK, "Settings", current, &shell, &main), headers, &session_tag(&token))
}

const SIGN_UNAVAILABLE: &str = "<h1>Sign</h1><p>Sign is not available yet. It is not set up on this server.</p>";
const SHARE_UNAVAILABLE: &str = "<h1>Share</h1><p>Share is not available yet. It is not set up on this server.</p>";

async fn sign_frame(State(s): State<AppState>, headers: HeaderMap) -> Response {
    let (token, _) = match gate(&s, &headers).await {
        Ok(identity) => identity,
        Err(r) => return *r,
    };
    let shell = Shell::read(&s).await.signed_in(&token);
    let main = match &s.sign {
        Some(sign) if staff_sign_available(sign) => SIGN_WORKSPACE
            .replace("<!-- plugins -->", &plugin_pages::tools_entry(&shell, "sign", "Sign"))
            .replace("<!-- seal notice -->", &Message::warn(signing::SEAL_NOTICE).to_string()),
        Some(_) => format!("<h1>Request signatures</h1>{}", Message::info("Sign is not ready. Ask your administrator.")),
        None => SIGN_UNAVAILABLE.to_owned(),
    };
    let response = page(StatusCode::OK, "Sign", "sign", &shell, &main);
    navigation(response, &headers, &session_tag(&token))
}

/// The page contract for `/app/sign`; element IDs are shared with the WASM module.
const SIGN_WORKSPACE: &str = include_str!("../assets/sign-workspace.html");

const MODULE_BOOT_JS: &str = include_str!("../assets/module-boot.js");
/// The page drawing of Sign and Convert, away from the page's own thread.
const PAGE_WORKER_CLIENT: &str = include_str!("../assets/page-worker-client.js");
const PAGE_WORKER: &str = include_str!("../assets/page-worker.js");

const JAVASCRIPT: &str = "text/javascript; charset=utf-8";

fn module_script(script: &'static str) -> Response {
    (StatusCode::OK, [(header::CONTENT_TYPE, JAVASCRIPT), (header::CACHE_CONTROL, "no-cache"), (NOSNIFF, "nosniff")], script).into_response()
}

/// The browser asks each time, but downloads a module file again only after it changed: the Sign module is
/// over 6 MB. The tag is weak, because the compressed and the plain file share it.
fn module_file(headers: &HeaderMap, kind: &'static str, file: &share::ModuleFile) -> Response {
    let has = |name: HeaderName, wanted: &dyn Fn(&str) -> bool| {
        headers.get_all(name).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(',')).any(|item| wanted(item.trim()))
    };
    let same = [(header::CACHE_CONTROL, "no-cache"), (header::VARY, "accept-encoding"), (header::ETAG, file.tag())];
    if has(header::IF_NONE_MATCH, &|tag| tag == file.tag()) {
        return (StatusCode::NOT_MODIFIED, same).into_response();
    }
    let head = [(header::CONTENT_TYPE, kind), (NOSNIFF, "nosniff")];
    // A browser never sends "gzip;q=0". A client that does gets the plain file.
    if has(header::ACCEPT_ENCODING, &|coding| coding == "gzip") {
        return (StatusCode::OK, same, head, [(header::CONTENT_ENCODING, "gzip")], file.gzip()).into_response();
    }
    (StatusCode::OK, same, head, file.plain()).into_response()
}

async fn sign_asset(State(s): State<AppState>, headers: HeaderMap, uri: axum::http::Uri) -> Response {
    if !host_ok(&headers, &s.expected_hostname) {
        return misdirected();
    }
    let Some(sign) = &s.sign else { return missing(&Shell::guest()) };
    let script = match uri.path() {
        "/app/sign/boot.js" => MODULE_BOOT_JS,
        "/app/sign/worker-client.js" => PAGE_WORKER_CLIENT,
        "/app/sign/page-worker.js" => PAGE_WORKER,
        "/app/sign/sign.js" => return module_file(&headers, JAVASCRIPT, &sign.files.js),
        _ => return module_file(&headers, "application/wasm", &sign.files.wasm),
    };
    module_script(script)
}

// ── Sign: self-owned submission relay (#278) ─────────────────────────────────

fn sign_front(s: &AppState, headers: &HeaderMap, post: bool) -> Result<(Arc<SignState>, String), Box<Response>> {
    if !host_ok(headers, &s.expected_hostname) {
        return Err(Box::new(misdirected()));
    }
    if post && !exact_origin(headers, &s.expected_hostname) {
        return Err(Box::new(api_error(StatusCode::FORBIDDEN, "forbidden_origin")));
    }
    let Some(session) = session_cookie(headers) else { return Err(Box::new(api_error(StatusCode::UNAUTHORIZED, "signed_out"))) };
    let Some(sign) = s.sign.clone() else { return Err(Box::new(missing(&Shell::guest()))) };
    if !staff_sign_available(&sign) {
        return Err(Box::new(api_error(StatusCode::SERVICE_UNAVAILABLE, "sign_not_ready")));
    }
    Ok((sign, session))
}

async fn sign_identity(sign: &SignState, session: String) -> Result<SignIdentity, Box<Response>> {
    let exchange = sign.exchange.clone();
    match tokio::task::spawn_blocking(move || exchange.exchange(Secret::from_string(session))).await {
        Ok(Ok(identity)) => Ok(identity),
        Ok(Err(AuthError::Rejected | AuthError::Expired | AuthError::AccountDisabled | AuthError::DeviceRevoked)) => {
            Err(Box::new(api_error(StatusCode::UNAUTHORIZED, "signed_out")))
        }
        Ok(Err(_)) | Err(_) => Err(Box::new(api_error(StatusCode::SERVICE_UNAVAILABLE, "disconnected"))),
    }
}

fn admission_error(error: AdmissionError) -> Response {
    match error {
        AdmissionError::Denied => api_error(StatusCode::FORBIDDEN, "not_permitted"),
        AdmissionError::Unavailable => api_error(StatusCode::SERVICE_UNAVAILABLE, "disconnected"),
    }
}

fn sign_firm_error(error: FirmError) -> Response {
    match error {
        FirmError::Invalid => api_error(StatusCode::BAD_REQUEST, "invalid_request"),
        FirmError::NotSent => api_error(StatusCode::SERVICE_UNAVAILABLE, "service_unavailable"),
        FirmError::Unknown => api_error(StatusCode::GATEWAY_TIMEOUT, "outcome_unknown"),
        FirmError::TooLarge => api_error(StatusCode::BAD_GATEWAY, "invalid_response"),
        FirmError::Throttled => api_error(StatusCode::TOO_MANY_REQUESTS, "rate_limited"),
        FirmError::NotAccepted | FirmError::NotYourTurn => api_error(StatusCode::CONFLICT, "not_accepted"),
    }
}

async fn share_frame(State(s): State<AppState>, headers: HeaderMap) -> Response {
    let (token, _) = match gate(&s, &headers).await {
        Ok(identity) => identity,
        Err(r) => return *r,
    };
    let tag = session_tag(&token);
    let shell = Shell::read(&s).await.signed_in(&token);
    let response = match &s.share {
        None => page(StatusCode::OK, "Share", "share", &shell, SHARE_UNAVAILABLE),
        Some(share) => {
            page(StatusCode::OK, "Share", "share", &shell, &share_compose(&share.public_origin, &plugin_pages::tools_entry(&shell, "share", "Share")))
        }
    };
    navigation(response, &headers, &tag)
}

/// The page contract for `/app/share`. Element ids are the contract with the WASM module.
/// `tools` is the HTML of the Tools panel's sections. Without any, there is no Tools panel.
fn share_compose(public_origin: &str, tools: &str) -> String {
    use linchpin_share_workflow::wire::{DEFAULT_EXPIRY, EXPIRY_CHOICES, EXPIRY_LABELS};
    let origin = html_escape(public_origin);
    let tools = if tools.is_empty() {
        String::new()
    } else {
        format!(
            "<section class=\"product-panel product-tools\" aria-label=\"Tools\" data-product-tabs=\"share-tools\"><h2>Tools</h2>{tools}</section>"
        )
    };
    let expiry_options: String = EXPIRY_CHOICES
        .iter()
        .zip(EXPIRY_LABELS)
        .map(|(&secs, label)| {
            let selected = if secs == DEFAULT_EXPIRY { " selected" } else { "" };
            format!("<option value=\"{secs}\"{selected}>{label}</option>")
        })
        .collect();
    format!(
        "<h1>Share</h1>\
         <p id=\"share-needs-js\" role=\"status\">Loading Share…</p>\
         <noscript><p>Share needs JavaScript and WebAssembly. Turn them on to continue.</p></noscript>\
         <section id=\"share-compose\" hidden data-public-origin=\"{origin}\">\
         <form id=\"share-form\" data-guard data-review-form>\
         <div class=\"product-grid\" data-workspace-name=\"Share\">\
         <section class=\"product-panel product-workspace\" data-panel-name=\"Share setup\" data-short-name=\"Setup\" aria-label=\"Share workspace\" data-product-tabs=\"share-workspace\"><h2>Workspace</h2>\
         <details open data-product-tab><summary>Share setup</summary>\
         <fieldset id=\"share-file-fields\" aria-labelledby=\"share-files-h\"><h3 id=\"share-files-h\" class=\"section-name\">Files</h3>\
         <ul id=\"share-file-list\" class=\"rows\" aria-labelledby=\"share-files-h\"></ul>\
         <label class=\"quiet-button file-button\"><svg class=\"icon\" aria-hidden=\"true\" viewBox=\"0 0 24 24\"><path d=\"M12 5v14M5 12h14\"></path></svg>Add files<input type=\"file\" id=\"share-add-files\" class=\"visually-hidden\" multiple></label></fieldset>\
         <fieldset id=\"share-setup-fields\" aria-label=\"Share setup\">\
         {note}\
         <h3 class=\"section-name\">Link settings</h3><ul class=\"rows link-settings\">\
         <li class=\"row\"><svg class=\"icon\" aria-hidden=\"true\" viewBox=\"0 0 24 24\"><path d=\"M3 12a9 9 0 1 0 18 0 9 9 0 1 0-18 0M12 7v5l3 2\"></path></svg><label class=\"grow\" for=\"share-expiry\">Expires after</label><select id=\"share-expiry\">{expiry_options}</select></li>\
         <li class=\"row\"><svg class=\"icon\" aria-hidden=\"true\" viewBox=\"0 0 24 24\"><path d=\"M2.5 12C6 5.5 18 5.5 21.5 12 18 18.5 6 18.5 2.5 12zM9.2 12a2.8 2.8 0 1 0 5.6 0 2.8 2.8 0 1 0-5.6 0\"></path></svg><label class=\"grow\" for=\"share-read-once\">Opens only once</label><input type=\"checkbox\" id=\"share-read-once\" checked></li>\
         <li class=\"row\"><svg class=\"icon\" aria-hidden=\"true\" viewBox=\"0 0 24 24\"><path d=\"M6 11h12v9H6zM8.5 11V8a3.5 3.5 0 0 1 7 0v3\"></path></svg><label class=\"grow\" for=\"share-password-on\">Generated password</label><input type=\"checkbox\" id=\"share-password-on\" checked></li></ul>\
         <p id=\"share-password-warning\" hidden>Without a password, email security scanners may open this message before your recipient, and your email provider can read it.</p>\
         </fieldset></details></section>\
         <section class=\"product-preview\" aria-label=\"Share\"><header class=\"product-taskbar\"><div><h1>New share</h1><p id=\"share-task-meta\"></p></div>\
         <div class=\"product-actions\">{change} \
         {review_share} \
         {publish}</div></header>\
         <p id=\"share-status\" class=\"message\" role=\"status\" aria-live=\"polite\"></p>\
         <div id=\"share-draft\" class=\"share-preview-content\" data-share-drop>\
         <div id=\"share-file-view\" hidden><div class=\"pager\">{previous_file}\
         <div role=\"status\"><h2 id=\"share-preview-heading\" tabindex=\"-1\"></h2></div>\
         {next_file}</div>\
         <canvas id=\"share-file-preview\" role=\"img\" hidden></canvas>\
         <p id=\"share-file-description\" role=\"status\"></p></div>\
         <label class=\"sign-drop-zone\" for=\"share-files\"><span id=\"share-files-replace\"><span class=\"sign-drop-link\">Choose files</span><span class=\"sign-drop-hint\">, or drop them here</span></span>\
         <input type=\"file\" id=\"share-files\" multiple aria-describedby=\"share-files-replace\" aria-label=\"Choose files\" class=\"visually-hidden\"></label>\
         </div>\
         <section id=\"share-reviewed\" class=\"product-preview-content\" hidden aria-labelledby=\"share-reviewed-h\">\
         <h2 id=\"share-reviewed-h\">Review before publishing</h2>\
         <ul id=\"share-summary\"></ul>\
         </section>\
         <section id=\"share-result\" class=\"product-preview-content\" hidden aria-labelledby=\"share-result-h\">\
         <h2 id=\"share-result-h\">Published</h2>\
         {link}\
         <p>{copy_link}</p>\
         <figure id=\"share-qr\" hidden>\
         <div id=\"share-qr-svg\" role=\"img\" aria-label=\"QR code for the recipient link\"></div>\
         <figcaption>Scan to open the link on another device. Send the password separately.</figcaption>\
         </figure>\
         <div id=\"share-password-row\" hidden>\
         {password}\
         <p>{copy_password}</p>\
         <p>For the most privacy, send the password by text or phone.</p>\
         </div>\
         <p>{share_something_else}</p>\
         <div id=\"share-leave\" hidden role=\"group\" aria-labelledby=\"share-leave-text\">\
         <p id=\"share-leave-text\">You haven't copied the link. It can't be shown again. Leave anyway?</p>\
         <p>{leave_anyway} {stay}</p>\
         </div>\
         </section>\
         </section>{tools}</div></form></section>\
         <script type=\"module\" src=\"/app/share/boot.js\"></script>",
        note = field("share-note", "Message to recipients (optional)", "<textarea id=\"share-note\" rows=\"4\"></textarea>", ""),
        link = field("share-link", "Recipient link", "<input id=\"share-link\" readonly>", ""),
        password = field("share-password", "Password", "<input id=\"share-password\" readonly>", ""),
        change = Button::soft("Change").id("share-back").hidden(),
        review_share = Button::main("Review share").short("Review").submit().id("share-review"),
        publish = Button::main("Publish").id("share-publish").hidden(),
        previous_file = Button::icon(Icon::Back, "Previous file").id("share-file-prev"),
        next_file = Button::icon(Icon::Next, "Next file").id("share-file-next"),
        copy_link = Button::main("Copy link").id("share-copy-link"),
        copy_password = Button::soft("Copy password").id("share-copy-password"),
        share_something_else = Button::quiet("Share something else").id("share-new"),
        leave_anyway = Button::danger("Leave anyway").id("share-leave-yes"),
        stay = Button::soft("Stay").id("share-leave-no")
    )
}

/// Escapes a value for a double-quoted HTML attribute.
fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;").replace('\'', "&#39;")
}

// ── Share: module assets (public, host-checked, no session) ──────────────────

async fn share_asset(State(s): State<AppState>, headers: HeaderMap, uri: axum::http::Uri) -> Response {
    if !host_ok(&headers, &s.expected_hostname) {
        return misdirected();
    }
    let Some(share) = &s.share else { return missing(&Shell::guest()) };
    match uri.path() {
        "/app/share/boot.js" => module_script(MODULE_BOOT_JS),
        "/app/share/share.js" => module_file(&headers, JAVASCRIPT, &share.files.js),
        _ => module_file(&headers, "application/wasm", &share.files.wasm),
    }
}

// ── Share: same-origin proxy to the staff listener ───────────────────────────

/// Host, Origin and cookie checks (rules 1–3). Never calls Auth, so a
/// rejected request mints no delegated token.
/// `mutating` requires exactly one same-origin `Origin`; a read accepts it absent (browsers omit it on same-origin GET).
fn share_front(s: &AppState, headers: &HeaderMap, mutating: bool) -> Result<(Arc<ShareState>, String), Box<Response>> {
    if !host_ok(headers, &s.expected_hostname) {
        return Err(Box::new(misdirected()));
    }
    if (mutating || headers.contains_key(header::ORIGIN)) && !exact_origin(headers, &s.expected_hostname) {
        return Err(Box::new(api_error(StatusCode::FORBIDDEN, "forbidden_origin")));
    }
    let Some(session) = session_cookie(headers) else { return Err(Box::new(api_error(StatusCode::UNAUTHORIZED, "signed_out"))) };
    let Some(share) = s.share.clone() else { return Err(Box::new(missing(&Shell::guest()))) };
    Ok((share, session))
}

/// Exchanges the session for a `linchpin:share:staff` token (rule 6). The
/// token is returned only to the forwarder and never reaches the browser.
async fn share_token(share: &ShareState, session: String) -> Result<String, Box<Response>> {
    let exchange = share.exchange.clone();
    match tokio::task::spawn_blocking(move || exchange.delegate(Secret::from_string(session))).await {
        Ok(Ok(token)) => Ok(token.expose().to_owned()),
        Ok(Err(AuthError::Rejected | AuthError::Expired | AuthError::AccountDisabled | AuthError::DeviceRevoked)) => {
            Err(Box::new(api_error(StatusCode::UNAUTHORIZED, "signed_out")))
        }
        Ok(Err(_)) | Err(_) => Err(Box::new(api_error(StatusCode::SERVICE_UNAVAILABLE, "disconnected"))),
    }
}

/// Forwards one request on a blocking thread and maps the outcome to the contract.
async fn forward(share: Arc<ShareState>, upstream: Upstream) -> Response {
    let forwarder = share.forward.clone();
    match tokio::task::spawn_blocking(move || forwarder.forward(upstream)).await {
        Ok(Ok(reply)) => {
            let status = StatusCode::from_u16(reply.status).unwrap_or(StatusCode::BAD_GATEWAY);
            (status, [(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "no-store"), (NOSNIFF, "nosniff")], reply.body)
                .into_response()
        }
        Ok(Err(ForwardError::NotSent)) => api_error(StatusCode::SERVICE_UNAVAILABLE, "service_unavailable"),
        Ok(Err(ForwardError::Unknown)) => api_error(StatusCode::GATEWAY_TIMEOUT, "outcome_unknown"),
        Ok(Err(ForwardError::TooLarge)) => api_error(StatusCode::BAD_GATEWAY, "invalid_response"),
        Err(_) => api_error(StatusCode::GATEWAY_TIMEOUT, "outcome_unknown"),
    }
}

/// `{"error":"<code>"}` with the proxy's JSON headers.
fn api_error(status: StatusCode, code: &str) -> Response {
    let body = format!("{{\"error\":\"{code}\"}}");
    (status, [(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "no-store"), (NOSNIFF, "nosniff")], body).into_response()
}

/// `true` when the request `Content-Type` is exactly `media`.
fn media_type_is(headers: &HeaderMap, media: &str) -> bool {
    headers.get(header::CONTENT_TYPE).is_some_and(|v| v.to_str().is_ok_and(|v| v == media))
}

/// Reads the body under the route's limit, or answers 413 `too_large`.
/// The body is read after the session check, so an oversized request
/// without a session still gets 401 before any upstream call.
async fn bounded(body: Body, limit: usize) -> Result<Bytes, Box<Response>> {
    axum::body::to_bytes(body, limit).await.map_err(|_| Box::new(api_error(StatusCode::PAYLOAD_TOO_LARGE, "too_large")))
}

/// Rules 1–9 in order: front checks, request checks, Auth exchange, bounded body, forward.
async fn share_create(State(s): State<AppState>, headers: HeaderMap, body: Body) -> Response {
    match share_front(&s, &headers, true) {
        Err(r) => *r,
        Ok((share, session)) => {
            if !media_type_is(&headers, "application/json") {
                return api_error(StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported_media_type");
            }
            let token = match share_token(&share, session).await {
                Ok(t) => t,
                Err(r) => return *r,
            };
            let body = match bounded(body, 65_536).await {
                Ok(b) => b,
                Err(r) => return *r,
            };
            forward(
                share,
                Upstream {
                    method: Method::Post,
                    path: "/staff/v1/shares".into(),
                    content_type: "application/json",
                    bearer: token,
                    headers: vec![],
                    body,
                },
            )
            .await
        }
    }
}

async fn share_part(State(s): State<AppState>, Path((id, o, p)): Path<(String, String, String)>, headers: HeaderMap, body: Body) -> Response {
    match share_front(&s, &headers, true) {
        Err(r) => *r,
        Ok((share, session)) => {
            if !share::valid_id(&id) || !share::valid_index(&o) || !share::valid_index(&p) {
                return api_error(StatusCode::BAD_REQUEST, "invalid_request");
            }
            if !media_type_is(&headers, "application/octet-stream") {
                return api_error(StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported_media_type");
            }
            let token = match share_token(&share, session).await {
                Ok(t) => t,
                Err(r) => return *r,
            };
            let body = match bounded(body, 8_325_104).await {
                Ok(b) => b,
                Err(r) => return *r,
            };
            let path = format!("/staff/v1/shares/{id}/objects/{o}/parts/{p}");
            forward(share, Upstream { method: Method::Put, path, content_type: "application/octet-stream", bearer: token, headers: vec![], body })
                .await
        }
    }
}

async fn share_commit(State(s): State<AppState>, Path(id): Path<String>, headers: HeaderMap, body: Body) -> Response {
    match share_front(&s, &headers, true) {
        Err(r) => *r,
        Ok((share, session)) => {
            if !share::valid_id(&id) {
                return api_error(StatusCode::BAD_REQUEST, "invalid_request");
            }
            if !media_type_is(&headers, "application/json") {
                return api_error(StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported_media_type");
            }
            let token = match share_token(&share, session).await {
                Ok(t) => t,
                Err(r) => return *r,
            };
            let body = match bounded(body, 4096).await {
                Ok(b) => b,
                Err(r) => return *r,
            };
            let path = format!("/staff/v1/shares/{id}/commit");
            forward(share, Upstream { method: Method::Post, path, content_type: "application/json", bearer: token, headers: vec![], body }).await
        }
    }
}

/// Lists the sender's own shares. Read-only, so the Origin check is relaxed (see `share_front`).
async fn share_list(State(s): State<AppState>, headers: HeaderMap) -> Response {
    match share_front(&s, &headers, false) {
        Err(r) => *r,
        Ok((share, session)) => {
            let token = match share_token(&share, session).await {
                Ok(t) => t,
                Err(r) => return *r,
            };
            forward(
                share,
                Upstream {
                    method: Method::Get,
                    path: "/staff/v1/shares".into(),
                    content_type: "",
                    bearer: token,
                    headers: vec![],
                    body: Bytes::new(),
                },
            )
            .await
        }
    }
}

async fn share_delete(State(s): State<AppState>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    match share_front(&s, &headers, true) {
        Err(r) => *r,
        Ok((share, session)) => {
            if !share::valid_id(&id) {
                return api_error(StatusCode::BAD_REQUEST, "invalid_request");
            }
            let token = match share_token(&share, session).await {
                Ok(t) => t,
                Err(r) => return *r,
            };
            let path = format!("/staff/v1/shares/{id}");
            forward(share, Upstream { method: Method::Delete, path, content_type: "", bearer: token, headers: vec![], body: Bytes::new() }).await
        }
    }
}

// ── Admin: plan and usage ────────────────────────────────────────────────────

const PRODUCTS: [PlanProduct; 2] = [PlanProduct::Sign, PlanProduct::Share];

fn slug(p: PlanProduct) -> &'static str {
    match p {
        PlanProduct::Sign => "sign",
        PlanProduct::Share => "share",
    }
}

type Observation = Result<PlanSnapshot, PlanBridgeError>;

async fn admin_plan(State(s): State<AppState>, headers: HeaderMap) -> Response {
    let (token, _) = match admin_gate(&s, &headers).await {
        Ok(t) => t,
        Err(r) => return *r,
    };
    let tag = session_tag(&token);
    let view = page_state(&s, &headers).await;
    let response = if let Some(plan) = s.plan.clone() {
        let results = read_all(plan, token, None).await;
        plan_page(StatusCode::OK, Some(results), idle_licence(&s), &s, &view)
    } else {
        plan_page(StatusCode::OK, None, None, &s, &view)
    };
    navigation(response, &headers, &tag)
}

/// Read-only admin page state, read off the async thread. Nothing is inferred from presence.
pub struct PageState {
    firm: FirmName,
    /// The session token, for the page's session tag.
    session: Option<String>,
}

/// Filing destination for the admin Sign section. Same admission and disclosure path as `/app/sign/api/destination`.
enum DestinationStatus {
    NotConfigured,
    Shown(sign::DestinationView),
    NotPermitted,
    Unavailable,
}

/// Signed-in shell state, passed explicitly to `page`. Guests never see a firm name.
#[derive(Clone)]
struct Shell {
    firm: FirmName,
    /// This deployment has staff plugin pages.
    plugins: bool,
    /// This server can share files, and request signatures.
    share: bool,
    sign: bool,
    /// Sign keeps saved drafts, and filed records, on this server.
    drafts: bool,
    records: bool,
    /// This person can use Draft, Finance, and Time.
    draft: bool,
    finance: bool,
    time: bool,
    capture: bool,
    /// The Record tool: Capture is set up and not known to be unavailable.
    record: bool,
    /// In-process first-party tools the staff admission layer has made available.
    app_tools: Vec<AppTool>,
    app_destinations: Vec<AppDestination>,
    /// This server can change files to text.
    convert: bool,
    /// The page's session tag. The browser may keep unfinished work only on a page that has one.
    tag: Option<String>,
}

impl Shell {
    fn guest() -> Self {
        Self {
            firm: FirmName::NotConfigured,
            plugins: false,
            share: false,
            sign: false,
            drafts: false,
            records: false,
            draft: false,
            finance: false,
            time: false,
            capture: false,
            record: false,
            app_tools: Vec::new(),
            app_destinations: Vec::new(),
            convert: false,
            tag: None,
        }
    }

    fn new(s: &AppState, firm: FirmName) -> Self {
        Self {
            firm,
            plugins: s.plugins.as_ref().is_some_and(|plugins| plugins.staff_visible()),
            share: s.share.is_some(),
            sign: s.sign.is_some(),
            drafts: s.sign.as_ref().is_some_and(|sign| sign.drafts.is_some()),
            records: s.sign.as_ref().is_some_and(|sign| sign.records.is_some()),
            draft: menu::shown().draft,
            finance: menu::shown().finance,
            time: menu::shown().time,
            capture: s.capture.is_some(),
            record: s.capture.as_ref().is_some_and(|c| !matches!(c.health(), crate::capture::Health::Unavailable(_))),
            app_tools: if menu::shown().time { vec![TIME_TOOL] } else { Vec::new() },
            app_destinations: Vec::new(),
            convert: s.convert.is_some(),
            tag: None,
        }
    }

    fn signed_in(mut self, token: &str) -> Self {
        self.tag = Some(session_tag(token));
        self
    }

    async fn read(s: &AppState) -> Self {
        Self::new(s, read_firm_name(s).await)
    }

    /// Sign's places on this server. Without saved drafts there is only the request page.
    fn sign_places(&self) -> Vec<(&'static str, &'static str)> {
        let mut places = vec![("/app/sign", "New request")];
        if self.drafts {
            places.push(("/app/sign/drafts", "Drafts"));
            if self.records {
                places.push(("/app/sign/records", "Filed records"));
            }
        }
        places
    }
}

/// Saved firm name for the shell header, read off the async thread. A corrupt store is `Unavailable`, not unset.
async fn read_firm_name(s: &AppState) -> FirmName {
    let store = s.firm_settings.clone();
    tokio::task::spawn_blocking(move || match store {
        None => FirmName::NotConfigured,
        Some(store) => match store.read() {
            Ok(settings) => settings.firm_name.map_or(FirmName::Unset, FirmName::Set),
            Err(_) => FirmName::Unavailable,
        },
    })
    .await
    .unwrap_or(FirmName::Unavailable)
}

/// Auth TLS status. `Known` carries only the mode string Auth reported.
pub enum TlsStatus {
    Known(String),
    Unavailable,
}

/// Current Unix seconds, or `None` when the clock is before the epoch. Never a fabricated time.
fn checked_secs() -> Option<u64> {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs())
}

async fn read_tls(s: &AppState) -> TlsStatus {
    let bridge = s.bridge.clone();
    tokio::task::spawn_blocking(move || match bridge.tls_mode() {
        Ok(mode) => TlsStatus::Known(mode.tls),
        Err(_) => TlsStatus::Unavailable,
    })
    .await
    .unwrap_or(TlsStatus::Unavailable)
}

async fn read_destination(s: &AppState, headers: &HeaderMap) -> (DestinationStatus, Option<u64>) {
    if s.sign.as_ref().is_none_or(|sign| !staff_sign_available(sign)) {
        (DestinationStatus::NotConfigured, None)
    } else {
        match sign::destination_view(s, headers).await {
            Ok(view) => (DestinationStatus::Shown(view), checked_secs()),
            Err(r) if r.status() == StatusCode::FORBIDDEN => (DestinationStatus::NotPermitted, None),
            Err(_) => (DestinationStatus::Unavailable, None),
        }
    }
}

async fn page_state(s: &AppState, headers: &HeaderMap) -> PageState {
    PageState { firm: read_firm_name(s).await, session: session_cookie(headers) }
}

/// Settings sections, shown below Settings in the open rail. Only pages behind `admin_gate` render them.
const ADMIN_PLACES: [(&str, &[(&str, &str)]); 3] = [
    (
        "Firm",
        &[
            ("/app/admin/onboarding", "Get started"),
            ("/app/admin/firm", "Firm details"),
            ("/app/admin/people", "People"),
            ("/app/admin/email", "Email"),
        ],
    ),
    (
        "Tools",
        &[
            ("/app/admin/signing", "Signing"),
            ("/app/admin/sharing", "Sharing"),
            ("/app/admin/recording", "Recording"),
            ("/app/admin/plugins", "Manage plugins"),
            ("/app/admin/ai", "Firm AI"),
        ],
    ),
    ("Plan", &[("/app/admin/plan", "Plan and usage"), ("/app/admin/system", "System")]),
];

async fn admin_section(s: AppState, headers: HeaderMap, current: &str, title: &str, body: String) -> Response {
    let (token, _) = match admin_gate(&s, &headers).await {
        Ok(t) => t,
        Err(r) => return *r,
    };
    let shell = Shell::read(&s).await.signed_in(&token);
    let main = format!("<h1>{title}</h1>{body}");
    navigation(page(StatusCode::OK, title, current, &shell, &main), &headers, &session_tag(&token))
}

async fn admin_signing(State(s): State<AppState>, headers: HeaderMap) -> Response {
    // Gate first so denied sessions do not trigger page_state reads.
    let (token, user) = match admin_gate(&s, &headers).await {
        Ok(t) => t,
        Err(r) => return *r,
    };
    signing_page(&s, &headers, &token, &user, signing::Feedback::default(), false).await
}

async fn signing_page(s: &AppState, headers: &HeaderMap, token: &str, user: &str, feedback: signing::Feedback<'_>, change: bool) -> Response {
    let (shell, registration) = tokio::join!(Shell::read(s), registration_state(s, user));
    let shell = shell.signed_in(token);
    let (destination, destination_checked_at) = read_destination(s, headers).await;
    let invite = read_firm_settings(s).await;
    let registration = if s.sign.as_ref().and_then(|sign| sign.registration.as_ref()).is_some() {
        signing::section(&registration, feedback, change)
    } else {
        String::new()
    };
    let body = sign_section_html(s, &destination, destination_checked_at, &invite);
    let main = format!("<h1>Signing</h1>{registration}{body}");
    navigation(page(StatusCode::OK, "Signing", "/app/admin/signing", &shell, &main), headers, &session_tag(token))
}

async fn admin_sharing(State(s): State<AppState>, headers: HeaderMap) -> Response {
    let status = if s.share_management.is_some() {
        "Share sender management is configured. Manage senders and devices from People."
    } else {
        "Share sender management is not configured for this deployment."
    };
    admin_section(
        s,
        headers,
        "/app/admin/sharing",
        "Sharing",
        format!("<section class=\"card\"><p>{status}</p><p><a href=\"/app/admin/people\">Manage people and Share senders</a></p></section>"),
    )
    .await
}

async fn admin_email(State(s): State<AppState>, headers: HeaderMap, Query(q): Query<onboarding::DoneQuery>) -> Response {
    // Gate first so denied sessions do not trigger the Auth read.
    let (token, _) = match admin_gate(&s, &headers).await {
        Ok(t) => t,
        Err(r) => return *r,
    };
    let status = read_mail_status(&s).await;
    let warning = sign_in_email_warning(status.as_ref());
    let setting = mail_setting_html(&s, status.as_ref());
    let note = q.done.as_deref().and_then(mail_changed_message).map(|message| message.to_string()).unwrap_or_default();
    let back = firm_details::From::read(q.from.as_deref()).back("email");
    let main = format!("<h1>Email</h1>{note}{back}<section class=\"card\">{warning}{setting}</section>");
    navigation(page(StatusCode::OK, "Email", "/app/admin/email", &Shell::read(&s).await.signed_in(&token), &main), &headers, &session_tag(&token))
}

/// The result of an email change, for the page that the browser opens after it.
fn mail_changed_message(done: &str) -> Option<Message> {
    match done {
        "email" => Some(Message::good("Email is changed. Linchpin now uses the new server.")),
        "email-no-notice" => Some(Message::warn(
            "Email is changed. Linchpin now uses the new server. The earlier server did not accept the notice to each administrator. Tell them about the change.",
        )),
        _ => None,
    }
}

/// The firm mail setting without its user name and password. The application only
/// reads the file. The form comes from Auth: `/auth.js` puts it in place of the link
/// and sends it to Auth, so this service never gets the password (ADR 0023 amendment).
fn mail_setting_html(s: &AppState, status: Option<&MailStatus>) -> String {
    use linchpin_sendmail::{MailDelivery, MailSetting, SmtpTls};
    const OPERATOR: &str = "<p>The server operator controls email on this server.</p>";
    let Some(mail) = &s.mail else { return format!("<p>Firm mail is not configured.</p>{OPERATOR}") };
    let Ok(setting) = mail.setting() else {
        return Message::warn("Linchpin cannot read the mail setting. No email goes out until the server operator corrects it.").to_string();
    };
    let form = |label| format!("<div data-auth-mail><p><a href=\"/mail\">{label}</a></p></div><script src=\"/auth.js\" defer></script>");
    let editable = mail.editable().is_some();
    let server = match setting {
        MailSetting::Off(_) => {
            return format!(
                "<p>Firm mail is not configured. New people cannot sign in, and Sign cannot send invitations.</p>{}",
                if editable { form("Set up email") } else { OPERATOR.to_owned() }
            );
        }
        MailSetting::Delivery(MailDelivery::Executable(_)) => "<dt>Server</dt><dd>A program on this server</dd>".to_owned(),
        MailSetting::Delivery(MailDelivery::Smtp(smtp)) => format!(
            "<dt>Server</dt><dd>{}</dd><dt>Port</dt><dd>{}</dd><dt>Security</dt><dd>{}</dd><dt>Sender</dt><dd>{}</dd>",
            html_escape(&smtp.host),
            smtp.port,
            match smtp.tls {
                SmtpTls::Implicit => "TLS",
                SmtpTls::Starttls => "STARTTLS",
                SmtpTls::Plain => "None",
            },
            html_escape(&smtp.from)
        ),
    };
    let result = |at: fn(&MailStatus) -> Option<i64>| match status {
        None => "Unavailable".to_owned(),
        Some(status) => at(status).map_or_else(|| "None".to_owned(), time_html),
    };
    format!(
        "<p>Firm mail is configured. Sign-in codes, notices and Sign use this server.</p>\
         <dl>{server}<dt>Last sign-in code sent</dt><dd>{}</dd><dt>Last sign-in code that failed</dt><dd>{}</dd></dl>\
         <p class=\"muted\">The last results are from the time since Auth started.</p>{}",
        result(|status| status.last_success_at),
        result(|status| status.last_failure_at),
        if editable {
            format!("<details class=\"reveal\"><summary>Change email server</summary>{}</details>", form("Change email server"))
        } else {
            OPERATOR.to_owned()
        }
    )
}

async fn admin_system(State(s): State<AppState>, headers: HeaderMap) -> Response {
    let (token, _) = match admin_gate(&s, &headers).await {
        Ok(t) => t,
        Err(r) => return *r,
    };
    let shell = Shell::read(&s).await.signed_in(&token);
    let tls = read_tls(&s).await;
    let tls_state = match &tls {
        TlsStatus::Known(_) => "Auth TLS mode is shown from the current service check.",
        TlsStatus::Unavailable => "Auth TLS mode could not be checked.",
    };
    let body = format!(
        "<section class=\"card\" aria-labelledby=\"h-system-connection\"><h2 id=\"h-system-connection\">Connection</h2><p>{tls_state}</p><p>Tailscale coordination and certificate renewal are managed by the deployment services; this page does not verify them.</p></section>{}{}{}",
        tls_section_html(&tls),
        security_section_html(&s),
        firm_info_section_html(&s)
    );
    let main = format!("<h1>System</h1>{body}");
    navigation(page(StatusCode::OK, "System", "/app/admin/system", &shell, &main), &headers, &session_tag(&token))
}

/// Licence section for a plain page view: form and fingerprint, no operation result.
fn idle_licence(s: &AppState) -> Option<LicenceOutcome> {
    s.licence.as_ref().map(|l| LicenceOutcome { result: None, fingerprint: l.fingerprint.clone() })
}

#[derive(serde::Deserialize)]
struct Activation {
    receipt: String,
}

async fn activate(State(s): State<AppState>, Path(product): Path<String>, headers: HeaderMap, Form(form): Form<Activation>) -> Response {
    let (token, _) = match admin_gate(&s, &headers).await {
        Ok(t) => t,
        Err(r) => return *r,
    };
    if !exact_origin(&headers, &s.expected_hostname) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
    let target = match product.as_str() {
        "sign" => PlanProduct::Sign,
        "share" => PlanProduct::Share,
        _ => return missing(&Shell::read(&s).await),
    };
    let view = page_state(&s, &headers).await;
    let Some(plan) = s.plan.clone() else { return plan_page(StatusCode::OK, None, None, &s, &view) };
    // The receipt is used once and never echoed back or logged.
    let receipt = form.receipt;
    let results = read_all(plan, token, Some((target, receipt))).await;
    let status = match &results[PRODUCTS.iter().position(|p| slug(*p) == slug(target)).unwrap_or(0)] {
        Ok(_) => StatusCode::OK,
        Err(PlanBridgeError::SessionExpired) => StatusCode::UNAUTHORIZED,
        Err(PlanBridgeError::Denied) => StatusCode::FORBIDDEN,
        Err(PlanBridgeError::Unavailable) => StatusCode::SERVICE_UNAVAILABLE,
        Err(PlanBridgeError::ReceiptRefused) => StatusCode::UNPROCESSABLE_ENTITY,
        Err(PlanBridgeError::Conflict) => StatusCode::CONFLICT,
        Err(PlanBridgeError::Invalid) => StatusCode::BAD_GATEWAY,
    };
    plan_page(status, Some(results), idle_licence(&s), &s, &view)
}

/// Reads both products independently; one failing never hides the other.
/// With `activation`, that product is activated and the rest are read.
async fn read_all(plan: Arc<dyn PlanExchange>, token: String, activation: Option<(PlanProduct, String)>) -> [Observation; 2] {
    tokio::task::spawn_blocking(move || {
        PRODUCTS.map(|p| {
            let session = Secret::from_string(token.clone());
            match &activation {
                Some((target, receipt)) if slug(*target) == slug(p) => plan.activate(p, session, receipt.trim()),
                _ => plan.read(p, session),
            }
        })
    })
    .await
    .unwrap_or(std::array::from_fn(|_| Err(PlanBridgeError::Unavailable)))
}

// ── Admin: licence by code and check (#311) ──────────────────────────────────

#[derive(serde::Deserialize)]
struct LicenceCode {
    code: String,
}

/// `POST /app/admin/licence/code` — activate by one-time code. The code is never logged or echoed.
async fn licence_code(State(s): State<AppState>, headers: HeaderMap, Form(form): Form<LicenceCode>) -> Response {
    licence_action(s, headers, move |a| a.activate_code(form.code.trim())).await
}

/// `POST /app/admin/licence/check` — fetch the current receipt with the deployment credential.
async fn licence_check(State(s): State<AppState>, headers: HeaderMap) -> Response {
    licence_action(s, headers, |a| a.fetch()).await
}

/// Runs one authority call, then applies its receipt to Sign and Share.
async fn licence_action(
    s: AppState,
    headers: HeaderMap,
    call: impl FnOnce(&dyn LicenceAuthority) -> Result<Receipt, LicenceError> + Send + 'static,
) -> Response {
    let (token, _) = match admin_gate(&s, &headers).await {
        Ok(t) => t,
        Err(r) => return *r,
    };
    if !exact_origin(&headers, &s.expected_hostname) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
    let view = page_state(&s, &headers).await;
    let Some(plan) = s.plan.clone() else { return plan_page(StatusCode::OK, None, None, &s, &view) };
    let Some(lic) = s.licence.clone() else { return plan_page(StatusCode::OK, Some(read_all(plan, token, None).await), None, &s, &view) };
    // Auth decides before the authority is called, so a refused session never spends a code or binds the credential.
    let (check, copy) = (plan.clone(), token.clone());
    let admitted =
        tokio::task::spawn_blocking(move || PRODUCTS.iter().try_for_each(|p| check.admit_activation(*p, Secret::from_string(copy.clone()))))
            .await
            .unwrap_or(Err(PlanBridgeError::Unavailable));
    if let Err(e) = admitted {
        let status = match e {
            PlanBridgeError::SessionExpired => return signed_out(),
            PlanBridgeError::Denied => StatusCode::FORBIDDEN,
            _ => StatusCode::SERVICE_UNAVAILABLE,
        };
        // Both products show the refusal (administrator required, or Auth unavailable).
        return plan_page(status, Some(std::array::from_fn(|_| Err(e))), idle_licence(&s), &s, &view);
    }
    let authority = lic.authority.clone();
    let result = tokio::task::spawn_blocking(move || call(authority.as_ref())).await.unwrap_or(Err(LicenceError::Unavailable));
    let (status, plan_results) = match &result {
        Ok(receipt) => {
            let hosted = hosted_sign(&s);
            let results = apply_receipt(plan, token, receipt.receipt.clone(), hosted).await;
            // Sign is hosted or not set up here, so only Share decides the result.
            let status = if results[1].is_ok() { StatusCode::OK } else { StatusCode::BAD_GATEWAY };
            (status, results)
        }
        Err(e) => {
            let status = match e {
                LicenceError::RateLimited => StatusCode::TOO_MANY_REQUESTS,
                LicenceError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
                _ => StatusCode::UNPROCESSABLE_ENTITY,
            };
            (status, read_all(plan, token, None).await)
        }
    };
    plan_page(status, Some(plan_results), Some(LicenceOutcome { result: Some(result), fingerprint: lic.fingerprint.clone() }), &s, &view)
}

/// Hosted Sign reads its plan from the licensing authority, not the plan service.
fn hosted_sign(s: &AppState) -> bool {
    s.sign.is_some() && s.licence.is_some()
}

/// The Sign section for hosted Sign. A receipt holds a plan and an expiry only.
fn hosted_sign_html(receipt: Option<&Receipt>) -> String {
    let Some(receipt) = receipt else {
        return "<p>Sign reads its plan from the licensing service. Select Check for licence to see it.</p>".to_owned();
    };
    let lp2 = crate::licence::is_lp2(&receipt.receipt);
    let plan = if crate::licence::receipt_entitled(receipt, now_secs() as i64) {
        "Paid"
    } else if lp2 {
        "Free (paid plan expired)"
    } else {
        "Free"
    };
    let expiry = if lp2 { format!("<p><strong>Receipt expiry:</strong> {}</p>", time_html(receipt.expires_at)) } else { String::new() };
    format!("<p><strong>Plan:</strong> {plan}</p>{expiry}")
}

/// Apply a receipt via `PlanExchange::activate`. Results are independent; one
/// failure does not hide the other. Hosted Sign is not activated: its slot holds
/// a placeholder that no caller shows.
async fn apply_receipt(plan: Arc<dyn PlanExchange>, token: String, receipt: String, hosted_sign: bool) -> [Observation; 2] {
    tokio::task::spawn_blocking(move || {
        PRODUCTS.map(|p| {
            if hosted_sign && matches!(p, PlanProduct::Sign) {
                return Err(PlanBridgeError::Unavailable);
            }
            let session = Secret::from_string(token.clone());
            plan.activate(p, session, receipt.trim())
        })
    })
    .await
    .unwrap_or(std::array::from_fn(|_| Err(PlanBridgeError::Unavailable)))
}

// ── Admin: firm settings (#383) ──────────────────────────────────────────────

/// Pending admin confirmations, shared by firm name and invitation text. Each token is one-use,
/// expires, and is bound to one session, one action and its exact values.
#[derive(Default)]
pub struct FirmNameReviews {
    pending: std::sync::Mutex<std::collections::HashMap<String, Pending>>,
}

/// The action and values a confirmation covers. A token issued for one action never confirms another.
#[derive(Clone, PartialEq, Eq)]
enum Action {
    /// `None` restores the built-in invitation text.
    Invite(Option<(String, String)>),
    LawyerRemove {
        id: String,
        expected: crate::firm_settings::LawyerDraft,
    },
}

struct Pending {
    session: String,
    action: Action,
    issued: std::time::Instant,
}

const REVIEW_TTL: std::time::Duration = std::time::Duration::from_secs(600);
const REVIEW_CAP: usize = 64;

impl FirmNameReviews {
    fn issue(&self, session: String, action: Action) -> Option<String> {
        let mut raw = [0u8; 32];
        getrandom::fill(&mut raw).ok()?;
        let token: String = raw.iter().map(|b| format!("{b:02x}")).collect();
        let mut pending = self.pending.lock().ok()?;
        let now = std::time::Instant::now();
        pending.retain(|_, p| now.duration_since(p.issued) < REVIEW_TTL);
        if pending.len() >= REVIEW_CAP {
            return None;
        }
        pending.insert(token.clone(), Pending { session, action, issued: now });
        Some(token)
    }

    /// Removes the token whatever the outcome. True only when it was fresh and matches this session and action.
    fn take(&self, token: &str, session: &str, action: &Action) -> bool {
        let Ok(mut pending) = self.pending.lock() else { return false };
        let Some(p) = pending.remove(token) else { return false };
        p.issued.elapsed() < REVIEW_TTL && p.session == session && p.action == *action
    }
}

#[derive(serde::Deserialize)]
struct InviteForm {
    subject: String,
    message: String,
}

#[derive(serde::Deserialize)]
struct InviteConfirm {
    subject: String,
    message: String,
    review: String,
}

#[derive(serde::Deserialize)]
struct InviteResetConfirm {
    review: String,
}

/// `POST /app/admin/sign/invitation/review` — step 1 of a save: validate and ask to confirm. Nothing is written.
/// 200 with the confirmation page; 422 with inline error; 503 when no store.
async fn invite_review(State(s): State<AppState>, headers: HeaderMap, Form(form): Form<InviteForm>) -> Response {
    use crate::invite_template::{validate_message, validate_subject};
    let (token, _) = match admin_gate(&s, &headers).await {
        Ok(t) => t,
        Err(r) => return *r,
    };
    if !exact_origin(&headers, &s.expected_hostname) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
    if s.firm_settings.is_none() {
        return invite_page(&s, StatusCode::SERVICE_UNAVAILABLE, None, "Firm settings store is unavailable.").await;
    }
    // Browsers send CRLF in a textarea; the stored message uses LF only.
    let message = form.message.replace("\r\n", "\n");
    let subject = form.subject.trim().to_owned();
    if let Err(why) = validate_subject(&subject).and_then(|()| validate_message(&message)) {
        return invite_page(&s, StatusCode::UNPROCESSABLE_ENTITY, Some((&subject, &message)), why).await;
    }
    let action = Action::Invite(Some((subject.clone(), message.clone())));
    let Some(review) = s.firm_reviews.issue(session_tag(&token), action) else {
        return invite_page(&s, StatusCode::SERVICE_UNAVAILABLE, Some((&subject, &message)), "Could not start confirmation. Try again.").await;
    };
    let body = format!(
        "<h1>Confirm invitation text</h1><section class=\"card\">\
         <p>Save this invitation text as the firm default? The change is recorded in the invitation history. The text is not kept there.</p>\
          <h2 id=\"h-invite-confirm-subject\">Subject</h2><p id=\"invite-confirm-subject\">{}</p>\
          <h2 id=\"h-invite-confirm-message\">Message</h2><pre id=\"invite-confirm-message\">{}</pre>\
         <form method=\"post\" action=\"/app/admin/sign/invitation/confirm\" data-guard>\
         <input type=\"hidden\" name=\"subject\" value=\"{}\">\
         <input type=\"hidden\" name=\"message\" value=\"{}\">\
         <input type=\"hidden\" name=\"review\" value=\"{review}\">\
         <p>{confirm_invitation_text} <a href=\"/app/admin/signing\">Cancel</a></p></form></section>",
        html_escape(&subject),
        html_escape(&message),
        html_escape(&subject),
        html_escape(&message),
        confirm_invitation_text = Button::main("Confirm invitation text").submit()
    );
    let firm = read_firm_name(&s).await;
    page(StatusCode::OK, "Signing", "/app/admin/signing", &Shell::new(&s, firm), &body)
}

/// `POST /app/admin/sign/invitation/confirm` — step 2 of a save: write only with a fresh, one-use token for these exact values.
/// 200 on success; 409 when the confirmation is stale, replayed or mismatched; 422 invalid; 503 when save fails.
async fn invite_confirm(State(s): State<AppState>, headers: HeaderMap, Form(form): Form<InviteConfirm>) -> Response {
    use crate::invite_template::{validate_message, validate_subject};
    let (token, user_id) = match admin_gate(&s, &headers).await {
        Ok(t) => t,
        Err(r) => return *r,
    };
    if !exact_origin(&headers, &s.expected_hostname) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
    let Some(store) = s.firm_settings.clone() else {
        return invite_page(&s, StatusCode::SERVICE_UNAVAILABLE, None, "Firm settings store is unavailable.").await;
    };
    let message = form.message.replace("\r\n", "\n");
    let subject = form.subject.trim().to_owned();
    if let Err(why) = validate_subject(&subject).and_then(|()| validate_message(&message)) {
        return invite_page(&s, StatusCode::UNPROCESSABLE_ENTITY, Some((&subject, &message)), why).await;
    }
    let action = Action::Invite(Some((subject.clone(), message.clone())));
    if !s.firm_reviews.take(&form.review, &session_tag(&token), &action) {
        return invite_page(&s, StatusCode::CONFLICT, Some((&subject, &message)), STALE_REVIEW).await;
    }
    invite_write(&s, store, user_id, Some((subject, message))).await
}

/// `POST /app/admin/sign/invitation/reset` — step 1 of a reset: ask to confirm. Nothing is written.
async fn invite_reset(State(s): State<AppState>, headers: HeaderMap) -> Response {
    let (token, _) = match admin_gate(&s, &headers).await {
        Ok(t) => t,
        Err(r) => return *r,
    };
    if !exact_origin(&headers, &s.expected_hostname) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
    if s.firm_settings.is_none() {
        return invite_page(&s, StatusCode::SERVICE_UNAVAILABLE, None, "Firm settings store is unavailable.").await;
    }
    let Some(review) = s.firm_reviews.issue(session_tag(&token), Action::Invite(None)) else {
        return invite_page(&s, StatusCode::SERVICE_UNAVAILABLE, None, "Could not start confirmation. Try again.").await;
    };
    let body = format!(
        "<h1>Reset invitation text</h1><section class=\"card\">\
         <p>Restore the built-in invitation text as the firm default? The change is recorded in the invitation history.</p>\
         <form method=\"post\" action=\"/app/admin/sign/invitation/reset/confirm\" data-guard>\
         <input type=\"hidden\" name=\"review\" value=\"{review}\">\
         <p>{confirm_reset} <a href=\"/app/admin/signing\">Cancel</a></p></form></section>",
        confirm_reset = Button::main("Confirm reset").submit()
    );
    let firm = read_firm_name(&s).await;
    page(StatusCode::OK, "Signing", "/app/admin/signing", &Shell::new(&s, firm), &body)
}

/// `POST /app/admin/sign/invitation/reset/confirm` — step 2 of a reset: restore defaults with a fresh one-use token.
/// 200 on success; 409 when the confirmation is stale, replayed or mismatched; 503 when save fails.
async fn invite_reset_confirm(State(s): State<AppState>, headers: HeaderMap, Form(form): Form<InviteResetConfirm>) -> Response {
    let (token, user_id) = match admin_gate(&s, &headers).await {
        Ok(t) => t,
        Err(r) => return *r,
    };
    if !exact_origin(&headers, &s.expected_hostname) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
    let Some(store) = s.firm_settings.clone() else {
        return invite_page(&s, StatusCode::SERVICE_UNAVAILABLE, None, "Firm settings store is unavailable.").await;
    };
    if !s.firm_reviews.take(&form.review, &session_tag(&token), &Action::Invite(None)) {
        return invite_page(&s, StatusCode::CONFLICT, None, STALE_REVIEW).await;
    }
    invite_write(&s, store, user_id, None).await
}

const STALE_REVIEW: &str = "This confirmation has expired or does not match. Start the change again.";

/// Writes `text` (or the built-in default for `None`) through the audited API, then shows the saved page.
async fn invite_write(
    s: &AppState,
    store: Arc<crate::firm_settings::FirmSettingsStore>,
    user_id: String,
    text: Option<(String, String)>,
) -> Response {
    let actor = user_id.clone();
    // Keep the submitted text so a failed save re-renders what the admin typed.
    let typed = text.clone();
    let result = tokio::task::spawn_blocking(move || store.set_invitation(text, &actor)).await;
    match result {
        Ok(Ok(_)) => {
            // Audit who and when (the log line carries the time); never the text.
            log::info!("invite_template_changed actor={user_id}");
            invite_saved(s).await
        }
        _ => {
            let typed = typed.as_ref().map(|(subject, message)| (subject.as_str(), message.as_str()));
            invite_page(s, StatusCode::SERVICE_UNAVAILABLE, typed, "Could not save the invitation text. Try again.").await
        }
    }
}

/// Re-renders the invitation form with an error. Used for 409/422/503.
/// shortcut: the error page omits the plan results; reconsider if UX needs them.
async fn invite_page(s: &AppState, status: StatusCode, typed: Option<(&str, &str)>, why: &str) -> Response {
    let settings = read_firm_settings(s).await;
    let firm = read_firm_name(s).await;
    let body = format!("<h1>Signing</h1><section class=\"card\">{}</section>", invite_html(&settings, typed, Some(why)));
    page(status, "Signing", "/app/admin/signing", &Shell::new(s, firm), &body)
}

/// Success page after a saved invitation change, shown with the current invitation section.
async fn invite_saved(s: &AppState) -> Response {
    let settings = read_firm_settings(s).await;
    let firm = read_firm_name(s).await;
    let body = format!(
        "<h1>Signing</h1>{message}\
         <section class=\"card\">{}</section>",
        invite_html(&settings, None, None),
        message = Message::good("Invitation text saved.").id("invite-saved")
    );
    page(StatusCode::OK, "Signing", "/app/admin/signing", &Shell::new(s, firm), &body)
}

/// Reads the firm settings off the async thread.
/// `Err` when the store is absent or unreadable; the caller must not show the built-in preview then.
async fn read_firm_settings(s: &AppState) -> Result<crate::firm_settings::FirmSettings, FirmReadError> {
    let store = s.firm_settings.clone().ok_or(FirmReadError::NotConfigured)?;
    tokio::task::spawn_blocking(move || store.read()).await.map_err(|_| FirmReadError::Unavailable)?.map_err(|_| FirmReadError::Unavailable)
}

/// Why the firm settings could not be read. Never confused with the built-in default.
#[derive(Debug)]
enum FirmReadError {
    NotConfigured,
    Unavailable,
}

/// Firm name as read for display. Distinguishes unset from unreadable, so a corrupt store never shows as unset.
#[derive(Clone)]
enum FirmName {
    NotConfigured,
    Unset,
    Set(String),
    Unavailable,
}

impl FirmName {
    /// What the rail of each page shows, also the one that an app plugin draws.
    fn label(&self) -> Option<&str> {
        match self {
            Self::NotConfigured => None,
            Self::Unset => Some("Firm name not set"),
            Self::Set(name) => Some(name),
            Self::Unavailable => Some("Firm name unavailable"),
        }
    }
}

/// Hostname and IDs that support asks for. Nobody changes them on this page.
fn firm_info_section_html(s: &AppState) -> String {
    let auth_id = html_escape(&s.auth_installation_id);
    let host = html_escape(&s.expected_hostname);
    let dep_id = s.deployment_id.as_deref().map(html_escape).unwrap_or_else(|| "Not configured".to_owned());
    let sign_id = s.sign_installation_id.as_deref().map(html_escape).unwrap_or_else(|| "Not configured".to_owned());
    // No share_installation_id in AppState; share does not expose an installation ID in the admin page.
    format!(
        "<section class=\"card\" aria-labelledby=\"h-technical\"><h2 id=\"h-technical\">Technical details</h2>\
         <dl><dt>Firm hostname</dt><dd><code>{host}</code></dd>\
         <dt>Deployment ID</dt><dd><code>{dep_id}</code></dd>\
         <dt>Auth installation ID</dt><dd><code>{auth_id}</code></dd>\
         <dt>Sign installation ID</dt><dd><code>{sign_id}</code></dd></dl></section>"
    )
}

/// Sign section: filing destination name and mail readiness. Each value is shown only when Auth-checked.
fn sign_section_html(
    s: &AppState,
    destination: &DestinationStatus,
    checked_at: Option<u64>,
    invite: &Result<crate::firm_settings::FirmSettings, FirmReadError>,
) -> String {
    let (name, mail) = match (&s.sign, destination) {
        (None, _) | (_, DestinationStatus::NotConfigured) => {
            let invite = format!(
                "<details class=\"reveal\"><summary>Invitation email</summary>{}</details>",
                invitation_editor(invite, None, None, Button::soft("Save invitation text"))
            );
            return format!("<section class=\"card\"><p>Sign is not set up on this server.</p>{invite}</section>");
        }
        (_, DestinationStatus::NotPermitted) => ("Not permitted for this account.".to_owned(), "Unavailable"),
        (_, DestinationStatus::Unavailable) => ("Unavailable".to_owned(), "Unavailable"),
        (Some(ss), DestinationStatus::Shown(d)) => {
            (html_escape(&d.destination_name), if d.firm_mail_ready && ss.mail_on().is_some() { "Ready" } else { "Not ready" })
        }
    };
    let checked = match checked_at {
        Some(t) => format!(" Checked {}.", time_html(t)),
        None => String::new(),
    };
    let invite = format!(
        "<details class=\"reveal\"><summary>Invitation email</summary>{}</details>",
        invitation_editor(invite, None, None, Button::soft("Save invitation text"))
    );
    format!(
        "<section class=\"card\">\
         <p>Linchpin sets the filing destination.</p>\
         <dl><dt>Filing destination</dt><dd>{name}</dd><dt>Email</dt><dd>{mail}.{checked}</dd></dl>{invite}</section>"
    )
}

/// Invitation form with a synthetic preview of the saved text. After a refusal,
/// `typed` is what the admin typed and `error` is the reason; the preview still shows the saved text.
fn invite_html(read: &Result<crate::firm_settings::FirmSettings, FirmReadError>, typed: Option<(&str, &str)>, error: Option<&str>) -> String {
    invitation_editor(read, typed, error, Button::main("Save invitation text"))
}

fn invitation_editor(
    read: &Result<crate::firm_settings::FirmSettings, FirmReadError>,
    typed: Option<(&str, &str)>,
    error: Option<&str>,
    save: Button,
) -> String {
    use crate::invite_template::{DEFAULT_MESSAGE, DEFAULT_SUBJECT, Fields, MESSAGE_MAX_CHARS, SUBJECT_MAX_CHARS, fill};
    let error_html = error.map_or(String::new(), |why| Message::bad(&html_escape(why)).id("invite-error").to_string());
    let aria = if error.is_some() { " aria-describedby=\"invite-error invite-fields\"" } else { " aria-describedby=\"invite-fields\"" };
    let settings = match read {
        Ok(settings) => settings,
        // No saved preview over an unreadable or unset store. Show the operation error and any typed values only.
        Err(e) => {
            let status = match e {
                FirmReadError::NotConfigured => "Invitation text is not available: the firm settings store is not configured.",
                FirmReadError::Unavailable => "Invitation text is unavailable. Try again later; it is not reset.",
            };
            // Kept values are read-only: this store cannot save, so they must not look editable.
            let describedby = if error.is_some() { "invite-error invite-status" } else { "invite-status" };
            let kept = match typed {
                None => String::new(),
                Some((subject, message)) => format!(
                    "{}{}",
                    field(
                        "invite-subject-kept",
                        "Subject (not saved)",
                        &format!(
                            "<input id=\"invite-subject-kept\" type=\"text\" readonly aria-describedby=\"{describedby}\" value=\"{}\">",
                            html_escape(subject)
                        ),
                        ""
                    ),
                    field(
                        "invite-message-kept",
                        "Message (not saved)",
                        &format!(
                            "<textarea id=\"invite-message-kept\" rows=\"6\" readonly aria-describedby=\"{describedby}\">{}</textarea>",
                            html_escape(message)
                        ),
                        ""
                    ),
                ),
            };
            return format!(
                "<h2 id=\"h-invite\">Invitation email</h2>{error_html}{message}{kept}",
                message = Message::info(status).id("invite-status")
            );
        }
    };
    let saved_subject = settings.invite_subject.as_deref().unwrap_or(DEFAULT_SUBJECT);
    let saved_message = settings.invite_message.as_deref().unwrap_or(DEFAULT_MESSAGE);
    let (subject, message) = typed.unwrap_or((saved_subject, saved_message));
    let fields = Fields {
        sender_name: "Alex Example",
        document_title: "Engagement letter",
        firm_name: settings.firm_name.as_deref().unwrap_or("Example Law"),
    };
    let preview = format!(
        "Subject: {}\n\n{}\n\nOpen this link to review and sign:\nhttps://sign.example.invalid/\u{2026}\n\nIf you were not expecting this invitation, contact the sender.",
        fill(saved_subject, &fields),
        fill(saved_message, &fields)
    );
    format!(
        "<h2 id=\"h-invite\">Invitation email</h2>{error_html}\
         <form method=\"post\" action=\"/app/admin/sign/invitation/review\" data-guard>\
         <p id=\"invite-fields\">Allowed fields: <code>{{sender_name}}</code>, <code>{{document_title}}</code>, <code>{{firm_name}}</code>. \
         The signing link and safety text are always added after the message.</p>\
         {subject_field}{message_field}\
         <p>{save_invitation_text}</p></form>\
         <form method=\"post\" action=\"/app/admin/sign/invitation/reset\" data-guard>\
         <p>{reset_to_default}</p></form>\
         <h3 id=\"h-invite-preview\">Preview (synthetic values)</h3>\
         <pre class=\"document-text\" aria-labelledby=\"h-invite-preview\">{}</pre>",
        html_escape(&preview),
        subject_field = field(
            "invite-subject",
            "Subject",
            &format!(
                "<input id=\"invite-subject\" name=\"subject\" type=\"text\" required maxlength=\"{SUBJECT_MAX_CHARS}\" autocomplete=\"off\" value=\"{}\"{aria}>",
                html_escape(subject)
            ),
            ""
        ),
        message_field = field(
            "invite-message",
            "Message",
            &format!(
                "<textarea id=\"invite-message\" name=\"message\" rows=\"6\" maxlength=\"{MESSAGE_MAX_CHARS}\"{aria}>{}</textarea>",
                html_escape(message)
            ),
            ""
        ),
        save_invitation_text = save.submit(),
        reset_to_default = Button::quiet("Reset to default").submit()
    )
}

/// Security section: last successful startup read per credential. Never values or paths.
/// Status rows. "Not checked" means the read was not attempted or did not succeed at startup.
fn security_section_html(s: &AppState) -> String {
    let row = |check: &Option<CredentialCheck>| -> String {
        match check {
            Some(c) => format!("Set. Read at startup, {}", time_html(c.checked_at)),
            None => "Not checked".to_owned(),
        }
    };
    let c = &s.credential_checks;
    format!(
        "<section class=\"card\" aria-labelledby=\"h-security\"><h2 id=\"h-security\">Security</h2>\
         <dl><dt>Auth service credential</dt><dd>{}</dd>\
         <dt>Sign service credential</dt><dd>{}</dd>\
         <dt>Share service credential</dt><dd>{}</dd>\
         <dt>Plan Sign credential</dt><dd>{}</dd>\
         <dt>Plan Share credential</dt><dd>{}</dd>\
         <dt>Licensing credential</dt><dd>{}</dd></dl></section>",
        row(&c.auth),
        row(&c.sign),
        row(&c.share),
        row(&c.plan_sign),
        row(&c.plan_share),
        row(&c.licence),
    )
}

/// TLS section: the mode Auth reports for this deployment, or unavailable. Never inferred.
/// Shown (operator step: change the TLS mode in Auth's configuration).
fn tls_section_html(tls: &TlsStatus) -> String {
    let value = match tls {
        TlsStatus::Known(mode) => html_escape(mode),
        TlsStatus::Unavailable => "Unavailable".to_owned(),
    };
    format!(
        "<section class=\"card\" aria-labelledby=\"h-tls\"><h2 id=\"h-tls\">TLS</h2>\
         <p class=\"muted\">Configure Auth TLS with <code>tls</code> and, for private firm TLS, <code>private_tls</code>.</p>\
         <dl><dt>Auth TLS mode</dt><dd>{value}</dd></dl></section>"
    )
}

/// Licence state/outcome to embed in the plan page alongside the plan results.
struct LicenceOutcome {
    /// `None` on a plain GET (no operation performed); `Some` after a form POST.
    result: Option<Result<Receipt, LicenceError>>,
    fingerprint: String,
}

/// Address, name and status of one settings page.
type SettingsItem = (&'static str, &'static str, &'static str);

struct SettingsItems {
    firm: SettingsItem,
    people: SettingsItem,
    signing: SettingsItem,
    sharing: SettingsItem,
    recording: SettingsItem,
    email: SettingsItem,
    plugins: SettingsItem,
    ai: SettingsItem,
    plan: SettingsItem,
    system: SettingsItem,
}

/// Every settings destination with its status. Status comes only from local
/// configuration already read for the page; configured is not verified.
/// Manage plugins shows the activation and key states on its own pages, so no
/// page that lists these waits for the plugin service.
fn settings_items(s: &AppState, firm: &FirmName) -> SettingsItems {
    let pick = |configured: bool, yes, no| if configured { yes } else { no };
    let firm_status = match firm {
        FirmName::Set(_) => "Firm name set",
        FirmName::Unset => "Firm name not set",
        FirmName::NotConfigured => "Not configured",
        FirmName::Unavailable => "Unavailable",
    };
    SettingsItems {
        firm: ("/app/admin/firm", "Firm details", firm_status),
        people: ("/app/admin/people", "People", "Manage people and access"),
        signing: ("/app/admin/signing", "Signing", pick(s.sign.is_some(), "Sign configured", "Sign not configured")),
        sharing: (
            "/app/admin/sharing",
            "Sharing",
            pick(s.share_management.is_some(), "Share management configured", "Share management not configured"),
        ),
        recording: ("/app/admin/recording", "Recording", pick(s.capture.is_some(), "Record configured", "Record not configured")),
        email: ("/app/admin/email", "Email", pick(s.mail_on(), "Firm mail configured", "Firm mail not configured")),
        ai: ("/app/admin/ai", "Firm AI", "Local model and cloud tests"),
        plugins: ("/app/admin/plugins", "Manage plugins", pick(s.plugins.is_some(), "Open to see status", "Not configured")),
        // Plan reads without a licence show a placeholder, so both are necessary.
        plan: ("/app/admin/plan", "Plan and usage", pick(s.plan.is_some() && s.licence.is_some(), "Plan configured", "Plan not configured")),
        system: ("/app/admin/system", "System", "Connection and identifiers"),
    }
}

/// One plain row for each page, with its status at the end.
fn settings_list(items: &[SettingsItem]) -> String {
    let rows: String = items
        .iter()
        .map(|(href, label, status)| {
            // Keep old bookmarks to the inline recording preference useful.
            let anchor = if *href == capture::RETENTION_PAGE { r#" id="recordings""# } else { "" };
            format!("<li><a href=\"{href}\"{anchor} data-settings-destination>{label}</a> <span class=\"status\">{status}</span></li>")
        })
        .collect();
    format!("<ul class=\"settings-list\">{rows}</ul>")
}

/// Administrator sections of Settings. Every link stays usable regardless of status.
fn settings_directory(s: &AppState, firm: &FirmName) -> String {
    let items = settings_items(s, firm);
    let list = settings_list;
    format!(
        "<p><a href=\"/app/admin/onboarding\" data-settings-destination>Open the firm setup checklist</a></p>\
         <section class=\"card\" aria-labelledby=\"h-settings-firm\"><h2 id=\"h-settings-firm\">Firm and access</h2>{}</section>\
         <section class=\"card\" aria-labelledby=\"h-settings-tools\"><h2 id=\"h-settings-tools\">Tools and integrations</h2>{}</section>\
         <section class=\"card\" aria-labelledby=\"h-settings-plan\"><h2 id=\"h-settings-plan\">Plan and operations</h2>{}</section>",
        list(&[items.firm, items.people, items.email]),
        list(&[items.signing, items.sharing, items.recording, items.plugins, items.ai]),
        list(&[items.plan, items.system]),
    )
}

/// What Auth reports about sign-in email, or `None` when it does not answer.
async fn read_mail_status(s: &AppState) -> Option<MailStatus> {
    let bridge = s.bridge.clone();
    tokio::task::spawn_blocking(move || bridge.mail_status().ok()).await.ok().flatten()
}

/// A warning when Auth reports that it sends no sign-in email. Empty when it does, or when the state is unknown.
fn sign_in_email_warning(status: Option<&MailStatus>) -> String {
    match status {
        Some(status) if !status.worker_running => {
            Message::warn("Linchpin cannot send sign-in emails. A new person cannot sign in until email works.").to_string()
        }
        _ => String::new(),
    }
}

fn plan_page(status: StatusCode, results: Option<[Observation; 2]>, licence: Option<LicenceOutcome>, s: &AppState, view: &PageState) -> Response {
    // Plan and licence only. Firm details, Sign, Security and TLS live in
    // their owning sections (/app/admin/firm, /app/admin/signing, /app/admin/system).
    let mut body = String::from("<h1>Plan and usage</h1>");
    let shell = Shell::new(s, view.firm.clone());
    let shell = match &view.session {
        Some(token) => shell.signed_in(token),
        None => shell,
    };

    // Licence section.
    body.push_str("<section class=\"card\" aria-labelledby=\"h-licence\"><h2 id=\"h-licence\">Licence</h2>");
    if let Some(lic) = &licence {
        // Status of the licence operation (if any).
        match &lic.result {
            None => {}
            Some(Ok(r)) => {
                let exp = time_html(r.expires_at);
                let applied = |i: usize| results.as_ref().is_some_and(|r| r[i].is_ok());
                let hosted = hosted_sign(s);
                let sign_paid = if hosted { crate::licence::receipt_entitled(r, now_secs() as i64) } else { applied(0) };
                let msg = match (sign_paid, applied(1)) {
                    (false, true) if hosted => {
                        format!("Licence applied to Share. It does not give Sign a paid plan. Revision {}. Expires {exp}.", r.revision)
                    }
                    (false, false) if hosted => {
                        "The licence does not give Sign a paid plan, and Share did not get it. Select Check for licence to try again.".to_owned()
                    }
                    (true, true) => format!("Licence applied to Sign and Share. Revision {}. Expires {exp}.", r.revision),
                    (true, false) => "The licence was applied to Sign but not to Share. Select Check for licence to try again.".to_owned(),
                    (false, true) => format!("Licence applied to Share. Sign is not set up on this server. Revision {}. Expires {exp}.", r.revision),
                    (false, false) => "The licence was received but not applied to Share. Select Check for licence to try again.".to_owned(),
                };
                body.push_str(&Message::info(&msg).to_string());
            }
            Some(Err(e)) => {
                body.push_str(&Message::bad(licence_error_message(*e)).to_string());
            }
        }
        body.push_str(&format!("<p class=\"muted\">Deployment credential fingerprint: <code>{}</code></p>", html_escape(&lic.fingerprint)));
        body.push_str(&format!(
            "<form method=\"post\" action=\"/app/admin/licence/code\" data-guard>\
             {code}\
             <p>{activate_licence}</p></form>\
             <form method=\"post\" action=\"/app/admin/licence/check\" data-guard>\
             <p>{check_for_licence}</p></form>",
            code = field(
                "licence-code",
                "Licence code",
                "<input id=\"licence-code\" name=\"code\" type=\"text\" required maxlength=\"256\" autocomplete=\"off\" spellcheck=\"false\">",
                ""
            ),
            activate_licence = Button::main("Activate licence").submit(),
            check_for_licence = Button::soft("Check for licence").submit()
        ));
    } else {
        body.push_str("<p>Linchpin has not connected your licence yet. Contact support.</p>");
    }
    body.push_str("</section>");

    let Some(results) = results else {
        if licence.is_some() {
            body.push_str("<p>Plan and usage are not set up on this server.</p>");
        }
        return page(status, "Plan and usage", "/app/admin/plan", &shell, &body);
    };
    let receipt = licence.as_ref().and_then(|lic| lic.result.as_ref()).and_then(|result| result.as_ref().ok());
    for (product, result) in PRODUCTS.into_iter().zip(results) {
        let name = product_name(product);
        let id = slug(product);
        if matches!(product, PlanProduct::Sign) && (s.sign.is_none() || hosted_sign(s)) {
            // No receipt form: a pasted receipt has no effect on hosted Sign, or without Sign.
            let sign = if s.sign.is_none() { "<p>Sign is not set up on this server.</p>".to_owned() } else { hosted_sign_html(receipt) };
            body.push_str(&format!("<section class=\"card\" aria-labelledby=\"h-{id}\"><h2 id=\"h-{id}\">{name}</h2>{sign}</section>"));
            continue;
        }
        body.push_str(&format!(
            "<section class=\"card\" aria-labelledby=\"h-{id}\"><h2 id=\"h-{id}\">{name}</h2>{}",
            render_plan_result(product, result)
        ));
        body.push_str(&format!(
            "<details><summary>Advanced</summary><form method=\"post\" action=\"/app/admin/{id}/activate\" data-guard>\
             {receipt_field}\
             <p>{activate_name_receipt}</p></form></details></section>",
            receipt_field = field(
                &format!("r-{id}"),
                &format!("{name} receipt"),
                &format!(
                    "<textarea id=\"r-{id}\" name=\"receipt\" required maxlength=\"4096\" autocomplete=\"off\" spellcheck=\"false\"></textarea>"
                ),
                ""
            ),
            activate_name_receipt = Button::soft(&format!("Activate {name} receipt")).submit()
        ));
    }
    page(status, "Plan and usage", "/app/admin/plan", &shell, &body)
}

// ── layout ───────────────────────────────────────────────────────────────────

const NOSNIFF: HeaderName = header::X_CONTENT_TYPE_OPTIONS;
const CSP: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; img-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'";

fn html(status: StatusCode, body: String) -> Response {
    (
        status,
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
            (header::CONTENT_SECURITY_POLICY, CSP),
            (NOSNIFF, "nosniff"),
        ],
        body,
    )
        .into_response()
}

const SHARE_PLACES: [(&str, &str); 2] = [("/app/share", "New share"), ("/app/share/sent", "Sent")];

/// An app's places, shown below its name in the rail. The app link itself marks the open item.
fn places_nav(app: &str, current: &str, places: &[(&str, &str)]) -> String {
    format!("<nav aria-label=\"{app}\"><ul>{}</ul></nav>", place_links(current, places))
}

fn place_links(current: &str, places: &[(&str, &str)]) -> String {
    places
        .iter()
        .map(|(href, label)| {
            let here = if *href == current { " aria-current=\"page\"" } else { "" };
            format!("<li><a href=\"{href}\"{here}>{label}</a></li>")
        })
        .collect()
}

/// The Settings places, in the groups of the Settings page.
fn admin_nav(current: &str) -> String {
    let groups: String = ADMIN_PLACES
        .iter()
        .map(|(group, places)| {
            let id = group.to_lowercase();
            format!("<p class=\"rail-group\" id=\"rail-{id}\">{group}</p><ul aria-labelledby=\"rail-{id}\">{}</ul>", place_links(current, places))
        })
        .collect();
    format!("<nav aria-label=\"Admin sections\">{groups}</nav>")
}

/// The signed-in shell: skip link, rail, live region and update prompt around
/// `main`. `current` names the rail destination: an app id, or an admin path
/// that also opens the Settings sections. A page behind `admin_gate` passes its
/// path; an access error passes `admin`, which shows no sections.
fn page(status: StatusCode, title: &str, current: &str, shell: &Shell, main: &str) -> Response {
    let mut placed = chat::placements(shell, current).unwrap_or_else(|| shell.clone());
    assistant_plugin::placement(&mut placed, current);
    if placed.plugins && placed.tag.is_some() && current != "draft-item" {
        placed.app_tools.push(RESEARCH_TOOL);
    }
    let shell = &placed;
    let sections = if current.starts_with("/app/admin") || current == "/app/settings" { admin_nav(current) } else { String::new() };
    let in_settings = !sections.is_empty() || current == "admin";
    let in_sign = current == "sign" || current.starts_with("/app/sign/");
    let sign_places = if in_sign && shell.drafts { places_nav("Sign", current, &shell.sign_places()) } else { String::new() };
    let in_share = current == "share" || current.starts_with("/app/share/");
    let share_places = if in_share && shell.share { places_nav("Share", current, &SHARE_PLACES) } else { String::new() };
    let link = |id: &str, href: &str, label: &str, places: &str| {
        // `/app/admin` is the Settings page under its other address.
        let here = if id == current || href == current || (id == "draft" && current == "draft-item") || (id == "settings" && current == "/app/admin")
        {
            " aria-current=\"page\""
        } else if (id == "settings" && in_settings) || (id == "sign" && in_sign) || (id == "share" && in_share) {
            " class=\"rail-active\""
        } else {
            ""
        };
        // The phone bar has Home, Sign, Share, Record and More. The rest are behind More.
        let extra = if !matches!(id, "home" | "sign" | "share") { " class=\"rail-extra\"" } else { "" };
        // First-party rail glyphs from the approved staff-workspace reference (#338).
        let glyph = match id {
            "home" => r#"<path d="m3 11 9-8 9 8M5 10v11h14V10M10 21v-6h4v6"/>"#,
            "search" => r#"<circle cx="11" cy="11" r="7"/><path d="m16 16 5 5"/>"#,
            "sign" => r#"<path d="m4 20 2-6L17 3l4 4L10 18zM14 6l4 4"/>"#,
            "share" => r#"<path d="m8 12 8-5m-8 5 8 5"/><circle cx="5" cy="12" r="3"/><circle cx="19" cy="5" r="3"/><circle cx="19" cy="19" r="3"/>"#,
            "draft" => r#"<path d="M14 3H6v18h12V7zM14 3v5h4M9 12h6M9 16h6"/>"#,
            "finance" => r#"<path d="M5 3h14v18l-3-2-2 2-2-2-2 2-2-2-3 2zM9 8h6M9 12h6"/>"#,
            "time" => r#"<path d="M4 6h16v14H4zM4 10.5h16M8 3.5V8M16 3.5V8"/>"#,
            "convert" => r#"<path d="M11 3H4v18h11v-5M11 3l4 4v2M11 3v4h4M9 12.5h12m-3.5-3.5 3.5 3.5-3.5 3.5"/>"#,
            "capture" => r#"<path d="M8 6h12M8 12h12M8 18h12M3 6h1M3 12h1M3 18h1"/>"#,
            "first-party-app" | "plugins" => r#"<path d="M9 3v5M15 3v5M6 8h12v4a6 6 0 0 1-12 0zM12 18v3"/>"#,
            "settings" => r#"<circle cx="12" cy="12" r="3"/><path d="M10 3h4l1 3 3 1 3 3v4l-3 3-3 1-1 3h-4l-1-3-3-1-3-3v-4l3-3 3-1z"/>"#,
            _ => r#"<circle cx="12" cy="8" r="4"/><path d="M4 21v-2a8 8 0 0 1 16 0v2"/>"#,
        };
        format!(
            "<li{extra}><a href=\"{href}\"{here}><svg aria-hidden=\"true\" viewBox=\"0 0 24 24\">{glyph}</svg>\
             <span class=\"rail-label\">{label}</span></a>{places}</li>"
        )
    };
    let firm_label = shell.firm.label().map(|text| format!("<p class=\"firm-name\">{}</p>", html_escape(text))).unwrap_or_default();
    let tag = shell.tag.as_ref().map(|tag| format!(" data-session-tag=\"{tag}\"")).unwrap_or_default();
    let app_destinations: String = shell
        .draft
        .then_some(&DRAFT_DESTINATION)
        .into_iter()
        .chain(shell.finance.then_some(&FINANCE_DESTINATION))
        .chain(shell.time.then_some(&TIME_DESTINATION))
        .chain(shell.app_destinations.iter().filter(|_| shell.tag.is_some()))
        .map(|app| link(app.id, app.href, &html_escape(app.label), ""))
        .collect();
    // The Draft editor has no session tag, but its page also has a signed-in person.
    let app_tools = if shell.tag.is_some() || current == "draft-item" { shell.app_tools.as_slice() } else { &[] };
    let mut more_tools = String::new();
    if !app_tools.is_empty() {
        let buttons: String = app_tools.iter().map(AppTool::more_button).collect();
        more_tools = format!("<ul class=\"rail-tools\" aria-label=\"Tools\">{buttons}</ul>");
    }
    let tools = match current {
        _ if shell.tag.is_some() => tool_strip(shell.record, app_tools),
        // The Draft editor loads as its own page, which would end a recording, so it has no Record.
        "draft-item" => tool_strip(false, app_tools),
        _ => String::new(),
    };
    let [light_canvas, dark_canvas] = *CANVAS_COLOURS;
    let body = if main.contains("class=\"product-grid") { main.to_owned() } else { product_grid(main) };
    html(
        status,
        format!(
            "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
             <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
             <title>{title} — Linchpin</title>\
             <link rel=\"icon\" href=\"/app/linchpin-favicon.svg\" type=\"image/svg+xml\">\
             <link rel=\"manifest\" href=\"/app/manifest.webmanifest\">\
             <meta name=\"theme-color\" content=\"{light_canvas}\">\
             <meta name=\"theme-color\" content=\"{dark_canvas}\" media=\"(prefers-color-scheme: dark)\">\
             <link rel=\"stylesheet\" href=\"/app/shell.css\">\
             <script src=\"/app/shell.js\" defer></script></head><body>\
             <a class=\"skip\" href=\"#main\">Skip to content</a>\
             <p id=\"update\" class=\"message\" data-tone=\"warn\" role=\"status\" hidden>A new version is ready. {update_now}</p>\
             <p id=\"net\" class=\"message\" data-tone=\"warn\" role=\"status\"></p>\
             <div class=\"staff-shell\"{tag}>\
             <nav class=\"app-rail\" aria-label=\"Linchpin apps\" data-rail=\"open\"><div class=\"rail-head\"><img class=\"brand\" src=\"/app/linchpin-favicon.svg\" alt=\"\" aria-hidden=\"true\">\
             {firm_label}{menu}</div>\
             <ul>{}{}{}{}{}{}{}{}</ul>{more_tools}<ul class=\"rail-account\">{}{}</ul></nav>\
             <main id=\"main\" class=\"product-main\" tabindex=\"-1\">{body}</main>{tools}\
             </div></body></html>",
            link("home", "/app/", "Home", ""),
            link("search", "/app/search", "Search", ""),
            link("sign", "/app/sign", "Sign", &sign_places),
            link("share", "/app/share", "Share", &share_places),
            app_destinations,
            if shell.convert { link("convert", "/app/convert", "Convert", "") } else { String::new() },
            if shell.capture { link("capture", "/app/capture", "Recordings", "") } else { String::new() },
            if shell.plugins { link("plugins", "/app/plugins", "Plugins", "") } else { String::new() },
            link("settings", "/app/settings", "Settings", &sections),
            link("profile", "/app/profile", "Profile", ""),
            update_now = Button::soft("Update now").id("update-now"),
            menu = Button::frame(
                "rail-toggle",
                "<svg aria-hidden=\"true\" viewBox=\"0 0 24 24\"><path d=\"M14 6l-6 6 6 6\"/></svg><span class=\"rail-label\">Menu</span>"
            )
            .hidden()
        ),
    )
}

/// A staff destination admitted by the host, with a fixed same-origin route.
#[derive(Clone)]
struct AppDestination {
    id: &'static str,
    href: &'static str,
    label: &'static str,
}

const DRAFT_DESTINATION: AppDestination = AppDestination { id: "draft", href: "/app/draft", label: "Draft" };
const FINANCE_DESTINATION: AppDestination = AppDestination { id: "finance", href: "/app/finance", label: "Finance" };
const TIME_DESTINATION: AppDestination = AppDestination { id: "time", href: "/app/time", label: "Timesheet" };

/// App tools are compiled into the host. Never fill these fields from a manifest or an
/// upstream response. The owning route must independently check access on every request.
/// A panel with `data-tool-source` is empty: `shell.js` gets its contents from the service of the app.
#[derive(Clone)]
struct AppTool {
    id: &'static str,
    label: &'static str,
    glyph: &'static str,
    panel: &'static str,
    status: &'static str,
    phone_bar: bool,
}

const RESEARCH_TOOL: AppTool = AppTool {
    id: "research",
    label: "Research",
    glyph: r#"<path d="M12 6Q7 3 2 5v14q5-2 10 1 5-3 10-1V5q-5-2-10 1v14"/>"#,
    panel: include_str!("../assets/research-tool.html"),
    status: "",
    phone_bar: false,
};

const RECORD_TOOL: AppTool = AppTool {
    id: "record",
    label: "Record",
    glyph: r#"<path d="M9 6a3 3 0 0 1 6 0v5a3 3 0 0 1-6 0zM6 11a6 6 0 0 0 12 0m-6 6v4m-3 0h6"/>"#,
    panel: include_str!("../assets/record-tool.html"),
    status: "",
    phone_bar: true,
};

const TIME_TOOL: AppTool = AppTool {
    id: "time",
    label: "Time",
    glyph: r#"<path d="M12 4a8 8 0 1 0 0 16 8 8 0 0 0 0-16M12 8v4l3 2"/>"#,
    panel: include_str!("../assets/time-tool.html"),
    status: "<span data-tool-status></span>",
    phone_bar: false,
};

impl AppTool {
    fn button(&self, class: &'static str, status: &str) -> String {
        let button = Button::frame(
            class,
            &format!("<svg aria-hidden=\"true\" viewBox=\"0 0 24 24\">{}</svg><span>{}</span>{status}", self.glyph, html_escape(self.label)),
        )
        .attr("aria-controls", &format!("tool-{}", self.id))
        .attr("aria-expanded", "false");
        let button = if self.id == RESEARCH_TOOL.id { button.hidden() } else { button };
        button.to_string()
    }

    fn more_button(&self) -> String {
        format!("<li>{}</li>", self.button("rail-tool", ""))
    }

    fn strip_button(&self) -> String {
        let placement = if self.phone_bar { "strip-phone-tool" } else { "strip-desktop-tool" };
        format!("<li class=\"{placement}\">{}</li>", self.button("product-rail-icon strip-button", self.status))
    }
}

/// The right strip and its app-wide tools. They are outside `<main>`, so they stay when the
/// browser changes the page. The script adds the open item's tools below the separator.
fn tool_strip(record: bool, app_tools: &[AppTool]) -> String {
    let tools = record.then_some(&RECORD_TOOL).into_iter().chain(app_tools);
    let panels: String = tools.clone().map(|tool| tool.panel).collect();
    let buttons: String = tools.map(AppTool::strip_button).collect();
    format!(
        "{panels}<aside class=\"tool-strip\" aria-label=\"Tools\" hidden>\
         <ul class=\"strip-app-tools\">{buttons}</ul><div class=\"strip-item-tools\" role=\"group\" aria-label=\"Tools for the open item\"></div></aside>"
    )
}

/// The page frame for a view without its own grid. It has no side panels; the
/// body keeps the page's only `<h1>`.
fn product_grid(body: &str) -> String {
    format!(
        "<div class=\"product-grid page-grid\"><section class=\"product-preview\"><div class=\"product-preview-content\">{body}</div></section></div>"
    )
}

/// Bare page for views with no session: no switcher, no script.
fn bare(status: StatusCode, title: &str, body: &str) -> Response {
    html(
        status,
        format!(
            "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
             <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
             <title>{title} — Linchpin</title><link rel=\"icon\" href=\"/app/linchpin-favicon.svg\" type=\"image/svg+xml\"><link rel=\"stylesheet\" href=\"/app/shell.css\"></head>\
             <body><main>{body}</main></body></html>"
        ),
    )
}

/// 401: the session is missing, ended or revoked. Auth is mounted on the same
/// origin, so `/login` is reachable. No automatic redirect: the user chooses
/// when to sign in, so the explanation stays on screen.
fn signed_out() -> Response {
    bare(
        StatusCode::UNAUTHORIZED,
        "Sign in",
        "<h1>Sign in to Linchpin</h1><p>Your session is missing, ended or was signed out.</p><p><a href=\"/login?next=/app/\">Sign in</a></p>",
    )
}

/// 503: Auth could not be reached. The session may still be valid.
fn disconnected() -> Response {
    bare(
        StatusCode::SERVICE_UNAVAILABLE,
        "Disconnected",
        "<h1>Cannot reach sign-in</h1><p>Linchpin cannot check your session. Check your connection, then try again. You are not signed out.</p><p><a href=\"\">Try again</a></p>",
    )
}

#[cfg(test)]
mod shell_tests {
    use super::*;

    #[tokio::test]
    async fn admitted_app_placements_require_a_signed_in_shell() {
        let mut shell = Shell::guest();
        shell.capture = true;
        shell.record = true;
        shell.app_destinations.push(AppDestination { id: "first-party-app", href: "/app/example", label: "Example & notes" });
        shell.app_tools.push(AppTool {
            id: "example",
            label: "Example tool",
            glyph: r#"<path d="M3 4h18v16H3z"/>"#,
            panel: r#"<section class="tool-panel" id="tool-example" aria-label="Example tool" hidden><div class="product-panel-heading"><h2 tabindex="-1">Example tool</h2></div></section>"#,
            status: r#"<time data-elapsed-seconds="12" data-running="true">00:00:12</time>"#,
            phone_bar: false,
        });

        async fn rendered(shell: &Shell) -> String {
            let response = page(StatusCode::OK, "Example", "/app/example", shell, "<h1>Example</h1>");
            String::from_utf8(axum::body::to_bytes(response.into_body(), 128_000).await.unwrap().to_vec()).unwrap()
        }

        let anonymous = rendered(&shell).await;
        assert!(!anonymous.contains("Example &amp; notes"));
        assert!(!anonymous.contains("tool-example"));

        let signed_in = rendered(&shell.signed_in("synthetic-session")).await;
        assert!(signed_in.contains(r#"<a href="/app/example" aria-current="page">"#));
        assert!(signed_in.contains("Example &amp; notes"));
        assert_eq!(signed_in.matches(r#"aria-controls="tool-example""#).count(), 2);
        assert_eq!(signed_in.matches(r#"id="tool-example""#).count(), 1);
        assert_eq!(signed_in.matches(r#"aria-controls="tool-record""#).count(), 1);
        assert!(signed_in.contains(r#"data-elapsed-seconds="12" data-running="true""#));
    }
}
