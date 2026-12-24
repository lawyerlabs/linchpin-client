//! Browser-only sign-in and passkey management. All store work is bounded and
//! off the async executor; mail delivery never holds the request store or
//! delays responses.
//!
//! Every non-GET request needs the exact configured Origin and a custom CSRF
//! header. Email sign-in and unauth passkey start also prove the short-lived
//! pre-auth binding; registration, removal, recovery and policy actions
//! require a live session whose permission the store re-checks inside the same
//! transaction as the mutation. Passkey login finish takes the ceremony id from
//! the browser-bound `__Host-auth-passkey` cookie and the CSRF value from the
//! header, never from form input.
use crate::{
    config::StaffProxy,
    error::AuthError,
    ids, mail,
    store::{Store, membership::ActorProof, native, passkey::StartedCeremony},
};
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{ConnectInfo, State},
    http::{HeaderMap, HeaderValue, Method, Request, StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::any,
};
use std::{
    net::SocketAddr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::{Semaphore, mpsc};
use webauthn_rs::prelude::{Webauthn, WebauthnBuilder};
use zeroize::Zeroizing;

const PREAUTH: &str = "__Host-auth-preauth";
const PASSKEY: &str = "__Host-auth-passkey";
const SESSION: &str = "__Host-auth-session";
const PASSKEY_COOKIE_AGE: u32 = 300;
const SESSION_COOKIE_AGE: u32 = 43_200;
const GENERIC: &str = "If this address can sign in, a code will arrive. Enter the latest code below.";
const EMAIL_OFF: &str = "Email is off on this server. Sign-in codes are not available.";
/// One answer for every refused bootstrap request, whatever the cause.
const BOOTSTRAP_REFUSED: &str = "This did not work. The link may be incomplete, expired, replaced or already used. Try again, or make a new link on the server. If you already created a passkey, use the sign-in page.";
/// Real WebAuthn registration/assertion JSON is larger than an ordinary form;
/// only the finish routes get this bound.
const PASSKEY_BODY_LIMIT: usize = 64 * 1024;

struct Delivery {
    recipient: String,
    message: Zeroizing<String>,
}

#[derive(Default)]
struct MailOutcomes {
    failed: u64,
    last_failure_at: Option<i64>,
    last_success_at: Option<i64>,
    last_failure_kind: Option<&'static str>,
}

fn record_outcome(outcomes: &Mutex<MailOutcomes>, result: Result<(), mail::MailError>) {
    let mut outcomes = outcomes.lock().unwrap_or_else(|e| e.into_inner());
    let now = crate::clock::Clock::now(&crate::clock::SystemClock);
    match result {
        Ok(()) => outcomes.last_success_at = Some(now),
        Err(error) => {
            outcomes.failed = outcomes.failed.saturating_add(1);
            outcomes.last_failure_at = Some(now);
            outcomes.last_failure_kind = Some(match error {
                mail::MailError::Failed => "failed",
                mail::MailError::Timeout => "timeout",
            });
        }
    }
}

#[derive(Clone)]
pub struct Browser {
    store: Arc<Mutex<Store>>,
    origin: String,
    rp_id: String,
    webauthn: Arc<Webauthn>,
    slots: Arc<Semaphore>,
    mail: mpsc::Sender<Delivery>,
    mail_healthy: Arc<AtomicBool>,
    mail_outcomes: Arc<Mutex<MailOutcomes>>,
    /// Admission endpoints answer only when the operator starts the service
    /// with `--admission`. A restored database never enables them by itself.
    admission: bool,
    /// Reports `private_firm` on `/internal/v1/tls/mode`; set from startup config.
    private_tls: bool,
    /// The operator turned mail off: no code can be sent.
    email_off: bool,
    /// Serves the first-administrator link. Only `staff_routes` turns it on, so
    /// the private full listener never does.
    bootstrap: bool,
    /// The trusted proxy in front of the staff listener. Only `staff_handle` reads it.
    staff_proxy: Option<StaffProxy>,
}

impl Browser {
    /// A single bounded submission worker. Admission precedes issuance; a full
    /// or closed queue refuses every address with the same unavailable response.
    /// The passkey configuration is built first: an invalid origin/RP pair
    /// fails here, with a fixed diagnostic, before any worker is spawned.
    pub fn new(store: Store, origin: String, rp_id: String, transport: Arc<dyn mail::MailTransport>) -> std::io::Result<Self> {
        let parsed = url::Url::parse(&origin)
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "browser origin is not a canonical HTTPS origin"))?;
        if parsed.scheme() != "https" || parsed.origin().ascii_serialization() != origin {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "browser origin is not a canonical HTTPS origin"));
        }
        // Exactly the configured origin and RP ID: no subdomains and no port
        // flexibility, so a ceremony cannot be satisfied from another host.
        let webauthn = WebauthnBuilder::new(&rp_id, &parsed)
            .and_then(|builder| builder.allow_subdomains(false).allow_any_port(false).build())
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "passkey relying-party configuration is invalid"))?;
        let (sender, mut receiver) = mpsc::channel::<Delivery>(32);
        let healthy = Arc::new(AtomicBool::new(true));
        let status = healthy.clone();
        let outcomes = Arc::new(Mutex::new(MailOutcomes::default()));
        let worker_outcomes = outcomes.clone();
        std::thread::Builder::new().name("auth-code-mail".into()).spawn(move || {
            while let Some(delivery) = receiver.blocking_recv() {
                // Submission failure is not confirmation of delivery. Keep
                // the queue bounded and let the user retry after cooldown.
                record_outcome(&worker_outcomes, transport.deliver(&delivery.recipient, &delivery.message));
            }
            status.store(false, Ordering::Release);
        })?;
        Ok(Self {
            store: Arc::new(Mutex::new(store)),
            origin,
            rp_id,
            webauthn: Arc::new(webauthn),
            slots: Arc::new(Semaphore::new(16)),
            mail: sender,
            mail_healthy: healthy,
            mail_outcomes: outcomes,
            admission: false,
            private_tls: false,
            email_off: false,
            bootstrap: false,
            staff_proxy: None,
        })
    }

    /// Turns the delegation and admission-check endpoints on or off.
    pub fn with_admission(mut self, on: bool) -> Self {
        self.admission = on;
        self
    }

    /// Records the startup TLS mode that `/internal/v1/tls/mode` reports.
    pub fn with_private_tls(mut self, on: bool) -> Self {
        self.private_tls = on;
        self
    }

    /// Records the trusted proxy in front of the staff listener.
    pub fn with_staff_proxy(mut self, proxy: Option<StaffProxy>) -> Self {
        self.staff_proxy = proxy;
        self
    }

    /// Records that the operator turned mail off.
    pub fn with_email_off(mut self, off: bool) -> Self {
        self.email_off = off;
        self
    }

    async fn store<T: Send + 'static>(&self, operation: impl FnOnce(&mut Store) -> Result<T, AuthError> + Send + 'static) -> Result<T, AuthError> {
        let permit = self.slots.clone().try_acquire_owned().map_err(|_| AuthError::RateLimited)?;
        let store = self.store.clone();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let mut store = store.lock().map_err(|_| AuthError::DataDirectory("store unavailable"))?;
            operation(&mut store)
        })
        .await
        .map_err(|_| AuthError::DataDirectory("store unavailable"))?
    }

    fn deliver(&self, permit: mpsc::OwnedPermit<Delivery>, recipient: String, code: Option<String>) {
        if let Some(code) = code {
            let code = Zeroizing::new(code);
            match mail::login_code_message(&recipient, &code, crate::clock::Clock::now(&crate::clock::SystemClock)) {
                Ok(message) => {
                    permit.send(Delivery { recipient, message: Zeroizing::new(message) });
                }
                // A message that cannot be composed is a failed submission, not silence.
                Err(error) => record_outcome(&self.mail_outcomes, Err(error)),
            }
        }
    }

    async fn admission(&self) -> Result<mpsc::OwnedPermit<Delivery>, ()> {
        if !self.mail_healthy.load(Ordering::Acquire) || self.mail.is_closed() {
            return Err(());
        }
        tokio::time::timeout(Duration::from_millis(250), self.mail.clone().reserve_owned()).await.map_err(|_| ())?.map_err(|_| ())
    }
}

pub fn routes(browser: Browser) -> Router {
    Router::new().fallback(any(handle)).with_state(browser)
}

/// Browser and native clients only; service-to-service endpoints remain private.
/// This constructor does not itself configure a listener or network boundary.
pub fn staff_routes(mut browser: Browser) -> Router {
    browser.bootstrap = true;
    Router::new().fallback(any(staff_handle)).with_state(browser)
}

async fn staff_handle(State(browser): State<Browser>, peer: ConnectInfo<SocketAddr>, request: Request<Body>) -> Response {
    if !staff_allowed(request.method(), request.uri().path()) {
        let mut response = StatusCode::NOT_FOUND.into_response();
        secure_headers(&mut response);
        return response;
    }
    let peer = match browser.staff_proxy {
        Some(StaffProxy::TailscaleServe) => ConnectInfo(serve_client(request.headers(), peer.0)),
        None => peer,
    };
    handle(State(browser), peer, request).await
}

/// The tailnet device that Tailscale Serve names. Anything but one plain address
/// keeps the socket peer, so an unexpected header never gives a fresh limit.
fn serve_client(headers: &HeaderMap, peer: SocketAddr) -> SocketAddr {
    let mut values = headers.get_all("x-forwarded-for").iter();
    match (values.next().and_then(|value| value.to_str().ok()?.parse().ok()), values.next()) {
        (Some(ip), None) => SocketAddr::new(ip, peer.port()),
        _ => peer,
    }
}

fn staff_allowed(method: &Method, path: &str) -> bool {
    if method == Method::GET || method == Method::HEAD {
        matches!(
            path,
            "/auth.js"
                | "/auth.css"
                | "/"
                | "/login"
                | "/native/authorize"
                | "/native/session"
                | "/native/admin/users"
                | "/passkeys"
                | "/admin"
                | "/bootstrap"
        )
    } else if method == Method::POST {
        browser_post(path) || matches!(path, "/native/delegate" | "/native/exchange" | "/native/refresh" | "/native/revoke")
    } else {
        false
    }
}

