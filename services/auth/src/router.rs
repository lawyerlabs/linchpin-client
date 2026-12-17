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
/// Real WebAuthn registration/assertion JSON is larger than an ordinary form;
/// only the two finish routes get this bound.
const PASSKEY_BODY_LIMIT: usize = 64 * 1024;

struct Delivery {
    recipient: String,
    message: Zeroizing<String>,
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
    /// Admission endpoints answer only when the operator starts the service
    /// with `--admission`. A restored database never enables them by itself.
    admission: bool,
    /// Reports `private_firm` on `/internal/v1/tls/mode`; set from startup config.
    private_tls: bool,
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
        std::thread::Builder::new().name("auth-code-mail".into()).spawn(move || {
            while let Some(delivery) = receiver.blocking_recv() {
                // Submission failure is not confirmation of delivery. Keep
                // the queue bounded and let the user retry after cooldown.
                let _ = transport.deliver(&delivery.recipient, &delivery.message);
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
            admission: false,
            private_tls: false,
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
            if let Ok(message) = mail::login_code_message(&recipient, &code, crate::clock::Clock::now(&crate::clock::SystemClock)) {
                permit.send(Delivery { recipient, message: Zeroizing::new(message) });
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
pub fn staff_routes(browser: Browser) -> Router {
    Router::new().fallback(any(staff_handle)).with_state(browser)
}

async fn staff_handle(State(browser): State<Browser>, peer: ConnectInfo<SocketAddr>, request: Request<Body>) -> Response {
    if !staff_allowed(request.method(), request.uri().path()) {
        let mut response = StatusCode::NOT_FOUND.into_response();
        secure_headers(&mut response);
        return response;
    }
    handle(State(browser), peer, request).await
}

fn staff_allowed(method: &Method, path: &str) -> bool {
    if method == Method::GET || method == Method::HEAD {
        matches!(
            path,
            "/auth.js" | "/auth.css" | "/" | "/login" | "/native/authorize" | "/native/session" | "/native/admin/users" | "/passkeys" | "/admin"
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
        "/auth.css" => ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], include_str!("auth.css")).into_response(),
        "/" | "/login" => match staff_next(uri.query()) {
            Some(next) => staff_login(browser, headers, &next).await,
            None => page(browser, headers, None).await,
        },
        "/native/authorize" => native_authorize_page(browser, headers, uri.query().unwrap_or_default()).await,
        "/native/session" => native_session(browser, headers).await,
        "/native/admin/users" => native_staff_directory(browser, headers, uri.query()).await,
        "/admin/links" => admin_links_page(browser, headers).await,
        "/passkeys" => passkeys_page(browser, headers).await,
        "/admin" => admin_page(browser, headers).await,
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
    } else if path == "/internal/v1/session/delegate" {
        session_delegate_handler(browser, headers, body).await
    } else if path == "/internal/v1/tls/mode" {
        tls_mode_handler(browser, headers, body).await
    } else if let Some(operation) = path.strip_prefix("/internal/v1/members/") {
        members_handler(browser, operation, headers, body).await
    } else if matches!(path, "/native/exchange" | "/native/refresh" | "/native/revoke") {
        // Native client calls: no browser cookies or Origin; proof is the
        // code/verifier or the refresh token in the bounded JSON body.
        native_json(browser, path, headers, body).await
    } else if single_header(headers, "origin") != Some(browser.origin.as_str()) || single_header(headers, "x-csrf-token").is_none() {
        StatusCode::FORBIDDEN.into_response()
    } else if !browser_post(path) {
        StatusCode::NOT_FOUND.into_response()
    } else if single_header(headers, "content-type") != Some("application/x-www-form-urlencoded") {
        StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response()
    } else {
        let limit = if path.starts_with("/passkeys/") && path.ends_with("/finish") { PASSKEY_BODY_LIMIT } else { 2048 };
        match tokio::time::timeout(Duration::from_secs(5), to_bytes(body, limit)).await {
            Ok(Ok(bytes)) => mutate(browser, peer, path, headers, &bytes).await,
            _ => StatusCode::BAD_REQUEST.into_response(),
        }
    }
}

fn secure_headers(response: &mut Response) {
    let out = response.headers_mut();
    out.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    out.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'none'; style-src 'self'; script-src 'self'; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'",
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

fn document(title: &str, content: &str) -> Response {
    render_document(title, content, None)
}

fn signed_in_document(title: &str, content: &str, is_admin: bool, current: &str) -> Response {
    render_document(title, content, Some((is_admin, current)))
}

fn render_document(title: &str, content: &str, navigation: Option<(bool, &str)>) -> Response {
    let nav = navigation.map(|(admin, current)| {
        let link = |path: &str, label: &str| {
            let selected = if current == path { " aria-current=\"page\"" } else { "" };
            format!("<a href=\"{path}\"{selected}>{label}</a>")
        };
        let staff = if admin {
            format!("{}{}", link("/admin", "Manage staff"), link("/admin/links", "Manage colleague access"))
        } else {
            String::new()
        };
        format!("<aside class=\"sidebar\"><div class=\"brand\">Linchpin <span>Auth</span></div><nav aria-label=\"Auth navigation\">{}{}{staff}</nav></aside>", link("/", "Account"), link("/passkeys", "Manage passkeys"))
    });
    let class = if nav.is_some() { "workspace" } else { "entry" };
    let sidebar = nav.unwrap_or_default();
    Html(format!("<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>{title} · Linchpin Auth</title><link rel=\"stylesheet\" href=\"/auth.css\"><script src=\"/auth.js\" defer></script></head><body class=\"{class}\">{sidebar}<main><header class=\"page-header\"><div class=\"entry-brand\">Linchpin <span>Auth</span></div><h1>{title}</h1></header><div class=\"content\">{content}<p id=\"status\" role=\"status\" aria-live=\"polite\"></p><noscript>JavaScript is required for protected sign-in requests and passkeys.</noscript></div></main></body></html>")).into_response()
}

fn escape(value: &str) -> String {
    value.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

/// A plain native form. `extra` is trusted markup written here (data attributes
/// for the script), never user input.
fn form_with(action: &str, csrf: &str, fields: &str, label: &str, extra: &str) -> String {
    format!("<form method=\"post\" action=\"{action}\" data-csrf=\"{}\"{extra}>{fields}<button type=\"submit\">{label}</button></form>", escape(csrf))
}

fn form(action: &str, csrf: &str, fields: &str, label: &str) -> String {
    form_with(action, csrf, fields, label, "")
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
    page(browser, headers, Some(&format!("/login?{back}"))).await
}

/// The sign-in page. `continuation` is a same-origin path built only from validated native
/// parameters or a validated staff app path; every sign-in form returns there afterwards.
async fn page(browser: &Browser, headers: &HeaderMap, continuation: Option<&str>) -> Response {
    let back = continuation.map(|path| format!(" data-redirect=\"{}\"", escape(path))).unwrap_or_default();
    let back = back.as_str();
    let restart = continuation.map(|path| format!("{path}&restart=1")).unwrap_or_else(|| "/login?restart=1".to_owned());
    if let Some(token) = cookie(headers, SESSION) {
        match browser.store(move |s| s.authorize_session(&token)).await {
            Ok(Some(session)) => {
                let devices = device_list(browser, &session.user_id, &session.csrf_token, "/").await;
                return signed_in_document(
                    "Signed in",
                    &format!(
                        "<p>Welcome, {}.</p>{}{}",
                        escape(&session.display_name),
                        devices,
                        form("/sign-out", &session.csrf_token, "", "Sign out"),
                    ),
                    session.is_admin,
                    "/",
                );
            }
            Ok(None) => {}
            Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
        }
    }
    if let Some(binding) = cookie(headers, PREAUTH)
        && let Some((id, csrf)) = binding.split_once('.')
        && id.len() == 32
        && csrf.len() == 64
        && id.bytes().chain(csrf.bytes()).all(|b| b.is_ascii_hexdigit())
        && headers.get("x-restart").is_none()
    {
        let content = format!(
            "<p>{GENERIC}</p>{}{}<p><a href=\"{}\">Start again</a></p>",
            form_with(
                "/login/verify",
                csrf,
                "<label for=\"code\">Sign-in code</label>\
                 <input id=\"code\" name=\"code\" inputmode=\"numeric\" autocomplete=\"one-time-code\" minlength=\"8\" maxlength=\"8\" required>\
                 <label for=\"recovery\">Recovery code (optional)</label>\
                 <input id=\"recovery\" name=\"recovery\" autocomplete=\"off\" maxlength=\"128\">",
                "Sign in",
                back,
            ),
            form("/login/resend", csrf, "", "Resend code"),
            escape(&restart),
        );
        return document("Enter sign-in code", &content);
    }
    let Ok(nonce) = ids::random_token() else { return StatusCode::SERVICE_UNAVAILABLE.into_response() };
    let copied = nonce.clone();
    let Ok(proof) = browser.store(move |s| s.mint_preauth_proof(&copied)).await else { return StatusCode::SERVICE_UNAVAILABLE.into_response() };
    let email = form_with(
        "/login",
        &proof,
        "<label for=\"email\">Email address</label><input id=\"email\" name=\"email\" type=\"email\" autocomplete=\"username\" maxlength=\"254\" required>",
        "Send code",
        back,
    );
    let passkey = form_with("/passkeys/login/start", &proof, "", "Sign in with passkey", &format!(" data-passkey=\"login\"{back}"));
    let mut response = document("Staff sign-in", &format!("{email}<p>Or sign in with a passkey registered on this server.</p>{passkey}"));
    set_cookie(&mut response, PREAUTH, &nonce, 1800);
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
        session.is_admin,
        "/passkeys",
    )
}

/// The private administrator page: the member list, create, disable, re-enable,
/// passkey removal, single-use recovery grants and the strict new-device policy.
/// Only a live session for an active administrator sees it.
async fn admin_page(browser: &Browser, headers: &HeaderMap) -> Response {
    let Some(token) = cookie(headers, SESSION) else {
        return (StatusCode::UNAUTHORIZED, "Sign in as an administrator.").into_response();
    };
    let session = match browser.store(move |s| s.authorize_session(&token)).await {
        Ok(Some(session)) => session,
        Ok(None) => return (StatusCode::UNAUTHORIZED, "Sign in as an administrator.").into_response(),
        Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
    };
    if !session.is_admin {
        return (StatusCode::FORBIDDEN, "Administrator access required.").into_response();
    }
    let result = browser.store(|s| Ok((s.list_users()?, s.list_all_passkeys()?, s.strict_new_device()?, s.list_all_devices()?))).await;
    let (users, passkeys, strict, devices) = match result {
        Ok(found) => found,
        Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
    };
    let mut rows = String::new();
    for user in &users {
        let status = if user.active { "Active" } else { "Disabled" };
        let role = if user.is_admin { "Administrator" } else { "Staff" };
        let (action, label) = if user.active {
            ("/admin/users/disable", format!("Disable {}", escape(&user.display_name)))
        } else {
            ("/admin/users/enable", format!("Re-enable {}", escape(&user.display_name)))
        };
        let target = format!("<input type=\"hidden\" name=\"user\" value=\"{}\">", escape(&user.id));
        let mut owned = String::new();
        for passkey in passkeys.iter().filter(|passkey| passkey.user_id == user.id) {
            let id = format!("<input type=\"hidden\" name=\"id\" value=\"{}\">", escape(&passkey.id));
            owned.push_str(&format!(
                "<li>{} (registered {}){}</li>",
                escape(&passkey.rp_id),
                date(passkey.created_at),
                form_with(
                    "/passkeys/remove",
                    &session.csrf_token,
                    &id,
                    &format!("Remove passkey for {}", escape(&user.display_name)),
                    " data-redirect=\"/admin\"",
                ),
            ));
        }
        let owned = if owned.is_empty() { "None".to_string() } else { format!("<ul>{owned}</ul>") };
        let mut desktops = String::new();
        for device in devices.iter().filter(|device| device.user_id == user.id) {
            desktops.push_str(&device_item(device, &session.csrf_token, "/admin"));
        }
        let desktops = if desktops.is_empty() { "None".to_string() } else { format!("<ul>{desktops}</ul>") };
        let recovery = form("/admin/recovery", &session.csrf_token, &target, &format!("Grant recovery code for {}", escape(&user.display_name)));
        rows.push_str(&format!(
            "<tr><td>{}</td><td>{}</td><td>{status}</td><td>{role}</td><td>{}</td><td>{owned}</td><td>{desktops}</td><td>{recovery}</td></tr>",
            escape(&user.display_name),
            escape(&user.email),
            form_with(action, &session.csrf_token, &target, &label, " data-redirect=\"/admin\""),
        ));
    }
    let create = form(
        "/admin/users",
        &session.csrf_token,
        "<label for=\"member-email\">Email address</label>\
         <input id=\"member-email\" name=\"email\" type=\"email\" autocomplete=\"off\" maxlength=\"254\" required>\
         <label for=\"member-name\">Display name</label>\
         <input id=\"member-name\" name=\"display_name\" autocomplete=\"off\" maxlength=\"128\" required>\
         <input id=\"member-admin\" name=\"is_admin\" type=\"checkbox\" value=\"1\">\
         <label for=\"member-admin\">Administrator</label>",
        "Create member",
    );
    // The form must always send an exact `1` or `0`; two radios do that without
    // script, unlike a checkbox (which sends nothing when unchecked).
    let on = if strict { " checked" } else { "" };
    let off = if strict { "" } else { " checked" };
    let policy = form(
        "/admin/policy",
        &session.csrf_token,
        &format!(
            "<fieldset><legend>Require a passkey for new devices</legend>\
             <input id=\"policy-on\" name=\"enabled\" type=\"radio\" value=\"1\"{on}>\
             <label for=\"policy-on\">On</label>\
             <input id=\"policy-off\" name=\"enabled\" type=\"radio\" value=\"0\"{off}>\
             <label for=\"policy-off\">Off</label></fieldset>\
             <p>This setting applies to staff who have registered a passkey. They can also use an administrator recovery code \
             with a fresh emailed sign-in code.</p><p>Before changing sign-in domains, keep an administrator signed in to grant recovery codes.</p>"
        ),
        "Save policy",
    );
    let content = format!(
        "<div class=\"table-scroll\" role=\"region\" aria-label=\"Staff members table\" tabindex=\"0\"><table><caption>Staff members</caption>\
         <thead><tr><th scope=\"col\">Name</th><th scope=\"col\">Email</th><th scope=\"col\">Status</th>\
         <th scope=\"col\">Role</th><th scope=\"col\">Action</th><th scope=\"col\">Passkeys</th><th scope=\"col\">Devices</th>\
         <th scope=\"col\">Recovery</th></tr></thead>\
         <tbody>{rows}</tbody></table></div><h2>Create staff member</h2>\
         <p>Active staff: {} of {}. Administrators are included. Disable a staff member to free a place.</p>{create}\
         <h2>New-device policy</h2>{policy}",
        users.iter().filter(|user| user.active).count(),
        crate::store::membership::MAX_ACTIVE_STAFF
    );
    signed_in_document("Manage staff", &content, session.is_admin, "/admin")
}

/// The administrator links page: list every member's current links and allow
/// granting or revoking one at a time. Only a live administrator session sees it.
async fn admin_links_page(browser: &Browser, headers: &HeaderMap) -> Response {
    let Some(token) = cookie(headers, SESSION) else {
        return (StatusCode::UNAUTHORIZED, "Sign in as an administrator.").into_response();
    };
    let session = match browser.store(move |s| s.authorize_session(&token)).await {
        Ok(Some(session)) => session,
        Ok(None) => return (StatusCode::UNAUTHORIZED, "Sign in as an administrator.").into_response(),
        Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
    };
    if !session.is_admin {
        return (StatusCode::FORBIDDEN, "Administrator access required.").into_response();
    }
    let users = match browser.store(|s| s.list_users()).await {
        Ok(u) => u,
        Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
    };
    let mut rows = String::new();
    for user in users.iter().filter(|u| u.active) {
        let uid = escape(&user.id);
        let name = escape(&user.display_name);
        let email = escape(&user.email);
        // Collect active peers for the grant selector (excludes self).
        let mut options = String::new();
        for peer in users.iter().filter(|p| p.active && p.id != user.id) {
            options.push_str(&format!(
                "<option value=\"{}\">{} &lt;{}&gt;</option>",
                escape(&peer.id),
                escape(&peer.display_name),
                escape(&peer.email),
            ));
        }
        // List live links for this owner.
        let links = match browser
            .store({
                let uid_owned = user.id.clone();
                move |s| s.list_member_links_for_owner(&uid_owned)
            })
            .await
        {
            Ok(l) => l,
            Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
        };
        let mut link_items = String::new();
        for (caller_id, caller_name, caller_email, _) in &links {
            let caller_input = format!("<input type=\"hidden\" name=\"caller\" value=\"{}\">", escape(caller_id));
            let owner_input = format!("<input type=\"hidden\" name=\"owner\" value=\"{uid}\">");
            link_items.push_str(&format!(
                "<li>{} &lt;{}&gt;{}</li>",
                escape(caller_name),
                escape(caller_email),
                form(
                    "/admin/links/revoke",
                    &session.csrf_token,
                    &format!("{caller_input}{owner_input}"),
                    &format!("Revoke access for {} &lt;{}&gt;", escape(caller_name), escape(caller_email))
                ),
            ));
        }
        let link_list = if link_items.is_empty() { "<p>No colleagues have access.</p>".to_owned() } else { format!("<ul>{link_items}</ul>") };
        let owner_input = format!("<input type=\"hidden\" name=\"owner\" value=\"{uid}\">");
        let grant_form = if options.is_empty() {
            String::new()
        } else {
            form(
                "/admin/links/grant",
                &session.csrf_token,
                &format!(
                    "{owner_input}<label for=\"caller-{uid}\">Grant access to {name} &lt;{email}&gt; to:</label>\
                     <select id=\"caller-{uid}\" name=\"caller\" required>{options}</select>"
                ),
                &format!("Grant access to {name}"),
            )
        };
        rows.push_str(&format!("<section><h3>{name} &lt;{email}&gt;</h3>{link_list}{grant_form}</section>"));
    }
    signed_in_document(
        "Manage colleague access links",
        &format!(
            "<p>An access link lets one colleague act on another's behalf on Sign. Links are one-way and are not transitive.</p>{rows}<p><a href=\"/admin\">Back to Manage staff</a></p>"
        ),
        session.is_admin,
        "/admin/links",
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
            let grant = path.ends_with("/grant");
            let result = if grant {
                browser.store(move |s| s.grant_member_link(ActorProof::Browser { token: &token, csrf: &csrf }, &caller, &owner)).await
            } else {
                browser.store(move |s| s.revoke_member_link(ActorProof::Browser { token: &token, csrf: &csrf }, &caller, &owner)).await
            };
            match result {
                Ok(()) => if grant { "Access link granted." } else { "Access link revoked." }.into_response(),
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

/// One revocable device entry with its CSRF-protected sign-out form.
fn device_item(device: &native::DeviceRecord, csrf: &str, redirect: &str) -> String {
    let id = format!("<input type=\"hidden\" name=\"id\" value=\"{}\">", escape(&device.id));
    format!(
        "<li>{} (signed in {}){}</li>",
        escape(&device.name),
        date(device.created_at),
        form_with("/devices/revoke", csrf, &id, &format!("Sign out device {}", escape(&device.name)), &format!(" data-redirect=\"{redirect}\"")),
    )
}

/// The signed-in member's own desktop devices, for the account page.
async fn device_list(browser: &Browser, user_id: &str, csrf: &str, redirect: &str) -> String {
    let owner = user_id.to_owned();
    let Ok(devices) = browser.store(move |s| s.list_devices_for(&owner)).await else {
        return "<p>Devices are unavailable right now.</p>".to_string();
    };
    if devices.is_empty() {
        return "<h2>Desktop devices</h2><p>No desktop devices are signed in.</p>".to_string();
    }
    let items: String = devices.iter().map(|device| device_item(device, csrf, redirect)).collect();
    format!("<h2>Desktop devices</h2><ul>{items}</ul>")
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
        return page(browser, headers, Some(&format!("/native/authorize?{continuation}"))).await;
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
/// The session token never reaches the browser; `linchpin-web` calls this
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
struct TlsModeRequest {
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
    let Ok(request) = serde_json::from_slice::<TlsModeRequest>(&bytes) else { return native_error(&AuthError::InvalidRequest) };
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
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct MembersLink {
    session_token: String,
    caller_id: String,
    owner_id: String,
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
        _ => return native_error(error),
    };
    json_reply(status, serde_json::json!({ "error": code }).to_string())
}

/// `POST /internal/v1/members/*` (#381). `linchpin-web` calls these server-side
/// with its `linchpin:web:session` service credential and the browser's session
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
    /// `Err(None)`: the service credential is not bound to `linchpin:web:session`.
    async fn store<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut Store) -> Result<T, AuthError> + Send + 'static,
    ) -> Result<T, Option<AuthError>> {
        let service = self.service.clone();
        match self
            .browser
            .store(move |s| {
                if !s.service_credential_bound(&service, crate::store::admission::LINCHPIN_WEB_SESSION_AUDIENCE)? {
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
            let links = browser.store(move |s| s.list_member_links(ActorProof::Service { session_token: &r.session_token }, &r.owner_id)).await?;
            let links: Vec<_> = links
                .iter()
                .map(|(id, name, email, at)| serde_json::json!({ "caller_id": id, "display_name": name, "email": email, "created_at": at }))
                .collect();
            ok(serde_json::json!({ "links": links }))
        }
        "links/grant" => {
            let r: MembersLink = members_request(bytes)?;
            browser.store(move |s| s.grant_member_link(ActorProof::Service { session_token: &r.session_token }, &r.caller_id, &r.owner_id)).await?;
            no_content()
        }
        "links/revoke" => {
            let r: MembersLink = members_request(bytes)?;
            browser.store(move |s| s.revoke_member_link(ActorProof::Service { session_token: &r.session_token }, &r.caller_id, &r.owner_id)).await?;
            no_content()
        }
        _ => StatusCode::NOT_FOUND.into_response(),
    })
}