fn browser_post(path: &str) -> bool {
    matches!(
        path,
        "/login"
            | "/login/resend"
            | "/login/verify"
            | "/sign-out"
            | "/admin/users"
            | "/admin/users/disable"
            | "/admin/users/enable"
            | "/admin/recovery"
            | "/admin/policy"
            | "/admin/links/grant"
            | "/admin/links/revoke"
            | "/passkeys/register/start"
            | "/passkeys/register/finish"
            | "/passkeys/login/start"
            | "/passkeys/login/finish"
            | "/passkeys/remove"
            | "/native/authorize"
            | "/devices/revoke"
            | "/bootstrap/start"
            | "/bootstrap/finish"
    )
}

async fn handle(State(browser): State<Browser>, ConnectInfo(peer): ConnectInfo<SocketAddr>, request: Request<Body>) -> Response {
    let (parts, body) = request.into_parts();
    let mut request_headers = parts.headers;
    request_headers.remove("x-restart");
    if parts.uri.query().is_some_and(|query| url::form_urlencoded::parse(query.as_bytes()).any(|(key, value)| key == "restart" && value == "1")) {
        request_headers.insert("x-restart", HeaderValue::from_static("1"));
    }
    let mut response = route(&browser, peer, &parts.method, &parts.uri, &request_headers, body).await;
    secure_headers(&mut response);
    if parts.method == Method::HEAD {
        *response.body_mut() = Body::empty();
    }
    response
}

/// The GET and HEAD pages and assets.
async fn page_for(browser: &Browser, path: &str, uri: &axum::http::Uri, headers: &HeaderMap) -> Response {
    match path {
        "/auth.js" => ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8")], include_str!("auth.js")).into_response(),
        "/auth.css" => (
            [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
            concat!(include_str!("../../../assets/browser-tokens.css"), "\n", include_str!("auth.css")),
        )
            .into_response(),
        "/" | "/login" => match staff_next(uri.query()) {
            Some(next) => staff_login(browser, headers, &next).await,
            None => page(browser, headers, None, signed_out_notice(uri.query())).await,
        },
        "/native/authorize" => native_authorize_page(browser, headers, uri.query().unwrap_or_default()).await,
        "/native/session" => native_session(browser, headers).await,
        "/native/admin/users" => native_staff_directory(browser, headers, uri.query()).await,
        // Admin lives in linchpin-app now (#405). Anonymous and staff requests get the same redirect; the target enforces admin_gate.
        "/admin" | "/admin/links" => (StatusCode::SEE_OTHER, [(header::LOCATION, "/app/admin/people")]).into_response(),
        "/passkeys" => passkeys_page(browser, headers).await,
        "/bootstrap" if browser.bootstrap => bootstrap_page(browser).await,
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Dispatches one request by method and path. `handle` adds the shared response headers.
async fn route(browser: &Browser, peer: SocketAddr, method: &Method, uri: &axum::http::Uri, headers: &HeaderMap, body: Body) -> Response {
    let path = uri.path();
    if method == Method::GET || method == Method::HEAD {
        page_for(browser, path, uri, headers).await
    } else if method != Method::POST {
        StatusCode::METHOD_NOT_ALLOWED.into_response()
    } else if path == "/native/delegate" {
        native_delegate(browser, headers, body).await
    } else if path == "/internal/v1/admission/check" {
        admission_check(browser, headers, body).await
    } else if path == "/internal/v1/draft/linked-owners" {
        draft_linked_owners(browser, headers, body).await
    } else if path == "/internal/v1/session/delegate" {
        session_delegate_handler(browser, headers, body).await
    } else if path == "/internal/v1/tls/mode" {
        tls_mode_handler(browser, headers, body).await
    } else if path == "/internal/v1/mail/status" {
        mail_status_handler(browser, headers, body).await
    } else if let Some(operation) = path.strip_prefix("/internal/v1/members/") {
        members_handler(browser, operation, headers, body).await
    } else if matches!(path, "/native/exchange" | "/native/refresh" | "/native/revoke") {
        // Native client calls: no browser cookies or Origin; proof is the
        // code/verifier or the refresh token in the bounded JSON body.
        native_json(browser, path, headers, body).await
    } else {
        browser_form_post(browser, peer, path, headers, body).await
    }
}

/// A same-origin browser form POST: Origin and CSRF header, a known path, a
/// form body within its size limit and a read deadline, then `mutate`.
async fn browser_form_post(browser: &Browser, peer: SocketAddr, path: &str, headers: &HeaderMap, body: Body) -> Response {
    if single_header(headers, "origin") != Some(browser.origin.as_str()) || single_header(headers, "x-csrf-token").is_none() {
        return StatusCode::FORBIDDEN.into_response();
    }
    if !browser_post(path) {
        return StatusCode::NOT_FOUND.into_response();
    }
    if browser.email_off && matches!(path, "/login" | "/login/resend" | "/login/verify") {
        return (StatusCode::SERVICE_UNAVAILABLE, EMAIL_OFF).into_response();
    }
    if single_header(headers, "content-type") != Some("application/x-www-form-urlencoded") {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    let limit = if path.ends_with("/finish") { PASSKEY_BODY_LIMIT } else { 2048 };
    match tokio::time::timeout(Duration::from_secs(5), to_bytes(body, limit)).await {
        Ok(Ok(bytes)) => mutate(browser, peer, path, headers, &bytes).await,
        _ => StatusCode::BAD_REQUEST.into_response(),
    }
}

fn secure_headers(response: &mut Response) {
    let out = response.headers_mut();
    out.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    out.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'none'; img-src 'self'; style-src 'self'; script-src 'self'; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'",
        ),
    );
    out.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    out.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
}

fn single_header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?.to_str().ok()?;
    if values.next().is_some() { None } else { Some(value) }
}

fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    let mut found = None;
    for line in headers.get_all(header::COOKIE) {
        for entry in line.to_str().ok()?.split(';') {
            let Some((key, value)) = entry.trim().split_once('=') else { continue };
            if key == name {
                if found.is_some() || value.len() > 256 || !value.bytes().all(|b| b.is_ascii_hexdigit() || b == b'.') {
                    return None;
                }
                found = Some(value.to_owned());
            }
        }
    }
    found
}

fn set_cookie(response: &mut Response, name: &str, value: &str, age: u32) {
    if let Ok(value) = HeaderValue::from_str(&format!("{name}={value}; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age={age}")) {
        response.headers_mut().append(header::SET_COOKIE, value);
    }
}

/// The wheel mark, served same-origin by the staff app (linchpin-app `BRAND_MARK`),
/// so Auth and the PWA show the same mark without duplicating the asset.
const MARK: &str = r#"<img class="mark" src="/app/linchpin-favicon.svg" alt="" aria-hidden="true">"#;

fn document(title: &str, content: &str) -> Response {
    render_document(title, content, None)
}

fn signed_in_document(title: &str, content: &str, current: &str) -> Response {
    render_document(title, content, Some(current))
}

fn render_document(title: &str, content: &str, navigation: Option<&str>) -> Response {
    let nav = navigation.map(|current| {
        let link = |path: &str, label: &str| {
            let selected = if current == path { " aria-current=\"page\"" } else { "" };
            format!("<a href=\"{path}\"{selected}>{label}</a>")
        };
        format!(
            "<aside class=\"sidebar\"><div class=\"brand\">{MARK}Linchpin</div><nav aria-label=\"Account navigation\">{}{}</nav></aside>",
            link("/", "Account"),
            link("/passkeys", "Manage passkeys")
        )
    });
    let class = if nav.is_some() { "workspace" } else { "entry" };
    let sidebar = nav.unwrap_or_default();
    Html(format!("<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>{title} — Linchpin</title><link rel=\"icon\" href=\"/app/linchpin-favicon.svg\" type=\"image/svg+xml\"><link rel=\"stylesheet\" href=\"/auth.css\"><script src=\"/auth.js\" defer></script></head><body class=\"{class}\"><a class=\"skip\" href=\"#main\">Skip to content</a>{sidebar}<main id=\"main\" tabindex=\"-1\"><header class=\"page-header\"><div class=\"entry-brand\">{MARK}Linchpin</div><h1>{title}</h1></header><div class=\"content\">{content}<p id=\"status\" role=\"status\" aria-live=\"polite\"></p><noscript>JavaScript is required for protected sign-in requests and passkeys.</noscript></div></main></body></html>")).into_response()
}

fn escape(value: &str) -> String {
    value.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

/// A plain native form. `extra` is trusted markup written here (data attributes
/// for the script), never user input.
fn form_with(action: &str, csrf: &str, fields: &str, label: &str, extra: &str) -> String {
    format!("<form method=\"post\" action=\"{action}\" data-csrf=\"{}\"{extra}>{fields}<button type=\"submit\">{label}</button></form>", escape(csrf))
}

fn date(at: i64) -> String {
    chrono::DateTime::from_timestamp(at, 0).map(|time| time.format("%Y-%m-%d").to_string()).unwrap_or_else(|| at.to_string())
}

/// The staff app path a `/login?next=` asks to return to. Only same-origin `/app/` paths of
/// plain characters pass, so the value can never leave the origin or break out of markup.
fn staff_next(query: Option<&str>) -> Option<String> {
    let next = url::form_urlencoded::parse(query?.as_bytes()).find(|(key, _)| key == "next")?.1;
    let ok = next.starts_with("/app/")
        && next.len() <= 256
        && !next.contains("//")
        && !next.contains("..")
        && next.bytes().all(|b| b.is_ascii_alphanumeric() || b"/-_.".contains(&b));
    ok.then(|| next.into_owned())
}

/// Sign-in for the staff app: a live session goes straight to `next`; otherwise the sign-in
/// forms return to this same URL, which then redirects.
async fn staff_login(browser: &Browser, headers: &HeaderMap, next: &str) -> Response {
    if let Some(token) = cookie(headers, SESSION) {
        match browser.store(move |s| s.authorize_session(&token)).await {
            Ok(Some(_)) => return (StatusCode::SEE_OTHER, [(header::LOCATION, next.to_owned())]).into_response(),
            Ok(None) => {}
            Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
        }
    }
    let back: String = url::form_urlencoded::Serializer::new(String::new()).append_pair("next", next).finish();
    page(browser, headers, Some(&format!("/login?{back}")), "").await
}

/// The notice after sign-out lands on `/login?signed_out=1`; any other query shows nothing.
fn signed_out_notice(query: Option<&str>) -> &'static str {
    let signed_out = query.is_some_and(|query| url::form_urlencoded::parse(query.as_bytes()).any(|(key, value)| key == "signed_out" && value == "1"));
    if signed_out { "<p role=\"status\">You're signed out.</p>" } else { "" }
}

/// The sign-in page. `continuation` is a same-origin path built only from validated native
/// parameters or a validated staff app path; every sign-in form returns there afterwards.
async fn page(browser: &Browser, headers: &HeaderMap, continuation: Option<&str>, notice: &str) -> Response {
    let back = continuation.map(|path| format!(" data-redirect=\"{}\"", escape(path))).unwrap_or_default();
    let back = back.as_str();
    let restart = continuation.map(|path| format!("{path}&restart=1")).unwrap_or_else(|| "/login?restart=1".to_owned());
    if let Some(token) = cookie(headers, SESSION) {
        match browser.store(move |s| s.authorize_session(&token)).await {
            Ok(Some(session)) => {
                let notices = account_notices(browser, &session).await;
                let devices = device_list(browser, &session.user_id, &session.csrf_token, "/").await;
                let sign_out = form_with("/sign-out", &session.csrf_token, "", "Sign out", " data-redirect=\"/login?signed_out=1\"");
                return signed_in_document(
                    "Signed in",
                    &format!(
                        "<p>Welcome, {}.</p><p><a href=\"/app/\">Back to Linchpin</a></p>{notices}{devices}<div class=\"account-sign-out\">{sign_out}</div>",
                        escape(&session.display_name),
                    ),
                    "/",
                );
            }
            Ok(None) => {}
            Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
        }
    }
    if !browser.email_off
        && let Some(binding) = cookie(headers, PREAUTH)
        && let Some((id, csrf)) = binding.split_once('.')
        && id.len() == 32
        && csrf.len() == 64
        && id.bytes().chain(csrf.bytes()).all(|b| b.is_ascii_hexdigit())
        && headers.get("x-restart").is_none()
    {
        let verify = form_with(
            "/login/verify",
            csrf,
            "<label for=\"code\">Sign-in code</label>\
             <input id=\"code\" name=\"code\" inputmode=\"numeric\" autocomplete=\"one-time-code\" minlength=\"8\" maxlength=\"8\" required>\
             <label for=\"recovery\">Recovery code (optional)</label>\
             <input id=\"recovery\" name=\"recovery\" autocomplete=\"off\" maxlength=\"128\">",
            "Sign in",
            back,
        );
        let resend = form_with("/login/resend", csrf, "", "Resend code", " class=\"secondary\"");
        let content = format!(
            "<p>{GENERIC}</p>{verify}<div class=\"button-row\">{resend}<a class=\"secondary\" href=\"{}\">Start again</a></div>",
            escape(&restart),
        );
        return document("Enter sign-in code", &content);
    }
    let Ok(nonce) = ids::random_token() else { return StatusCode::SERVICE_UNAVAILABLE.into_response() };
    let copied = nonce.clone();
    let Ok(proof) = browser.store(move |s| s.mint_preauth_proof(&copied)).await else { return StatusCode::SERVICE_UNAVAILABLE.into_response() };
    let passkey = form_with("/passkeys/login/start", &proof, "", "Sign in with passkey", &format!(" data-passkey=\"login\"{back}"));
    if browser.email_off {
        let mut response =
            document("Staff sign-in", &format!("{notice}{passkey}<p>{EMAIL_OFF} If you do not have a passkey, ask your administrator.</p>"));
        set_cookie(&mut response, PREAUTH, &nonce, 1800);
        return response;
    }
    let email = form_with(
        "/login",
        &proof,
        "<label for=\"email\">Email address</label><input id=\"email\" name=\"email\" type=\"email\" autocomplete=\"username\" maxlength=\"254\" required>",
        "Send code",
        &format!(" class=\"secondary\"{back}"),
    );
    let mut response = document("Staff sign-in", &format!("{notice}{passkey}<p>Or sign in with an email code sent to your address.</p>{email}"));
    set_cookie(&mut response, PREAUTH, &nonce, 1800);
    response
}

/// What the signed-in member must know about mail: it is off, or their address
/// was never confirmed by an emailed code.
async fn account_notices(browser: &Browser, session: &crate::store::challenge::AuthorizedSession) -> String {
    let user = session.user_id.clone();
    let mut notices = String::new();
    if browser.email_off && session.is_admin {
        notices.push_str(
            "<p><strong>Email is off on this server.</strong> New staff cannot sign in, and sign-in notices are not sent. \
             Your passkey is the only way into your account. Ask the server operator to set up email.</p>",
        );
    }
    // An unreadable answer shows nothing rather than a false claim.
    if let Ok(false) = browser.store(move |s| s.email_confirmed(&user)).await {
        notices.push_str("<p>Your email address is not confirmed. Sign in once with an email code to confirm it.</p>");
    }
    notices
}

/// The first administrator's page. The token is in the URL fragment, which the
/// browser never sends; the script reads it, clears it from the address bar and
/// posts it only when the button is used. The page is the same for every
/// visitor and says nothing about whether a link exists.
async fn bootstrap_page(browser: &Browser) -> Response {
    let Ok(nonce) = ids::random_token() else { return StatusCode::SERVICE_UNAVAILABLE.into_response() };
    let copied = nonce.clone();
    let Ok(proof) = browser.store(move |s| s.mint_preauth_proof(&copied)).await else { return StatusCode::SERVICE_UNAVAILABLE.into_response() };
    let warning = if browser.email_off {
        "<p><strong>Email is off on this server.</strong> Until it is set up, this passkey is the only way into your account, and new staff cannot sign in.</p>"
    } else {
        ""
    };
    // Settings is the first administrator's landing page.
    let form = form_with("/bootstrap/start", &proof, "", "Create passkey and sign in", " data-passkey=\"bootstrap\" data-redirect=\"/app/admin\"");
    let mut response = document(
        "Set up the first administrator",
        &format!(
            "<p>Create a passkey to sign in as the first administrator. This link works once and expires 15 minutes after it was made.</p>{warning}{form}"
        ),
    );
    set_cookie(&mut response, PREAUTH, &nonce, 1800);
    response
}

fn bootstrap_refused(error: &AuthError) -> Response {
    match error {
        AuthError::ChallengeRejected | AuthError::RateLimited | AuthError::PasskeyRejected => {
            (StatusCode::BAD_REQUEST, BOOTSTRAP_REFUSED).into_response()
        }
        _ => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

async fn bootstrap_mutate(browser: &Browser, peer: SocketAddr, path: &str, headers: &HeaderMap, bytes: &[u8]) -> Response {
    if !browser.bootstrap {
        return StatusCode::NOT_FOUND.into_response();
    }
    if path == "/bootstrap/start" { bootstrap_start(browser, peer, headers, bytes).await } else { bootstrap_finish(browser, headers, bytes).await }
}

async fn bootstrap_start(browser: &Browser, peer: SocketAddr, headers: &HeaderMap, bytes: &[u8]) -> Response {
    let nonce = cookie(headers, PREAUTH).unwrap_or_default();
    let proof = single_header(headers, "x-csrf-token").unwrap_or_default().to_owned();
    let token = Zeroizing::new(field(bytes, "token").unwrap_or_default());
    let webauthn = browser.webauthn.clone();
    let started = browser
        .store(move |s| {
            s.validate_preauth_proof(&nonce, &proof)?;
            s.start_bootstrap(&webauthn, &token, peer.ip())
        })
        .await;
    match started {
        Ok(started) => ceremony_response(started, true),
        Err(error) => bootstrap_refused(&error),
    }
}

async fn bootstrap_finish(browser: &Browser, headers: &HeaderMap, bytes: &[u8]) -> Response {
    let binding = cookie(headers, PASSKEY).unwrap_or_default();
    let ceremony = binding.split_once('.').map(|(id, _)| id.to_owned()).unwrap_or_default();
    let csrf = single_header(headers, "x-csrf-token").unwrap_or_default().to_owned();
    let credential = field(bytes, "credential").unwrap_or_default();
    let webauthn = browser.webauthn.clone();
    let rp_id = browser.rp_id.clone();
    let mut response = match browser.store(move |s| s.finish_bootstrap(&webauthn, &rp_id, &ceremony, &csrf, &credential)).await {
        Ok(session) => {
            let mut response = "Passkey created. You are signed in.".into_response();
            set_cookie(&mut response, SESSION, &session.token, SESSION_COOKIE_AGE);
            set_cookie(&mut response, PREAUTH, "", 0);
            response
        }
        Err(error) => bootstrap_refused(&error),
    };
    set_cookie(&mut response, PASSKEY, "", 0);
    response
}

/// The signed-in member's own passkey management: list live passkeys, register
/// another, remove one. The store re-authorizes the session on every mutation.
async fn passkeys_page(browser: &Browser, headers: &HeaderMap) -> Response {
    let Some(token) = cookie(headers, SESSION) else {
        return (StatusCode::UNAUTHORIZED, "Sign in to manage your passkeys.").into_response();
    };
    let result = browser
        .store(move |s| {
            let Some(session) = s.authorize_session(&token)? else { return Ok(None) };
            let passkeys = s.list_passkeys_for(&session.user_id)?;
            Ok(Some((session, passkeys)))
        })
        .await;
    let (session, passkeys) = match result {
        Ok(Some(found)) => found,
        Ok(None) => return (StatusCode::UNAUTHORIZED, "Sign in to manage your passkeys.").into_response(),
        Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
    };
    let mut items = String::new();
    for passkey in &passkeys {
        let target = format!("<input type=\"hidden\" name=\"id\" value=\"{}\">", escape(&passkey.id));
        items.push_str(&format!(
            "<li>{} (registered {}){}</li>",
            escape(&passkey.rp_id),
            date(passkey.created_at),
            form_with(
                "/passkeys/remove",
                &session.csrf_token,
                &target,
                &format!("Remove passkey for {}", escape(&session.display_name)),
                " data-redirect=\"/passkeys\"",
            ),
        ));
    }
    let list = if items.is_empty() { "<p>No passkeys are registered.</p>".to_string() } else { format!("<ul>{items}</ul>") };
    let register = form_with("/passkeys/register/start", &session.csrf_token, "", "Register a passkey", " data-passkey=\"register\"");
    signed_in_document(
        "Your passkeys",
        &format!(
            "<p>Passkeys are registered for a sign-in domain. If that domain changes, you may need to register a new passkey.</p>\
             {list}{register}<p><a href=\"/\">Back</a></p>"
        ),
        "/passkeys",
    )
}

fn field(bytes: &[u8], name: &str) -> Option<String> {
    let mut fields = url::form_urlencoded::parse(bytes).filter(|(key, _)| key == name);
    let value = fields.next()?.1.into_owned();
    if fields.next().is_some() { None } else { Some(value) }
}

/// Membership, recovery and policy mutations. The outer handler already
/// required the exact origin and a CSRF header; the store re-authorizes the
/// session and compares the CSRF token inside the write transaction. Responses
/// name no member and echo no submitted value.
async fn admin_mutate(browser: &Browser, path: &str, headers: &HeaderMap, bytes: &[u8]) -> Response {
    let Some(token) = cookie(headers, SESSION) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let csrf = single_header(headers, "x-csrf-token").unwrap_or_default().to_owned();
    match path {
        "/admin/users" => {
            let email = field(bytes, "email").unwrap_or_default();
            let display_name = field(bytes, "display_name").unwrap_or_default();
            let roles: Vec<_> = url::form_urlencoded::parse(bytes).filter(|(name, _)| name == "is_admin").map(|(_, value)| value).collect();
            let is_admin = match roles.as_slice() {
                [] => false,
                [value] if value.as_ref() == "0" => false,
                [value] if value.as_ref() == "1" => true,
                _ => return (StatusCode::BAD_REQUEST, "Choose a valid staff role.").into_response(),
            };
            match browser.store(move |s| s.create_user(ActorProof::Browser { token: &token, csrf: &csrf }, &email, &display_name, is_admin)).await {
                Ok(_) => "Member created.".into_response(),
                Err(AuthError::NotAuthorized) => StatusCode::FORBIDDEN.into_response(),
                Err(AuthError::EmailInUse) => (StatusCode::CONFLICT, "That email address is already in use.").into_response(),
                Err(AuthError::StaffLimitReached) => {
                    (StatusCode::CONFLICT, "The firm has reached the limit of ten active staff. Disable a staff member before adding another.")
                        .into_response()
                }
                Err(AuthError::InvalidEmail) => (StatusCode::BAD_REQUEST, "Enter a valid email address.").into_response(),
                Err(AuthError::InvalidDisplayName) => (StatusCode::BAD_REQUEST, "Enter a valid display name.").into_response(),
                Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
            }
        }
        "/admin/users/disable" | "/admin/users/enable" => {
            let active = path.ends_with("/enable");
            let Some(target) = field(bytes, "user") else {
                return StatusCode::BAD_REQUEST.into_response();
            };
            match browser.store(move |s| s.set_user_active(ActorProof::Browser { token: &token, csrf: &csrf }, &target, active)).await {
                Ok(()) => if active { "Member re-enabled." } else { "Member disabled." }.into_response(),
                Err(AuthError::NotAuthorized) => StatusCode::FORBIDDEN.into_response(),
                Err(AuthError::UserNotFound) => StatusCode::NOT_FOUND.into_response(),
                Err(AuthError::LastActiveAdmin) => (StatusCode::CONFLICT, "The last active administrator cannot be disabled.").into_response(),
                Err(AuthError::StaffLimitReached) => {
                    (StatusCode::CONFLICT, "The firm has reached the limit of ten active staff. Disable a staff member before re-enabling another.")
                        .into_response()
                }
                Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
            }
        }
        "/admin/recovery" => {
            let Some(target) = field(bytes, "user") else {
                return StatusCode::BAD_REQUEST.into_response();
            };
            match browser.store(move |s| s.grant_recovery(ActorProof::Browser { token: &token, csrf: &csrf }, &target)).await {
                // The raw authorization is shown once, in this response only;
                // the page keeps the live status region visible rather than
                // redirecting.
                Ok(grant) => format!("Recovery code: {grant}\nValid for 15 minutes, single use. Give it to the member directly.").into_response(),
                Err(AuthError::NotAuthorized) => StatusCode::FORBIDDEN.into_response(),
                Err(AuthError::UserNotFound) => StatusCode::NOT_FOUND.into_response(),
                Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
            }
        }
        "/admin/policy" => {
            let enabled = match field(bytes, "enabled").as_deref() {
                Some("1") => true,
                Some("0") => false,
                _ => return StatusCode::BAD_REQUEST.into_response(),
            };
            let rp_id = browser.rp_id.clone();
            match browser.store(move |s| s.set_strict_new_device(ActorProof::Browser { token: &token, csrf: &csrf }, enabled, &rp_id)).await {
                Ok(()) => if enabled { "Strict new-device policy enabled." } else { "Strict new-device policy disabled." }.into_response(),
                Err(AuthError::NotAuthorized) => StatusCode::FORBIDDEN.into_response(),
                Err(AuthError::RecoveryNotReady) => {
                    (StatusCode::CONFLICT, "Another active administrator with independent recovery access is required before enabling.")
                        .into_response()
                }
                Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
            }
        }
        "/admin/links/grant" | "/admin/links/revoke" => {
            let (Some(caller), Some(owner)) = (field(bytes, "caller"), field(bytes, "owner")) else {
                return StatusCode::BAD_REQUEST.into_response();
            };
            // This form route manages Sign links only; Draft links use the
            // service-proof JSON route. Accept no product value, or exactly
            // one "sign"; anything else (incl. "draft" or a repeat) is 400.
            let products: Vec<String> = url::form_urlencoded::parse(bytes).filter(|(k, _)| k == "product").map(|(_, v)| v.into_owned()).collect();
            if !(products.is_empty() || products == ["sign"]) {
                return StatusCode::BAD_REQUEST.into_response();
            }
            let grant = path.ends_with("/grant");
            let result = if grant {
                browser.store(move |s| s.grant_member_link(ActorProof::Browser { token: &token, csrf: &csrf }, &caller, &owner)).await
            } else {
                browser.store(move |s| s.revoke_member_link(ActorProof::Browser { token: &token, csrf: &csrf }, &caller, &owner)).await
            };
            match result {
                Ok(()) => {
                    if grant {
                        "Access link granted.".into_response()
                    } else {
                        "Access link revoked.".into_response()
                    }
                }
                Err(AuthError::NotAuthorized) => StatusCode::FORBIDDEN.into_response(),
                Err(AuthError::UserNotFound) => StatusCode::NOT_FOUND.into_response(),
                Err(AuthError::SelfLink) => (StatusCode::BAD_REQUEST, "A member cannot be linked to themselves.").into_response(),
                Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
            }
        }
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Bundles a started ceremony for the browser. Options stay a JSON object, not
/// a string; sign-in also sets the browser-bound cookie and the CSRF header the
/// finish call must present.
fn ceremony_response(started: StartedCeremony, login: bool) -> Response {
    let StartedCeremony { ceremony_id, csrf_token, options } = started;
    let Ok(options) = serde_json::from_str::<serde_json::Value>(&options) else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let body = serde_json::json!({ "ceremony": ceremony_id, "options": options }).to_string();
    let mut response = ([(header::CONTENT_TYPE, "application/json")], body).into_response();
    if login {
        let Some(csrf) = csrf_token else { return StatusCode::SERVICE_UNAVAILABLE.into_response() };
        set_cookie(&mut response, PASSKEY, &format!("{ceremony_id}.{csrf}"), PASSKEY_COOKIE_AGE);
        if let Ok(value) = HeaderValue::from_str(&csrf) {
            response.headers_mut().insert("x-csrf-token", value);
        }
    }
    response
}

async fn passkey_login_start(browser: &Browser, peer: SocketAddr, headers: &HeaderMap) -> Response {
    let Some(nonce) = cookie(headers, PREAUTH) else { return StatusCode::FORBIDDEN.into_response() };
    let proof = single_header(headers, "x-csrf-token").unwrap_or_default().to_owned();
    let webauthn = browser.webauthn.clone();
    // The pre-auth proof is checked before any ceremony state is created; the
    // store then draws down the shared socket-peer/subnet issuance budgets.
    match browser
        .store(move |s| {
            s.validate_preauth_proof(&nonce, &proof)?;
            s.start_passkey_login(&webauthn, peer.ip())
        })
        .await
    {
        Ok(started) => ceremony_response(started, true),
        Err(AuthError::ChallengeRejected) => StatusCode::FORBIDDEN.into_response(),
        Err(AuthError::RateLimited) => (StatusCode::TOO_MANY_REQUESTS, "Too many attempts. Try again later.").into_response(),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

async fn passkey_login_finish(browser: &Browser, headers: &HeaderMap, bytes: &[u8]) -> Response {
    let Some(binding) = cookie(headers, PASSKEY) else { return StatusCode::FORBIDDEN.into_response() };
    let Some((ceremony, cookie_csrf)) = binding.split_once('.') else { return StatusCode::FORBIDDEN.into_response() };
    let csrf = single_header(headers, "x-csrf-token").unwrap_or_default().to_owned();
    // The ceremony id and CSRF both came from the server-held cookie; the
    // header must prove the same browser still holds the value.
    if csrf != cookie_csrf {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(credential) = field(bytes, "credential") else { return StatusCode::BAD_REQUEST.into_response() };
    let ceremony = ceremony.to_owned();
    let webauthn = browser.webauthn.clone();
    let rp_id = browser.rp_id.clone();
    let result = browser.store(move |s| s.finish_passkey_login(&webauthn, &rp_id, &ceremony, &csrf, &credential)).await;
    let mut response = match result {
        Ok(session) => {
            let mut response = "Signed in with a passkey.".into_response();
            set_cookie(&mut response, SESSION, &session.token, SESSION_COOKIE_AGE);
            set_cookie(&mut response, PREAUTH, "", 0);
            response
        }
        Err(AuthError::PasskeyRejected) => (StatusCode::BAD_REQUEST, "Passkey sign-in failed. Try again.").into_response(),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    };
    set_cookie(&mut response, PASSKEY, "", 0);
    response
}

async fn passkey_register_start(browser: &Browser, headers: &HeaderMap) -> Response {
    let Some(token) = cookie(headers, SESSION) else { return StatusCode::FORBIDDEN.into_response() };
    let csrf = single_header(headers, "x-csrf-token").unwrap_or_default().to_owned();
    let webauthn = browser.webauthn.clone();
    match browser.store(move |s| s.start_passkey_registration(&webauthn, &token, &csrf)).await {
        Ok(started) => ceremony_response(started, false),
        Err(AuthError::NotAuthorized) => StatusCode::FORBIDDEN.into_response(),
        Err(AuthError::PasskeyRejected) => (StatusCode::BAD_REQUEST, "Passkey registration could not start. Try again.").into_response(),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

async fn passkey_register_finish(browser: &Browser, headers: &HeaderMap, bytes: &[u8]) -> Response {
    let Some(token) = cookie(headers, SESSION) else { return StatusCode::FORBIDDEN.into_response() };
    let csrf = single_header(headers, "x-csrf-token").unwrap_or_default().to_owned();
    let (Some(ceremony), Some(credential)) = (field(bytes, "ceremony"), field(bytes, "credential")) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let webauthn = browser.webauthn.clone();
    let rp_id = browser.rp_id.clone();
    match browser.store(move |s| s.finish_passkey_registration(&webauthn, &rp_id, &token, &csrf, &ceremony, &credential)).await {
        Ok(()) => "Passkey registered.".into_response(),
        Err(AuthError::NotAuthorized) => StatusCode::FORBIDDEN.into_response(),
        Err(AuthError::PasskeyRejected) => (StatusCode::BAD_REQUEST, "Passkey registration failed. Try again.").into_response(),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

async fn passkey_remove(browser: &Browser, headers: &HeaderMap, bytes: &[u8]) -> Response {
    let Some(token) = cookie(headers, SESSION) else { return StatusCode::FORBIDDEN.into_response() };
    let csrf = single_header(headers, "x-csrf-token").unwrap_or_default().to_owned();
    let Some(id) = field(bytes, "id") else { return StatusCode::BAD_REQUEST.into_response() };
    match browser.store(move |s| s.remove_passkey(ActorProof::Browser { token: &token, csrf: &csrf }, &id)).await {
        Ok(()) => "Passkey removed.".into_response(),
        Err(AuthError::NotAuthorized) => StatusCode::FORBIDDEN.into_response(),
        Err(AuthError::PasskeyNotFound) => StatusCode::NOT_FOUND.into_response(),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

async fn mutate(browser: &Browser, peer: SocketAddr, path: &str, headers: &HeaderMap, bytes: &[u8]) -> Response {
    let csrf = single_header(headers, "x-csrf-token").unwrap_or_default().to_owned();
    if csrf.len() > 128 {
        return StatusCode::FORBIDDEN.into_response();
    }
    if path == "/passkeys/login/start" {
        return passkey_login_start(browser, peer, headers).await;
    }
    if path == "/passkeys/login/finish" {
        return passkey_login_finish(browser, headers, bytes).await;
    }
    if path.starts_with("/bootstrap/") {
        return bootstrap_mutate(browser, peer, path, headers, bytes).await;
    }
    if path.starts_with("/admin/") {
        return admin_mutate(browser, path, headers, bytes).await;
    }
    if path == "/sign-out" {
        let Some(token) = cookie(headers, SESSION) else { return StatusCode::FORBIDDEN.into_response() };
        return match browser.store(move |s| s.sign_out(&token, &csrf)).await {
            Ok(()) => {
                let mut response = "Signed out.".into_response();
                set_cookie(&mut response, SESSION, "", 0);
                response
            }
            Err(_) => StatusCode::FORBIDDEN.into_response(),
        };
    }
    if path == "/passkeys/register/start" {
        return passkey_register_start(browser, headers).await;
    }
    if path == "/passkeys/register/finish" {
        return passkey_register_finish(browser, headers, bytes).await;
    }
    if path == "/passkeys/remove" {
        return passkey_remove(browser, headers, bytes).await;
    }
    if path == "/native/authorize" {
        return native_authorize(browser, headers, bytes).await;
    }
    if path == "/devices/revoke" {
        let Some(token) = cookie(headers, SESSION) else { return StatusCode::FORBIDDEN.into_response() };
        let Some(id) = field(bytes, "id") else { return StatusCode::BAD_REQUEST.into_response() };
        return match browser.store(move |s| s.revoke_device(&token, &csrf, &id)).await {
            Ok(()) => "Device signed out.".into_response(),
            Err(AuthError::NotAuthorized) => StatusCode::FORBIDDEN.into_response(),
            Err(AuthError::DeviceNotFound) => StatusCode::NOT_FOUND.into_response(),
            Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
        };
    }
    let Some(binding) = cookie(headers, PREAUTH) else { return StatusCode::FORBIDDEN.into_response() };
    if path == "/login" {
        let Ok(permit) = browser.admission().await else { return StatusCode::SERVICE_UNAVAILABLE.into_response() };
        let email = field(bytes, "email").unwrap_or_default();
        let result = browser
            .store(move |s| {
                s.validate_preauth_proof(&binding, &csrf)?;
                Ok(s.start_login(&email, peer.ip()).map(|started| (email, started)))
            })
            .await;
        let (id, csrf) = match result {
            Ok(Ok((email, started))) => {
                browser.deliver(permit, email, started.code);
                (started.transaction_id, started.csrf_token)
            }
            Ok(Err(_)) => {
                let (Ok(id), Ok(csrf)) = (ids::random_id(), ids::random_token()) else { return StatusCode::SERVICE_UNAVAILABLE.into_response() };
                (id, csrf)
            }
            Err(_) => return StatusCode::FORBIDDEN.into_response(),
        };
        // Credentials stay in the HttpOnly binding cookie. The identical body
        // contains no membership, limiter, or delivery outcome.
        let mut response = GENERIC.into_response();
        set_cookie(&mut response, PREAUTH, &format!("{id}.{csrf}"), 1800);
        response.headers_mut().insert("x-csrf-token", HeaderValue::from_str(&csrf).unwrap_or(HeaderValue::from_static("")));
        return response;
    }
    let Some((id, _)) = binding.split_once('.') else { return StatusCode::FORBIDDEN.into_response() };
    let id = id.to_owned();
    if path == "/login/resend" {
        let Ok(permit) = browser.admission().await else { return StatusCode::SERVICE_UNAVAILABLE.into_response() };
        let result = browser
            .store(move |s| {
                let email = s.challenge_recipient(&id, &csrf)?;
                let code = s.resend_code(&id, &csrf, peer.ip())?;
                Ok((email, code))
            })
            .await;
        if let Ok((email, code)) = result {
            browser.deliver(permit, email, code);
        }
        return GENERIC.into_response();
    }
    let code = Zeroizing::new(field(bytes, "code").unwrap_or_default());
    // A blank optional field means no recovery authorization was presented.
    let recovery = field(bytes, "recovery").filter(|value| !value.is_empty()).map(Zeroizing::new);
    match browser
        .store(move |s| {
            let recovery = recovery.as_ref().map(|value| value.as_str());
            s.verify_code_with_recovery(&id, &csrf, &code, recovery)
        })
        .await
    {
        Ok(session) => {
            let mut response = "Signed in.".into_response();
            set_cookie(&mut response, SESSION, &session.token, SESSION_COOKIE_AGE);
            set_cookie(&mut response, PREAUTH, "", 0);
            set_cookie(&mut response, PASSKEY, "", 0);
            response
        }
        // Policy-specific outcomes are only reachable after the code proved
        // inbox control (store order), never before it.
        Err(AuthError::PasskeyRequired) => (
            StatusCode::FORBIDDEN,
            "This account requires a passkey for a new device. Sign in with a passkey, or ask an administrator for a recovery code.",
        )
            .into_response(),
        Err(AuthError::RecoveryRequired) => {
            (StatusCode::FORBIDDEN, "That recovery code was not valid. Ask an administrator for a new one, then start sign-in again.").into_response()
        }
        Err(_) => (StatusCode::BAD_REQUEST, "Sign-in failed. Check the latest code or start again.").into_response(),
    }
}

/// The signed-in member's own desktop devices, for the account page.
async fn device_list(browser: &Browser, user_id: &str, csrf: &str, redirect: &str) -> String {
    let owner = user_id.to_owned();
    let Ok(devices) = browser.store(move |s| s.list_devices_for(&owner)).await else {
        return "<p>Devices are unavailable right now.</p>".to_string();
    };
    if devices.is_empty() {
        return "<h2 id=\"signed-in-devices\">Signed-in devices</h2><p>No desktop devices are signed in.</p>".to_string();
    }
    let rows: String = devices
        .iter()
        .map(|device| {
            let id = format!("<input type=\"hidden\" name=\"id\" value=\"{}\">", escape(&device.id));
            format!(
                "<tr><td data-label=\"Device\">{}</td><td data-label=\"Signed in\">{}</td><td data-label=\"Action\">{}</td></tr>",
                escape(&device.name),
                date(device.created_at),
                form_with("/devices/revoke", csrf, &id, "Sign out this device", &format!(" data-redirect=\"{redirect}\"")),
            )
        })
        .collect();
    format!(
        "<h2 id=\"signed-in-devices\">Signed-in devices</h2><div class=\"table-scroll\"><table aria-labelledby=\"signed-in-devices\"><thead><tr><th scope=\"col\">Device</th><th scope=\"col\">Signed in</th><th scope=\"col\">Action</th></tr></thead><tbody>{rows}</tbody></table></div>"
    )
}

/// The three validated parameters of a desktop authorization request.
struct NativeParams {
    redirect_uri: String,
    state: String,
    code_challenge: String,
}

/// Parses exactly one of each known parameter and nothing else.
fn native_params(raw: &[u8]) -> Option<NativeParams> {
    let (mut redirect_uri, mut state, mut code_challenge) = (None, None, None);
    for (key, value) in url::form_urlencoded::parse(raw) {
        let slot = match key.as_ref() {
            "redirect_uri" => &mut redirect_uri,
            "state" => &mut state,
            "code_challenge" => &mut code_challenge,
            _ => return None,
        };
        if slot.replace(value.into_owned()).is_some() {
            return None;
        }
    }
    let params = NativeParams { redirect_uri: redirect_uri?, state: state?, code_challenge: code_challenge? };
    native::valid_authorize_request(&params.redirect_uri, &params.state, &params.code_challenge).then_some(params)
}

/// GET/HEAD: never issues a code. Signed out, it renders the ordinary sign-in
/// forms with this request as their continuation; signed in, an explicit
/// approval form whose protected POST issues the code.
async fn native_authorize_page(browser: &Browser, headers: &HeaderMap, query: &str) -> Response {
    let mut restart_seen = false;
    let mut pairs = Vec::new();
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        if key == "restart" {
            if restart_seen || value != "1" {
                return StatusCode::BAD_REQUEST.into_response();
            }
            restart_seen = true;
        } else {
            pairs.push((key, value));
        }
    }
    let query = url::form_urlencoded::Serializer::new(String::new()).extend_pairs(pairs).finish();
    let Some(params) = native_params(query.as_bytes()) else {
        return (StatusCode::BAD_REQUEST, "This desktop sign-in request is not valid. Start again from the app.").into_response();
    };
    let session = match cookie(headers, SESSION) {
        Some(token) => match browser.store(move |s| s.authorize_session(&token)).await {
            Ok(found) => found,
            Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
        },
        None => None,
    };
    let Some(session) = session else {
        // Validated values contain only URL-safe characters, so the query can
        // be re-serialized verbatim as a same-origin path.
        let continuation: String = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("redirect_uri", &params.redirect_uri)
            .append_pair("state", &params.state)
            .append_pair("code_challenge", &params.code_challenge)
            .finish();
        return page(browser, headers, Some(&format!("/native/authorize?{continuation}")), "").await;
    };
    let fields = format!(
        "<input type=\"hidden\" name=\"redirect_uri\" value=\"{}\"><input type=\"hidden\" name=\"state\" value=\"{}\">\
         <input type=\"hidden\" name=\"code_challenge\" value=\"{}\">",
        escape(&params.redirect_uri),
        escape(&params.state),
        escape(&params.code_challenge),
    );
    document(
        "Sign in a desktop app",
        &format!(
            "<p>Signed in as {}. A desktop app on this computer asked to sign in to your account. \
             Continue only if you just started sign-in from the app.</p>{}<p><a href=\"/\">Cancel</a></p>",
            escape(&session.display_name),
            form_with("/native/authorize", &session.csrf_token, &fields, "Allow desktop sign-in", " data-native=\"1\""),
        ),
    )
}

/// Protected POST: the outer handler required the exact Origin and a CSRF
/// header; the store re-authorizes the session and CSRF in the issuing
/// transaction. The body is the loopback URL the script navigates to; the
/// browser never fetch-follows a cross-origin redirect.
async fn native_authorize(browser: &Browser, headers: &HeaderMap, bytes: &[u8]) -> Response {
    let Some(token) = cookie(headers, SESSION) else { return StatusCode::FORBIDDEN.into_response() };
    let csrf = single_header(headers, "x-csrf-token").unwrap_or_default().to_owned();
    let Some(params) = native_params(bytes) else { return StatusCode::BAD_REQUEST.into_response() };
    let NativeParams { redirect_uri, state, code_challenge } = params;
    let (uri, bound_state) = (redirect_uri.clone(), state.clone());
    match browser.store(move |s| s.native_authorize(&token, &csrf, &uri, &state, &code_challenge)).await {
        Ok(code) => {
            let code = Zeroizing::new(code);
            let target = format!("{redirect_uri}?code={}&state={bound_state}", code.as_str());
            ([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], target).into_response()
        }
        Err(AuthError::NotAuthorized) => StatusCode::FORBIDDEN.into_response(),
        Err(AuthError::InvalidRequest) => StatusCode::BAD_REQUEST.into_response(),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

const NATIVE_BODY_LIMIT: usize = 4096;
const ADMISSION_BODY_LIMIT: usize = 4096;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ExchangeRequest {
    code: String,
    state: String,
    redirect_uri: String,
    code_verifier: String,
    device_name: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RefreshRequest {
    refresh_token: String,
}

/// Fixed JSON error bodies; the client keys on `error` only.
fn native_error(error: &AuthError) -> Response {
    let (status, code) = match error {
        AuthError::InvalidRequest => (StatusCode::BAD_REQUEST, "invalid_request"),
        AuthError::ChallengeRejected => (StatusCode::UNAUTHORIZED, "rejected"),
        AuthError::AccountDisabled => (StatusCode::FORBIDDEN, "account_disabled"),
        AuthError::AdminRequired => (StatusCode::FORBIDDEN, "admin_required"),
        AuthError::DeviceRevoked => (StatusCode::UNAUTHORIZED, "device_revoked"),
        AuthError::Expired => (StatusCode::UNAUTHORIZED, "expired"),
        AuthError::RateLimited => (StatusCode::TOO_MANY_REQUESTS, "rate_limited"),
        _ => (StatusCode::SERVICE_UNAVAILABLE, "unavailable"),
    };
    (status, [(header::CONTENT_TYPE, "application/json")], serde_json::json!({ "error": code }).to_string()).into_response()
}

fn token_reply(pair: &native::DeviceTokens) -> Response {
    let body = serde_json::json!({
        "device_id": pair.device_id,
        "access_token": pair.access_token,
        "refresh_token": pair.refresh_token,
        "access_expires_at": pair.access_expires_at,
    });
    ([(header::CONTENT_TYPE, "application/json")], body.to_string()).into_response()
}

async fn native_json(browser: &Browser, path: &str, headers: &HeaderMap, body: Body) -> Response {
    if single_header(headers, "content-type") != Some("application/json") {
        return native_error(&AuthError::InvalidRequest);
    }
    let bytes = match tokio::time::timeout(Duration::from_secs(5), to_bytes(body, NATIVE_BODY_LIMIT)).await {
        Ok(Ok(bytes)) => Zeroizing::new(bytes.to_vec()),
        _ => return native_error(&AuthError::InvalidRequest),
    };
    let result = if path == "/native/exchange" {
        let Ok(request) = serde_json::from_slice::<ExchangeRequest>(&bytes) else { return native_error(&AuthError::InvalidRequest) };
        browser
            .store(move |s| {
                s.native_exchange(&request.code, &request.state, &request.redirect_uri, &request.code_verifier, &request.device_name).map(Some)
            })
            .await
    } else {
        let Ok(request) = serde_json::from_slice::<RefreshRequest>(&bytes) else { return native_error(&AuthError::InvalidRequest) };
        let token = Zeroizing::new(request.refresh_token);
        if path == "/native/refresh" {
            browser.store(move |s| s.native_refresh(&token).map(Some)).await
        } else {
            browser.store(move |s| s.native_revoke(&token).map(|()| None)).await
        }
    };
    match result {
        Ok(Some(pair)) => token_reply(&pair),
        Ok(None) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => native_error(&error),
    }
}

async fn native_session(browser: &Browser, headers: &HeaderMap) -> Response {
    let Some(token) = single_header(headers, "authorization").and_then(|value| value.strip_prefix("Bearer ")).map(str::to_owned) else {
        return native_error(&AuthError::ChallengeRejected);
    };
    let token = Zeroizing::new(token);
    match browser.store(move |s| s.native_session(&token)).await {
        Ok(principal) => {
            let body = serde_json::json!({ "user_id": principal.user_id, "display_name": principal.display_name, "device_id": principal.device_id });
            ([(header::CONTENT_TYPE, "application/json")], body.to_string()).into_response()
        }
        Err(error) => native_error(&error),
    }
}

async fn native_staff_directory(browser: &Browser, headers: &HeaderMap, query: Option<&str>) -> Response {
    let Some(token) = bearer(headers) else { return native_error(&AuthError::ChallengeRejected) };
    let after = url::form_urlencoded::parse(query.unwrap_or_default().as_bytes())
        .find(|(key, _)| key == "after")
        .map_or_else(String::new, |(_, value)| value.into_owned());
    match browser.store(move |store| store.native_staff_directory(&token, &after)).await {
        Ok((users, next)) => {
            let entries: Vec<_> = users
                .into_iter()
                .map(|(user_id, display_name, email)| serde_json::json!({"user_id": user_id, "display_name": display_name, "email": email}))
                .collect();
            json_reply(StatusCode::OK, serde_json::json!({"users": entries, "next_after": next}).to_string())
        }
        Err(AuthError::NotAuthorized) => json_reply(StatusCode::FORBIDDEN, serde_json::json!({"error":"not_permitted"}).to_string()),
        Err(error) => native_error(&error),
    }
}

fn bearer(headers: &HeaderMap) -> Option<Zeroizing<String>> {
    single_header(headers, "authorization").and_then(|value| value.strip_prefix("Bearer ")).map(|t| Zeroizing::new(t.to_owned()))
}

fn json_reply(status: StatusCode, body: String) -> Response {
    (status, [(header::CONTENT_TYPE, "application/json")], body).into_response()
}

/// Reads a bounded JSON body from a native-style caller.
async fn json_body(headers: &HeaderMap, body: Body, limit: usize) -> Option<Zeroizing<Vec<u8>>> {
    if single_header(headers, "content-type") != Some("application/json") {
        return None;
    }
    match tokio::time::timeout(Duration::from_secs(5), to_bytes(body, limit)).await {
        Ok(Ok(bytes)) => Some(Zeroizing::new(bytes.to_vec())),
        _ => None,
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DelegateRequest {
    audience: String,
}

/// `POST /native/delegate`: a delegated credential for one audience, issued to
/// the device that holds a live native access token.
async fn native_delegate(browser: &Browser, headers: &HeaderMap, body: Body) -> Response {
    if !browser.admission {
        return native_error(&AuthError::AdmissionUnavailable);
    }
    let Some(token) = bearer(headers) else { return native_error(&AuthError::ChallengeRejected) };
    let Some(bytes) = json_body(headers, body, NATIVE_BODY_LIMIT).await else { return native_error(&AuthError::InvalidRequest) };
    let Ok(request) = serde_json::from_slice::<DelegateRequest>(&bytes) else { return native_error(&AuthError::InvalidRequest) };
    match browser.store(move |s| s.native_delegate(&token, &request.audience)).await {
        Ok(delegated) => {
            let reply = serde_json::json!({
                "delegated_token": delegated.token.as_str(),
                "audience": delegated.audience,
                "auth_installation_id": delegated.auth_installation_id,
                "expires_at": delegated.expires_at,
            });
            json_reply(StatusCode::OK, Zeroizing::new(reply.to_string()).to_string())
        }
        Err(error) => native_error(&error),
    }
}

/// `POST /internal/v1/draft/linked-owners`: ACTIVE owners with a live Draft
/// link to the delegated-token subject. Read-only; grants no access.
async fn draft_linked_owners(browser: &Browser, headers: &HeaderMap, body: Body) -> Response {
    if !browser.admission {
        return native_error(&AuthError::AdmissionUnavailable);
    }
    let Some(service) = bearer(headers) else { return json_reply(StatusCode::UNAUTHORIZED, r#"{"error":"rejected"}"#.into()) };
    let Some(bytes) = json_body(headers, body, ADMISSION_BODY_LIMIT).await else { return native_error(&AuthError::InvalidRequest) };
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Request {
        product_installation_id: String,
        subject_token: String,
    }
    let Ok(request) = serde_json::from_slice::<Request>(&bytes) else { return native_error(&AuthError::InvalidRequest) };
    match browser.store(move |s| s.draft_linked_owners(&service, &request.product_installation_id, &request.subject_token)).await {
        Ok(owners) => {
            let owners: Vec<_> = owners.into_iter().map(|(id, name)| serde_json::json!({ "user_id": id, "display_name": name })).collect();
            json_reply(StatusCode::OK, serde_json::json!({ "owners": owners }).to_string())
        }
        Err(AuthError::NotAuthorized) => json_reply(StatusCode::UNAUTHORIZED, r#"{"error":"rejected"}"#.into()),
        Err(error) => native_error(&error),
    }
}

/// `POST /internal/v1/admission/check`. Only a product installation's service
/// credential may call it. A binding mismatch or an unknown credential gets no
/// decision; every other failure is a non-200 the product treats as unavailable.
async fn admission_check(browser: &Browser, headers: &HeaderMap, body: Body) -> Response {
    if !browser.admission {
        return native_error(&AuthError::AdmissionUnavailable);
    }
    let Some(service) = bearer(headers) else { return json_reply(StatusCode::UNAUTHORIZED, r#"{"error":"rejected"}"#.into()) };
    let Some(bytes) = json_body(headers, body, ADMISSION_BODY_LIMIT).await else { return native_error(&AuthError::InvalidRequest) };
    let Ok(request) = serde_json::from_slice::<crate::store::admission::CheckRequest>(&bytes) else {
        return native_error(&AuthError::InvalidRequest);
    };
    match browser.store(move |s| s.admission_check(&service, &request)).await {
        Ok(crate::store::admission::CheckOutcome::Decided(decision)) => match serde_json::to_string(&decision) {
            Ok(text) if text.len() <= ADMISSION_BODY_LIMIT => json_reply(StatusCode::OK, text),
            _ => native_error(&AuthError::AdmissionUnavailable),
        },
        Ok(crate::store::admission::CheckOutcome::Forbidden) => json_reply(StatusCode::FORBIDDEN, r#"{"error":"forbidden"}"#.into()),
        Ok(crate::store::admission::CheckOutcome::Unauthenticated) => json_reply(StatusCode::UNAUTHORIZED, r#"{"error":"rejected"}"#.into()),
        Err(error) => native_error(&error),
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionDelegateRequest {
    session_token: String,
    audience: String,
}

/// `POST /internal/v1/session/delegate` (ADR 0014, #275).
/// Issues a short-lived delegated credential from a live browser session.
/// Requires the same service-credential Bearer as `/internal/v1/admission/check`.
/// The session token never reaches the browser; `linchpin-app` calls this
/// server-side and forwards only the resulting delegated token (or a 401).
async fn session_delegate_handler(browser: &Browser, headers: &HeaderMap, body: Body) -> Response {
    if !browser.admission {
        return native_error(&AuthError::AdmissionUnavailable);
    }
    // Service-credential bearer required (same gate as admission_check).
    let Some(service) = bearer(headers) else { return json_reply(StatusCode::UNAUTHORIZED, r#"{"error":"rejected"}"#.into()) };
    let Some(bytes) = json_body(headers, body, NATIVE_BODY_LIMIT).await else { return native_error(&AuthError::InvalidRequest) };
    let Ok(request) = serde_json::from_slice::<SessionDelegateRequest>(&bytes) else { return native_error(&AuthError::InvalidRequest) };
    // Verify the service credential is bound to the requested audience.
    match browser
        .store(move |s| {
            // Reject unrecognised service credentials cheaply before touching sessions.
            if !s.service_credential_bound(&service, &request.audience)? {
                return Ok(None);
            }
            let issued = s.session_delegate(&request.session_token, &request.audience)?;
            let profile =
                if request.audience == crate::store::admission::SIGN_STAFF_AUDIENCE { Some(s.sign_session_profile(&issued.user_id)?) } else { None };
            Ok(Some((issued, profile)))
        })
        .await
    {
        Ok(Some((issued, profile))) => {
            let delegated = issued.delegated;
            let mut reply = serde_json::json!({
                "delegated_token": delegated.token.as_str(),
                "audience": delegated.audience,
                "auth_installation_id": delegated.auth_installation_id,
                "expires_at": delegated.expires_at,
                "user_id": issued.user_id,
                "is_admin": issued.is_admin,
            });
            if let Some((display_name, email)) = profile {
                reply["sign_profile"] = serde_json::json!({ "display_name": display_name, "email": email });
            }
            json_reply(StatusCode::OK, Zeroizing::new(reply.to_string()).to_string())
        }
        Ok(None) => json_reply(StatusCode::UNAUTHORIZED, r#"{"error":"rejected"}"#.into()),
        Err(error) => native_error(&error),
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct AudienceRequest {
    audience: String,
}

/// `POST /internal/v1/tls/mode`. Read-only: reports this process's startup TLS
/// mode and installation ID to a caller whose service credential is bound to
/// the requested audience (the session-delegate gate). Carries no paths or keys.
async fn tls_mode_handler(browser: &Browser, headers: &HeaderMap, body: Body) -> Response {
    if !browser.admission {
        return native_error(&AuthError::AdmissionUnavailable);
    }
    let Some(service) = bearer(headers) else { return json_reply(StatusCode::UNAUTHORIZED, r#"{"error":"rejected"}"#.into()) };
    let Some(bytes) = json_body(headers, body, NATIVE_BODY_LIMIT).await else { return native_error(&AuthError::InvalidRequest) };
    let Ok(request) = serde_json::from_slice::<AudienceRequest>(&bytes) else { return native_error(&AuthError::InvalidRequest) };
    match browser
        .store(move |s| {
            if !s.service_credential_bound(&service, &request.audience)? {
                return Ok(None);
            }
            let Some(installation) = s.installation_id()? else { return Err(AuthError::AdmissionUnavailable) };
            Ok(Some(installation))
        })
        .await
    {
        Ok(Some(installation)) => {
            let tls = if browser.private_tls { "private_firm" } else { "reverse_proxy" };
            let reply = serde_json::json!({ "tls": tls, "auth_installation_id": installation });
            json_reply(StatusCode::OK, reply.to_string())
        }
        Ok(None) => json_reply(StatusCode::UNAUTHORIZED, r#"{"error":"rejected"}"#.into()),
        Err(error) => native_error(&error),
    }
}

/// `POST /internal/v1/mail/status`. Exposes only aggregate delivery outcomes
/// to a service credential bound to the requested audience.
async fn mail_status_handler(browser: &Browser, headers: &HeaderMap, body: Body) -> Response {
    if !browser.admission {
        return native_error(&AuthError::AdmissionUnavailable);
    }
    let Some(service) = bearer(headers) else { return json_reply(StatusCode::UNAUTHORIZED, r#"{"error":"rejected"}"#.into()) };
    let Some(bytes) = json_body(headers, body, NATIVE_BODY_LIMIT).await else { return native_error(&AuthError::InvalidRequest) };
    let Ok(request) = serde_json::from_slice::<AudienceRequest>(&bytes) else { return native_error(&AuthError::InvalidRequest) };
    match browser.store(move |s| s.service_credential_bound(&service, &request.audience)).await {
        Ok(true) => {
            // Past outcomes say nothing about future sends once the worker has stopped.
            let worker_running = !browser.email_off && browser.mail_healthy.load(Ordering::Acquire) && !browser.mail.is_closed();
            let outcomes = browser.mail_outcomes.lock().unwrap_or_else(|e| e.into_inner());
            let reply = serde_json::json!({
                "worker_running": worker_running,
                "failed": outcomes.failed,
                "last_failure_at": outcomes.last_failure_at,
                "last_success_at": outcomes.last_success_at,
                "last_failure_kind": outcomes.last_failure_kind,
            });
            json_reply(StatusCode::OK, reply.to_string())
        }
        Ok(false) => json_reply(StatusCode::UNAUTHORIZED, r#"{"error":"rejected"}"#.into()),
        Err(error) => native_error(&error),
    }
}

/// Request shapes of the internal member-administration endpoints. Each is a
/// bounded JSON object; unknown fields are rejected.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct MembersSession {
    session_token: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct MembersAdd {
    session_token: String,
    email: String,
    display_name: String,
    is_admin: bool,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct MembersSetActive {
    session_token: String,
    user_id: String,
    active: bool,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct MembersSetAdmin {
    session_token: String,
    user_id: String,
    is_admin: bool,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct MembersUser {
    session_token: String,
    user_id: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct MembersDevice {
    session_token: String,
    device_id: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct MembersOwner {
    session_token: String,
    owner_id: String,
    #[serde(default, deserialize_with = "supplied")]
    product: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct MembersPasskey {
    session_token: String,
    passkey_id: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct MembersPolicy {
    session_token: String,
    enabled: bool,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct MembersLink {
    session_token: String,
    caller_id: String,
    owner_id: String,
    #[serde(default, deserialize_with = "supplied")]
    product: Option<String>,
    #[serde(default, deserialize_with = "supplied")]
    acknowledged: Option<String>,
}

// An absent field defaults to None; a supplied null is not a string and is refused.
fn supplied<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    <String as serde::Deserialize>::deserialize(deserializer).map(Some)
}

/// `product` absent or "sign" keeps the Sign meaning; "draft" selects Draft links.
fn link_is_draft(product: Option<&str>) -> Result<bool, Option<AuthError>> {
    match product {
        None | Some("sign") => Ok(false),
        Some("draft") => Ok(true),
        Some(_) => Err(Some(AuthError::InvalidRequest)),
    }
}

fn members_request<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, Option<AuthError>> {
    serde_json::from_slice(bytes).map_err(|_| Some(AuthError::InvalidRequest))
}

/// Fixed JSON errors for member administration; no member data in any body.
fn members_error(error: &AuthError) -> Response {
    let (status, code) = match error {
        AuthError::NotAuthorized => (StatusCode::FORBIDDEN, "not_permitted"),
        AuthError::LastActiveAdmin => (StatusCode::CONFLICT, "last_active_admin"),
        AuthError::UserNotFound | AuthError::DeviceNotFound => (StatusCode::NOT_FOUND, "not_found"),
        AuthError::EmailInUse => (StatusCode::CONFLICT, "email_in_use"),
        AuthError::StaffLimitReached => (StatusCode::CONFLICT, "staff_limit_reached"),
        AuthError::DraftLinkLimitReached => (StatusCode::CONFLICT, "draft_link_limit_reached"),
        AuthError::PasskeyNotFound => (StatusCode::NOT_FOUND, "not_found"),
        AuthError::RecoveryNotReady => (StatusCode::CONFLICT, "recovery_not_ready"),
        _ => return native_error(error),
    };
    json_reply(status, serde_json::json!({ "error": code }).to_string())
}

/// `POST /internal/v1/members/*` (#381). `linchpin-app` calls these server-side
/// with its `linchpin:app:session` service credential and the browser's session
/// token; the store re-checks that session as an active administrator inside
/// each transaction, so the service credential alone grants nothing.
async fn members_handler(browser: &Browser, operation: &str, headers: &HeaderMap, body: Body) -> Response {
    if !browser.admission {
        return native_error(&AuthError::AdmissionUnavailable);
    }
    let Some(service) = bearer(headers) else { return json_reply(StatusCode::UNAUTHORIZED, r#"{"error":"rejected"}"#.into()) };
    let Some(bytes) = json_body(headers, body, NATIVE_BODY_LIMIT).await else { return native_error(&AuthError::InvalidRequest) };
    let members = Members { browser, service: Arc::new(service) };
    match members_operation(&members, operation, &bytes).await {
        Ok(response) => response,
        Err(None) => json_reply(StatusCode::UNAUTHORIZED, r#"{"error":"rejected"}"#.into()),
        Err(Some(error)) => members_error(&error),
    }
}

/// Runs each member operation under the same store lock as its service-credential
/// check, as `session_delegate_handler` does, so a revoked credential is never honoured.
struct Members<'a> {
    browser: &'a Browser,
    service: Arc<Zeroizing<String>>,
}

impl Members<'_> {
    /// `Err(None)`: the service credential is not bound to `linchpin:app:session`.
    async fn store<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut Store) -> Result<T, AuthError> + Send + 'static,
    ) -> Result<T, Option<AuthError>> {
        let service = self.service.clone();
        match self
            .browser
            .store(move |s| {
                if !s.service_credential_bound(&service, crate::store::admission::LINCHPIN_APP_SESSION_AUDIENCE)? {
                    return Ok(None);
                }
                operation(s).map(Some)
            })
            .await
        {
            Ok(Some(value)) => Ok(value),
            Ok(None) => Err(None),
            Err(error) => Err(Some(error)),
        }
    }
}

async fn members_operation(browser: &Members<'_>, operation: &str, bytes: &[u8]) -> Result<Response, Option<AuthError>> {
    let ok = |value: serde_json::Value| json_reply(StatusCode::OK, value.to_string());
    let no_content = || StatusCode::NO_CONTENT.into_response();
    Ok(match operation {
        "list" => {
            let r: MembersSession = members_request(bytes)?;
            let members = browser.store(move |s| s.list_members(ActorProof::Service { session_token: &r.session_token })).await?;
            let members: Vec<_> = members
                .iter()
                .map(|m| {
                    serde_json::json!({
                        "id": m.id, "email": m.email, "display_name": m.display_name,
                        "is_admin": m.is_admin, "active": m.active, "created_at": m.created_at,
                    })
                })
                .collect();
            ok(serde_json::json!({ "members": members }))
        }
        "add" => {
            let r: MembersAdd = members_request(bytes)?;
            let user = browser
                .store(move |s| s.create_user(ActorProof::Service { session_token: &r.session_token }, &r.email, &r.display_name, r.is_admin))
                .await?;
            json_reply(StatusCode::CREATED, serde_json::json!({ "id": user.id }).to_string())
        }
        "set-active" => {
            let r: MembersSetActive = members_request(bytes)?;
            browser.store(move |s| s.set_user_active(ActorProof::Service { session_token: &r.session_token }, &r.user_id, r.active)).await?;
            no_content()
        }
        "set-admin" => {
            let r: MembersSetAdmin = members_request(bytes)?;
            browser.store(move |s| s.set_user_admin(ActorProof::Service { session_token: &r.session_token }, &r.user_id, r.is_admin)).await?;
            no_content()
        }
        "devices" => {
            let r: MembersUser = members_request(bytes)?;
            let devices = browser.store(move |s| s.list_member_devices(ActorProof::Service { session_token: &r.session_token }, &r.user_id)).await?;
            let devices: Vec<_> = devices.iter().map(|d| serde_json::json!({ "id": d.id, "name": d.name, "created_at": d.created_at })).collect();
            ok(serde_json::json!({ "devices": devices }))
        }
        "revoke-device" => {
            let r: MembersDevice = members_request(bytes)?;
            browser.store(move |s| s.revoke_member_device(ActorProof::Service { session_token: &r.session_token }, &r.device_id)).await?;
            no_content()
        }
        "recovery" => {
            let r: MembersUser = members_request(bytes)?;
            let code = browser.store(move |s| s.grant_recovery(ActorProof::Service { session_token: &r.session_token }, &r.user_id)).await?;
            ok(serde_json::json!({ "code": code }))
        }
        "links" => {
            let r: MembersOwner = members_request(bytes)?;
            let draft = link_is_draft(r.product.as_deref())?;
            let links = if draft {
                browser.store(move |s| s.list_draft_links(ActorProof::Service { session_token: &r.session_token }, &r.owner_id)).await?
            } else {
                browser.store(move |s| s.list_member_links(ActorProof::Service { session_token: &r.session_token }, &r.owner_id)).await?
            };
            let links: Vec<_> = links
                .iter()
                .map(|(id, name, email, at)| serde_json::json!({ "caller_id": id, "display_name": name, "email": email, "created_at": at }))
                .collect();
            ok(serde_json::json!({ "links": links }))
        }
        "passkeys" => {
            let r: MembersUser = members_request(bytes)?;
            let passkeys =
                browser.store(move |s| s.list_member_passkeys(ActorProof::Service { session_token: &r.session_token }, &r.user_id)).await?;
            let passkeys: Vec<_> = passkeys.iter().map(|p| serde_json::json!({ "id": p.id, "rp_id": p.rp_id, "created_at": p.created_at })).collect();
            ok(serde_json::json!({ "passkeys": passkeys }))
        }
        "passkeys/remove" => {
            let r: MembersPasskey = members_request(bytes)?;
            browser.store(move |s| s.remove_passkey(ActorProof::Service { session_token: &r.session_token }, &r.passkey_id)).await?;
            no_content()
        }
        "policy" => {
            let r: MembersSession = members_request(bytes)?;
            let enabled = browser.store(move |s| s.get_strict_new_device(ActorProof::Service { session_token: &r.session_token })).await?;
            ok(serde_json::json!({ "strict_new_device": enabled }))
        }
        "policy/set" => {
            let r: MembersPolicy = members_request(bytes)?;
            let rp_id = browser.browser.rp_id.clone();
            browser.store(move |s| s.set_strict_new_device(ActorProof::Service { session_token: &r.session_token }, r.enabled, &rp_id)).await?;
            no_content()
        }
        "links/grant" => {
            let r: MembersLink = members_request(bytes)?;
            let draft = link_is_draft(r.product.as_deref())?;
            // Draft grants require the caller to have shown the all-client-files
            // warning; Sign grants must not carry the field at all.
            if draft && r.acknowledged.as_deref() != Some("all_client_files") {
                return Err(Some(AuthError::InvalidRequest));
            }
            if !draft && r.acknowledged.is_some() {
                return Err(Some(AuthError::InvalidRequest));
            }
            if draft {
                browser
                    .store(move |s| s.grant_draft_link(ActorProof::Service { session_token: &r.session_token }, &r.caller_id, &r.owner_id))
                    .await?;
            } else {
                browser
                    .store(move |s| s.grant_member_link(ActorProof::Service { session_token: &r.session_token }, &r.caller_id, &r.owner_id))
                    .await?;
            }
            no_content()
        }
        "links/revoke" => {
            let r: MembersLink = members_request(bytes)?;
            let draft = link_is_draft(r.product.as_deref())?;
            if !draft && r.acknowledged.is_some() {
                return Err(Some(AuthError::InvalidRequest));
            }
            if draft {
                browser
                    .store(move |s| s.revoke_draft_link(ActorProof::Service { session_token: &r.session_token }, &r.caller_id, &r.owner_id))
                    .await?;
            } else {
                browser
                    .store(move |s| s.revoke_member_link(ActorProof::Service { session_token: &r.session_token }, &r.caller_id, &r.owner_id))
                    .await?;
            }
            no_content()
        }
        _ => StatusCode::NOT_FOUND.into_response(),
    })
}

#[cfg(test)]
mod tests {
    use super::{AuthError, MembersLink, MembersOwner, members_request};

    #[test]
    fn supplied_null_acknowledgement_is_not_an_absent_field() {
        let mut body = serde_json::json!({
            "session_token": "a".repeat(64), "caller_id": "b".repeat(32), "owner_id": "c".repeat(32), "product": "sign",
        });
        let absent: MembersLink = members_request(&serde_json::to_vec(&body).unwrap()).unwrap();
        assert!(absent.acknowledged.is_none());
        body["acknowledged"] = serde_json::Value::Null;
        assert!(matches!(members_request::<MembersLink>(&serde_json::to_vec(&body).unwrap()), Err(Some(AuthError::InvalidRequest))));
        body["acknowledged"] = serde_json::json!("all_client_files");
        let supplied: MembersLink = members_request(&serde_json::to_vec(&body).unwrap()).unwrap();
        assert_eq!(supplied.acknowledged.as_deref(), Some("all_client_files"));
    }

    #[test]
    fn a_null_product_does_not_mean_sign() {
        let mut link = serde_json::json!({
            "session_token": "a".repeat(64), "caller_id": "b".repeat(32), "owner_id": "c".repeat(32),
        });
        assert!(members_request::<MembersLink>(&serde_json::to_vec(&link).unwrap()).unwrap().product.is_none());
        link["product"] = serde_json::Value::Null;
        assert!(matches!(members_request::<MembersLink>(&serde_json::to_vec(&link).unwrap()), Err(Some(AuthError::InvalidRequest))));
        let list = serde_json::json!({"session_token": "a".repeat(64), "owner_id": "c".repeat(32), "product": null});
        assert!(matches!(members_request::<MembersOwner>(&serde_json::to_vec(&list).unwrap()), Err(Some(AuthError::InvalidRequest))));
    }
}
