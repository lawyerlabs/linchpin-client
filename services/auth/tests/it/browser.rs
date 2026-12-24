//! #183 browser-route security regressions: exact origin and pre-auth binding,
//! cross-transaction rejects, indistinguishable generic responses, cookie
//! flags, router-level session expiry and a closed submission worker. Synthetic
//! identities, temporary storage, injected time and the in-process fake sink.

use super::*;
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use linchpin_auth_server::{
    mail::{FakeSink, MailError, MailTransport},
    router,
};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tower::ServiceExt;

const ORIGIN: &str = "https://auth.example.invalid";
/// The one body every `/login` start returns, whatever the address outcome.
const GENERIC: &str = "If this address can sign in, a code will arrive. Enter the latest code below.";

#[tokio::test]
async fn signed_in_navigation_is_session_bound_and_styles_are_same_origin() {
    let (router, sink, _, _dir, _) = browser();
    let addr = peer([10, 4, 0, 1]);
    let guest = send(&router, with_peer(request("GET", "/", None, None, None, ""), addr)).await;
    let csp = guest.headers()[header::CONTENT_SECURITY_POLICY].to_str().unwrap().to_owned();
    assert!(csp.contains("style-src 'self'") && !csp.contains("'unsafe-inline'"));
    let guest = text(guest).await;
    assert!(!guest.contains("Account navigation"));
    let css = send(&router, with_peer(request("GET", "/auth.css", None, None, None, ""), addr)).await;
    assert_eq!(css.status(), StatusCode::OK);
    assert!(css.headers()[header::CONTENT_TYPE].to_str().unwrap().starts_with("text/css"));
    let session = sign_in(&router, &sink, addr).await;
    let cookie = format!("__Host-auth-session={session}");
    let page = send(&router, with_peer(request("GET", "/passkeys", Some(&cookie), None, None, ""), addr)).await;
    let page = text(page).await;
    assert!(page.contains("Account navigation") && !page.contains("href=\"/admin\""));
    assert!(page.contains("href=\"/passkeys\" aria-current=\"page\""));
}

#[tokio::test]
async fn auth_stylesheet_compiles_shared_browser_tokens() {
    let (router, _, _, _, _) = browser();
    let addr = peer([10, 4, 0, 1]);
    let css = send(&router, with_peer(request("GET", "/auth.css", None, None, None, ""), addr)).await;
    assert_eq!(css.status(), StatusCode::OK);
    assert_eq!(css.headers()[header::CONTENT_TYPE], "text/css; charset=utf-8");
    let css = text(css).await;
    assert_eq!(
        css,
        concat!(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/browser-tokens.css")), "\n", include_str!("../../src/auth.css"))
    );
    for role in ["--text-normal:", "--surface-background:", "--line-focus:", "--size-control-md:", "--type-family:"] {
        assert!(css.contains(role), "missing shared role {role}");
    }
    assert!(css.contains("prefers-color-scheme: dark") && css.contains("var(--line-focus)"));
    for copy in ["--ink:", "--navy:", "--canvas:", "--panel:", "--selection:", "--control-height:"] {
        assert!(!css.contains(copy), "independent Auth role {copy} must not be copied");
    }
}

#[tokio::test]
async fn staff_app_sign_in_returns_only_to_an_app_path() {
    let (router, sink, _, _dir, _) = browser();
    let addr = peer([10, 4, 0, 1]);
    let guest = text(send(&router, with_peer(request("GET", "/login?next=/app/share", None, None, None, ""), addr)).await).await;
    assert!(guest.contains("data-redirect=\"/login?next=%2Fapp%2Fshare\""), "sign-in forms return to the staff login");
    for hostile in ["https://evil.example/app/", "//evil.example/app/", "/app/../admin", "/app//x", "/admin", "/app/%22%3E"] {
        let query = url::form_urlencoded::Serializer::new(String::new()).append_pair("next", hostile).finish();
        let page = text(send(&router, with_peer(request("GET", &format!("/login?{query}"), None, None, None, ""), addr)).await).await;
        assert!(!page.contains("next="), "{hostile} must be ignored");
    }
    // The code-entry page and its restart link keep `next`.
    let index = sink.deliveries().len();
    let started = start_login(&router, addr, "ada@example.invalid").await;
    let binding = started.binding.unwrap();
    let preauth = format!("__Host-auth-preauth={binding}");
    let entry = text(send(&router, with_peer(request("GET", "/login?next=%2Fapp%2Fshare", Some(&preauth), None, None, ""), addr)).await).await;
    assert!(entry.contains("Sign-in code") && entry.contains("data-redirect=\"/login?next=%2Fapp%2Fshare\""));
    assert!(entry.contains("href=\"/login?next=%2Fapp%2Fshare&amp;restart=1\""), "restart keeps next");
    let restarted =
        text(send(&router, with_peer(request("GET", "/login?next=%2Fapp%2Fshare&restart=1", Some(&preauth), None, None, ""), addr)).await).await;
    assert!(restarted.contains("Email address") && restarted.contains("data-redirect=\"/login?next=%2Fapp%2Fshare\""));
    let code = delivered_code(&sink, index).await;
    let session = verify(&router, addr, &binding, &started.csrf.unwrap(), &code).await.session_cookie.unwrap();
    let cookie = format!("__Host-auth-session={session}");
    let back = send(&router, with_peer(request("GET", "/login?next=%2Fapp%2Fshare", Some(&cookie), None, None, ""), addr)).await;
    assert_eq!(back.status(), StatusCode::SEE_OTHER);
    assert_eq!(back.headers()[header::LOCATION], "/app/share");
    let plain = send(&router, with_peer(request("GET", "/login?next=%2Fadmin", Some(&cookie), None, None, ""), addr)).await;
    assert_eq!(plain.status(), StatusCode::OK, "a non-app path never redirects");
}

#[tokio::test]
async fn admin_links_page_redirects_to_linchpin_app_people() {
    let (router, sink, _, _dir, _data) = browser();
    let addr = peer([10, 4, 0, 2]);
    let session = sign_in(&router, &sink, addr).await;
    let cookie = format!("__Host-auth-session={session}");
    let response = send(&router, with_peer(request("GET", "/admin/links", Some(&cookie), None, None, ""), addr)).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(response.headers()[header::LOCATION], "/app/admin/people");
}

#[tokio::test]
async fn rejected_passkey_preserves_the_page_proof_for_retry_and_email_fallback() {
    let (router, _, _, _dir, _) = browser();
    let addr = peer([10, 4, 0, 1]);
    let page = send(&router, with_peer(request("GET", "/login", None, None, None, ""), addr)).await;
    let preauth = cookie(&page, "__Host-auth-preauth");
    let proof = form_csrf(&text(page).await);
    let started = send(&router, with_peer(request("POST", "/passkeys/login/start", Some(&preauth), Some(&proof), Some(ORIGIN), ""), addr)).await;
    assert_eq!(started.status(), StatusCode::OK);
    let binding = cookie(&started, "__Host-auth-passkey");
    let csrf = started.headers()["x-csrf-token"].to_str().unwrap().to_owned();
    let rejected = send(
        &router,
        with_peer(
            request("POST", "/passkeys/login/finish", Some(&format!("{preauth}; {binding}")), Some(&csrf), Some(ORIGIN), "credential=%7B%7D"),
            addr,
        ),
    )
    .await;
    assert_eq!(rejected.status(), StatusCode::BAD_REQUEST);
    assert!(
        !rejected.headers().get_all(header::SET_COOKIE).iter().any(|value| value.to_str().unwrap().starts_with("__Host-auth-preauth=")),
        "failed passkey finish must preserve the current page proof"
    );
    let retry = send(&router, with_peer(request("POST", "/passkeys/login/start", Some(&preauth), Some(&proof), Some(ORIGIN), ""), addr)).await;
    assert_eq!(retry.status(), StatusCode::OK);
    let email =
        send(&router, with_peer(request("POST", "/login", Some(&preauth), Some(&proof), Some(ORIGIN), "email=ada%40example.invalid"), addr)).await;
    assert_eq!(email.status(), StatusCode::OK);
    assert_eq!(text(email).await, GENERIC);
}

/// Passkey starts through the staff listener, all from the proxy's own socket address.
/// `forwarded` holds the `X-Forwarded-For` values of one request.
async fn staff_passkey_start(staff: &Router, forwarded: &[&str]) -> StatusCode {
    let proxy = SocketAddr::from(([127, 0, 0, 1], 40000));
    let page = send(staff, with_peer(request("GET", "/login", None, None, None, ""), proxy)).await;
    let preauth = cookie(&page, "__Host-auth-preauth");
    let proof = form_csrf(&text(page).await);
    let mut start = with_peer(request("POST", "/passkeys/login/start", Some(&preauth), Some(&proof), Some(ORIGIN), ""), proxy);
    for value in forwarded {
        start.headers_mut().append("x-forwarded-for", value.parse().unwrap());
    }
    send(staff, start).await.status()
}

fn staff_browser(proxy: Option<linchpin_auth_server::config::StaffProxy>) -> (Router, tempfile::TempDir) {
    let dir = temp_root();
    let mut store = Store::open(&dir.path().join("data"), Arc::new(ManualClock::new(T0))).unwrap();
    store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let browser = router::Browser::new(store, ORIGIN.into(), "example.invalid".into(), Arc::new(FakeSink::new())).unwrap();
    (router::staff_routes(browser.with_staff_proxy(proxy)), dir)
}

#[tokio::test]
async fn one_device_behind_tailscale_serve_cannot_use_up_the_sign_in_limit_of_the_firm() {
    let (staff, _dir) = staff_browser(Some(linchpin_auth_server::config::StaffProxy::TailscaleServe));
    for _ in 0..10 {
        assert_eq!(staff_passkey_start(&staff, &["100.64.0.1"]).await, StatusCode::OK);
    }
    assert_eq!(staff_passkey_start(&staff, &["100.64.0.1"]).await, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(staff_passkey_start(&staff, &["100.64.0.2"]).await, StatusCode::OK);
    // Serve sends one plain address. Every other form shares the limit of the socket peer.
    let unexpected: [&[&str]; 5] = [&[], &["100.64.0.3, 100.64.0.4"], &["100.64.0.5", "100.64.0.6"], &["unknown"], &["100.64.0.7:80"]];
    for index in 0..10 {
        assert_eq!(staff_passkey_start(&staff, unexpected[index % 5]).await, StatusCode::OK);
    }
    for form in unexpected {
        assert_eq!(staff_passkey_start(&staff, form).await, StatusCode::TOO_MANY_REQUESTS, "{form:?}");
    }
}

#[tokio::test]
async fn a_client_address_header_is_ignored_without_the_staff_proxy_setting() {
    let (staff, _dir) = staff_browser(None);
    for device in 1..=10 {
        assert_eq!(staff_passkey_start(&staff, &[&format!("100.64.0.{device}")]).await, StatusCode::OK);
    }
    assert_eq!(staff_passkey_start(&staff, &["100.64.0.11"]).await, StatusCode::TOO_MANY_REQUESTS);
}

fn browser() -> (Router, Arc<FakeSink>, Arc<ManualClock>, tempfile::TempDir, std::path::PathBuf) {
    let dir = temp_root();
    let data = dir.path().join("data");
    let clock = Arc::new(ManualClock::new(T0));
    let mut store = Store::open(&data, clock.clone()).unwrap();
    store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let sink = Arc::new(FakeSink::new());
    let router = router::routes(router::Browser::new(store, ORIGIN.into(), "example.invalid".into(), sink.clone()).unwrap());
    (router, sink, clock, dir, data)
}

fn peer(octets: [u8; 4]) -> SocketAddr {
    SocketAddr::from((octets, 41234))
}

fn raw(data: &Path) -> rusqlite::Connection {
    rusqlite::Connection::open(data.join("auth.db")).unwrap()
}

fn count(conn: &rusqlite::Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |row| row.get(0)).unwrap()
}

async fn send(router: &Router, request: Request<Body>) -> axum::response::Response {
    router.clone().oneshot(request).await.unwrap()
}

fn request(method: &str, path: &str, cookie: Option<&str>, csrf: Option<&str>, origin: Option<&str>, body: &str) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(path).header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    if let Some(csrf) = csrf {
        builder = builder.header("x-csrf-token", csrf);
    }
    if let Some(origin) = origin {
        builder = builder.header(header::ORIGIN, origin);
    }
    builder.body(Body::from(body.to_owned())).unwrap()
}

/// Adds a second value for an already-present header (duplicate-header cases).
fn add_header(mut request: Request<Body>, name: header::HeaderName, value: &'static str) -> Request<Body> {
    request.headers_mut().append(name, header::HeaderValue::from_static(value));
    request
}

/// axum::serve supplies the socket peer; `ServiceExt` needs it injected directly.
fn with_peer(mut request: Request<Body>, addr: SocketAddr) -> Request<Body> {
    request.extensions_mut().insert(axum::extract::ConnectInfo(addr));
    request
}

fn cookie(response: &axum::response::Response, name: &str) -> String {
    response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .find_map(|value| {
            let line = value.to_str().ok()?;
            if line.starts_with(name) { line.split(';').next().map(str::to_owned) } else { None }
        })
        .unwrap()
}

fn cookie_value(response: &axum::response::Response, name: &str) -> String {
    cookie(response, name).split_once('=').unwrap().1.to_owned()
}

fn set_cookie_line(response: &axum::response::Response, name: &str) -> String {
    response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find(|line| line.starts_with(name))
        .unwrap_or_else(|| panic!("missing {name} cookie"))
        .to_owned()
}

async fn text(response: axum::response::Response) -> String {
    String::from_utf8(to_bytes(response.into_body(), 65536).await.unwrap().to_vec()).unwrap()
}

fn form_csrf(html: &str) -> String {
    html.split("data-csrf=\"").nth(1).unwrap().split('"').next().unwrap().to_owned()
}

/// What a browser-route response exposed, captured before the body is read.
struct Attempt {
    status: StatusCode,
    /// The pre-auth cookie's `id.csrf` value, when set.
    binding: Option<String>,
    /// The session bearer value, when a session cookie was set.
    session_cookie: Option<String>,
    csrf: Option<String>,
    set_cookie: Vec<String>,
    headers: String,
    body: String,
}

async fn attempt(response: axum::response::Response) -> Attempt {
    let status = response.status();
    let set_cookie: Vec<String> =
        response.headers().get_all(header::SET_COOKIE).iter().filter_map(|value| value.to_str().ok().map(str::to_owned)).collect();
    let value_of = |name: &str| {
        set_cookie
            .iter()
            .find_map(|line| line.strip_prefix(name))
            .and_then(|rest| rest.split(';').next())
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    let binding = value_of("__Host-auth-preauth=");
    let session_cookie = value_of("__Host-auth-session=");
    let csrf = response.headers().get("x-csrf-token").and_then(|value| value.to_str().ok()).map(str::to_owned);
    let headers =
        response.headers().iter().map(|(name, value)| format!("{name}: {}", value.to_str().unwrap_or("<binary>"))).collect::<Vec<_>>().join("\n");
    let body = text(response).await;
    Attempt { status, binding, session_cookie, csrf, set_cookie, headers, body }
}

/// A fresh pre-auth nonce cookie and the form proof bound to it.
async fn login_form(router: &Router, addr: SocketAddr) -> (String, String) {
    let response = send(router, with_peer(request("GET", "/login", None, None, None, ""), addr)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let nonce = cookie(&response, "__Host-auth-preauth=");
    (nonce, form_csrf(&text(response).await))
}

async fn post_login(router: &Router, addr: SocketAddr, nonce: &str, proof: &str, origin: Option<&str>, email: &str) -> Attempt {
    let body = format!("email={}", email.replace('@', "%40"));
    let request = with_peer(request("POST", "/login", Some(nonce), Some(proof), origin, &body), addr);
    attempt(send(router, request).await).await
}

/// Starts a login for `email` through the browser route.
async fn start_login(router: &Router, addr: SocketAddr, email: &str) -> Attempt {
    let (nonce, proof) = login_form(router, addr).await;
    post_login(router, addr, &nonce, &proof, Some(ORIGIN), email).await
}

async fn verify(router: &Router, addr: SocketAddr, binding: &str, csrf: &str, code: &str) -> Attempt {
    let cookie = format!("__Host-auth-preauth={binding}");
    let body = format!("code={code}");
    let request = with_peer(request("POST", "/login/verify", Some(&cookie), Some(csrf), Some(ORIGIN), &body), addr);
    attempt(send(router, request).await).await
}

/// Waits for the `index`-th fake delivery and returns the code in its body.
async fn delivered_code(sink: &FakeSink, index: usize) -> String {
    for _ in 0..200 {
        if let Some((_, message)) = sink.deliveries().get(index) {
            return message.split("code is ").nth(1).unwrap()[..8].to_owned();
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("delivery {index} never reached the fake sink");
}

/// Completes the whole browser flow and returns the session bearer value.
async fn sign_in(router: &Router, sink: &FakeSink, addr: SocketAddr) -> String {
    let index = sink.deliveries().len();
    let started = start_login(router, addr, "ada@example.invalid").await;
    assert_eq!((started.status, started.body.as_str()), (StatusCode::OK, GENERIC));
    let code = delivered_code(sink, index).await;
    let binding = started.binding.unwrap();
    let csrf = started.csrf.unwrap();
    let verified = verify(router, addr, &binding, &csrf, &code).await;
    assert_eq!(verified.status, StatusCode::OK);
    verified.session_cookie.unwrap()
}

async fn home(router: &Router, addr: SocketAddr, session: &str) -> String {
    let cookie = format!("__Host-auth-session={session}");
    let response = send(router, with_peer(request("GET", "/", Some(&cookie), None, None, ""), addr)).await;
    assert_eq!(response.status(), StatusCode::OK);
    text(response).await
}

/// True when a response header carries the login code itself. A random hex
/// token can coincidentally contain the eight decimal digits as a substring,
/// so only the code's own message form or a whole header value counts.
fn leaks_code(headers: &str, code: &str) -> bool {
    headers.contains(&format!("code is {code}"))
        || headers.contains(&format!("code={code}"))
        || headers.lines().any(|line| line.rsplit_once(": ").is_some_and(|(_, value)| value == code))
}

fn assert_binding_shape(attempt: &Attempt) {
    let binding = attempt.binding.as_deref().expect("pre-auth binding cookie");
    let (id, csrf) = binding.split_once('.').expect("binding is id.csrf");
    assert_eq!((id.len(), csrf.len()), (32, 64));
    assert!(id.bytes().chain(csrf.bytes()).all(|byte| byte.is_ascii_hexdigit()));
    assert_eq!(attempt.csrf.as_deref(), Some(csrf), "the exposed token is the transaction's");
}

#[tokio::test]
async fn browser_sign_in_and_out_with_exact_origin_and_csrf() {
    let (router, sink, _clock, _root, data) = browser();
    let addr = peer([127, 0, 0, 1]);
    let (preauth, proof) = login_form(&router, addr).await;
    let mut invalid = with_peer(request("POST", "/login", Some(&preauth), Some(&proof), None, "email=ada%40example.invalid"), addr);
    invalid.headers_mut().remove(header::ORIGIN);
    assert_eq!(send(&router, invalid).await.status(), StatusCode::FORBIDDEN);
    let started = post_login(&router, addr, &preauth, &proof, Some(ORIGIN), "ada@example.invalid").await;
    assert_eq!(started.status, StatusCode::OK);
    assert_eq!(Store::open(&data, Arc::new(ManualClock::new(T0))).unwrap().counts().unwrap().users, 1);
    let binding = started.binding.unwrap();
    let challenge_csrf = started.csrf.unwrap();
    let code = delivered_code(&sink, 0).await;
    let verified = verify(&router, addr, &binding, &challenge_csrf, &code).await;
    assert_eq!(verified.status, StatusCode::OK);
    let session = verified.session_cookie.unwrap();
    let page = home(&router, addr, &session).await;
    assert!(page.contains("Welcome, Ada"));
    assert!(page.contains("href=\"/app/\">Back to Linchpin"), "account page returns to the staff app");
    assert!(!page.contains("/devices/revoke") && !page.contains("Signed-in devices"), "desktop sign-in is gone");
    let csrf = form_csrf(&page);
    let cookie = format!("__Host-auth-session={session}");
    let signout = with_peer(request("POST", "/sign-out", Some(&cookie), Some(&csrf), Some(ORIGIN), ""), addr);
    let signout = send(&router, signout).await;
    assert_eq!(signout.status(), StatusCode::OK);
    let cleared = signout.headers().get_all(header::SET_COOKIE).iter().any(|value| {
        let value = value.to_str().unwrap();
        value.starts_with("__Host-auth-session=;") && value.contains("Max-Age=0")
    });
    assert!(cleared, "sign-out clears the session cookie");
    assert!(
        page.contains("action=\"/sign-out\"") && page.contains("data-redirect=\"/login?signed_out=1\""),
        "sign-out form redirects to the signed-out sign-in page"
    );
    assert!(home(&router, addr, &session).await.contains("Staff sign-in"));
    let landed = text(send(&router, with_peer(request("GET", "/login?signed_out=1", None, None, None, ""), addr)).await).await;
    assert!(landed.contains("<p role=\"status\">You're signed out.</p>"), "signed-out sign-in page shows the notice");
    assert!(!text(send(&router, with_peer(request("GET", "/login", None, None, None, ""), addr)).await).await.contains("signed out"));
}

struct ParkedMail(std::sync::Mutex<std::sync::mpsc::Receiver<()>>);
impl MailTransport for ParkedMail {
    fn deliver(&self, _: &str, _: &str) -> Result<(), MailError> {
        let _ = self.0.lock().unwrap().recv();
        Ok(())
    }
}

/// A transport that fails hard on its first submission, ending the worker thread
/// (the fake fixture's deliberate failure, not a production test hook).
struct PanicMail;
impl MailTransport for PanicMail {
    fn deliver(&self, _: &str, _: &str) -> Result<(), MailError> {
        panic!("deliberate test delivery failure closes the submission worker");
    }
}

#[tokio::test]
async fn full_mail_queue_refuses_before_issuing_another_code() {
    let dir = temp_root();
    let data = dir.path().join("data");
    let mut store = Store::open(&data, Arc::new(ManualClock::new(T0))).unwrap();
    store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let conn = rusqlite::Connection::open(data.join("auth.db")).unwrap();
    for i in 0..35u8 {
        conn.execute(
            "INSERT INTO users (id, firm_id, email, display_name, active, is_admin, created_at) VALUES (?1, 'firm', ?2, 'Synthetic', 1, 0, ?3)",
            rusqlite::params![format!("user-{i}"), format!("person{i}@example.invalid"), T0],
        )
        .unwrap();
    }
    let (release, hold) = std::sync::mpsc::channel();
    let parked = Arc::new(ParkedMail(std::sync::Mutex::new(hold)));
    let router = router::routes(router::Browser::new(store, ORIGIN.into(), "example.invalid".into(), parked).unwrap());
    let mut last = StatusCode::OK;
    for i in 0..35u8 {
        let addr = peer([10, 0, 0, i + 1]);
        last = start_login(&router, addr, &format!("person{i}@example.invalid")).await.status;
    }
    assert_eq!(last, StatusCode::SERVICE_UNAVAILABLE);
    let conn = rusqlite::Connection::open(data.join("auth.db")).unwrap();
    let issued: i64 = conn.query_row("SELECT COUNT(*) FROM login_transactions", [], |row| row.get(0)).unwrap();
    assert!(issued < 35);
    for _ in 0..35 {
        let _ = release.send(());
    }
}

#[tokio::test]
async fn origin_must_be_exactly_one_accepted_configuration_value() {
    let (router, sink, _clock, _root, data) = browser();
    let addr = peer([127, 0, 0, 1]);
    let (nonce, proof) = login_form(&router, addr).await;
    // Missing, near-miss and wholly foreign origins all refuse: the accepted
    // value is the exact canonical singleton configuration permits.
    for origin in [
        None,
        Some("https://auth.example.invalid/"),
        Some("http://auth.example.invalid"),
        Some("https://auth.example.invalid:443"),
        Some("https://auth.example.invalid:8443"),
        Some("https://evil.example.invalid"),
        Some("https://AUTH.EXAMPLE.INVALID"),
        Some("https://auth.example.invalid.evil.invalid"),
    ] {
        let attempt = post_login(&router, addr, &nonce, &proof, origin, "ada@example.invalid").await;
        assert_eq!(attempt.status, StatusCode::FORBIDDEN, "{origin:?} must be refused");
    }
    // Two Origin headers are ambiguous, even when both match.
    let duplicate = with_peer(request("POST", "/login", Some(&nonce), Some(&proof), Some(ORIGIN), "email=ada%40example.invalid"), addr);
    let duplicate = add_header(duplicate, header::ORIGIN, ORIGIN);
    assert_eq!(send(&router, duplicate).await.status(), StatusCode::FORBIDDEN);
    let conn = raw(&data);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM login_transactions"), 0);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM issuance_events"), 0);
    assert!(sink.deliveries().is_empty());
    drop(conn);
    // The exact accepted origin still starts the flow.
    let accepted = post_login(&router, addr, &nonce, &proof, Some(ORIGIN), "ada@example.invalid").await;
    assert_eq!((accepted.status, accepted.body.as_str()), (StatusCode::OK, GENERIC));
    assert_eq!(count(&raw(&data), "SELECT COUNT(*) FROM login_transactions"), 1);
}

#[tokio::test]
async fn preauth_cookie_and_proof_must_bind_together() {
    let (router, sink, _clock, _root, data) = browser();
    let addr = peer([127, 0, 0, 1]);
    let (nonce_a, proof_a) = login_form(&router, addr).await;
    let (nonce_b, proof_b) = login_form(&router, addr).await;
    let tampered = {
        let (issued, tag) = proof_a.split_once('.').unwrap();
        let flipped = if tag.starts_with('0') { "1" } else { "0" };
        format!("{issued}.{flipped}{}", &tag[1..])
    };
    // A proof from one issued form cannot authorise another browser's nonce,
    // and a tampered or empty proof never authorises anything.
    for (nonce, proof) in [(&nonce_a, &proof_b), (&nonce_b, &proof_a), (&nonce_a, &tampered), (&nonce_a, &String::new())] {
        let attempt = post_login(&router, addr, nonce, proof, Some(ORIGIN), "ada@example.invalid").await;
        assert_eq!(attempt.status, StatusCode::FORBIDDEN);
    }
    let missing = with_peer(request("POST", "/login", Some(&nonce_a), None, Some(ORIGIN), "email=ada%40example.invalid"), addr);
    assert_eq!(send(&router, missing).await.status(), StatusCode::FORBIDDEN);
    let conn = raw(&data);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM login_transactions"), 0);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM issuance_events"), 0);
    assert!(sink.deliveries().is_empty());
    drop(conn);
    // The matching pair still starts the flow.
    let accepted = post_login(&router, addr, &nonce_a, &proof_a, Some(ORIGIN), "ada@example.invalid").await;
    assert_eq!((accepted.status, accepted.body.as_str()), (StatusCode::OK, GENERIC));
    assert_eq!(count(&raw(&data), "SELECT COUNT(*) FROM login_transactions"), 1);
}

#[tokio::test]
async fn cross_transaction_code_csrf_and_binding_do_not_authenticate() {
    let (router, sink, clock, _root, data) = browser();
    let a_addr = peer([10, 0, 0, 1]);
    let b_addr = peer([10, 0, 0, 2]);
    let a = start_login(&router, a_addr, "ada@example.invalid").await;
    let b = start_login(&router, b_addr, "ada@example.invalid").await;
    assert_eq!((a.status, b.status), (StatusCode::OK, StatusCode::OK));
    let code_a = delivered_code(&sink, 0).await;
    let mut code_b = delivered_code(&sink, 1).await;
    let binding_a = a.binding.clone().unwrap();
    let binding_b = b.binding.clone().unwrap();
    let csrf_a = a.csrf.clone().unwrap();
    let csrf_b = b.csrf.clone().unwrap();
    let id_a = binding_a.split_once('.').unwrap().0.to_owned();
    let id_b = binding_b.split_once('.').unwrap().0.to_owned();
    // Independent draws may collide; a resend must differ from its own old
    // code, so make this fixture distinct without assuming global uniqueness.
    if code_a == code_b {
        clock.advance(60);
        let mut store = Store::open(&data, clock.clone()).unwrap();
        code_b = store.resend_code(&id_b, &csrf_b, b_addr.ip()).unwrap().unwrap();
    }

    // Each mixed combination is refused without creating a session.
    for (binding, csrf, code) in [(&binding_b, &csrf_b, &code_a), (&binding_a, &csrf_a, &code_b), (&binding_a, &csrf_b, &code_a)] {
        let attempt = verify(&router, a_addr, binding, csrf, code).await;
        assert_eq!(attempt.status, StatusCode::BAD_REQUEST);
        assert!(attempt.session_cookie.is_none());
    }
    let conn = raw(&data);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM sessions"), 0);
    // A CSRF mismatch is not a code guess: it spends no attempt, so the
    // legitimate transaction survives one wrong-code try and one header swap.
    let attempts_a: i64 = conn.query_row("SELECT failed_attempts FROM login_transactions WHERE id = ?1", [&id_a], |row| row.get(0)).unwrap();
    let attempts_b: i64 = conn.query_row("SELECT failed_attempts FROM login_transactions WHERE id = ?1", [&id_b], |row| row.get(0)).unwrap();
    assert_eq!((attempts_a, attempts_b), (1, 1), "only the two wrong-code tries spend attempts");
    drop(conn);

    // The authentic binding, token and code still create exactly one session.
    let verified = verify(&router, a_addr, &binding_a, &csrf_a, &code_a).await;
    assert_eq!(verified.status, StatusCode::OK);
    assert!(verified.session_cookie.is_some());
    assert_eq!(count(&raw(&data), "SELECT COUNT(*) FROM sessions"), 1);
    // Replaying the consumed transaction creates no second session.
    let replay = verify(&router, a_addr, &binding_a, &csrf_a, &code_a).await;
    assert_eq!(replay.status, StatusCode::BAD_REQUEST);
    assert!(replay.session_cookie.is_none());
    assert_eq!(count(&raw(&data), "SELECT COUNT(*) FROM sessions"), 1);
}

#[tokio::test]
async fn unknown_disabled_and_limited_share_one_generic_response() {
    let (router, sink, _clock, _root, data) = browser();
    // Known, active address: the same generic body, but one code is delivered.
    let known = start_login(&router, peer([10, 0, 1, 1]), "ada@example.invalid").await;
    assert_eq!((known.status, known.body.as_str()), (StatusCode::OK, GENERIC));
    assert_binding_shape(&known);
    let code = delivered_code(&sink, 0).await;
    assert!(!known.body.contains(&code) && !leaks_code(&known.headers, &code));
    assert_eq!(sink.deliveries().len(), 1);
    // Unknown address: byte-identical response, no delivery.
    let ghost = start_login(&router, peer([10, 0, 1, 2]), "ghost@example.invalid").await;
    assert_eq!((ghost.status, ghost.body.as_str()), (StatusCode::OK, GENERIC));
    assert_binding_shape(&ghost);
    assert_eq!(sink.deliveries().len(), 1);
    // Disabled member: still identical, still no delivery.
    raw(&data).execute("UPDATE users SET active = 0", []).unwrap();
    let disabled = start_login(&router, peer([10, 0, 1, 3]), "ada@example.invalid").await;
    assert_eq!((disabled.status, disabled.body.as_str()), (StatusCode::OK, GENERIC));
    assert_binding_shape(&disabled);
    assert_eq!(sink.deliveries().len(), 1);
    // Rate-limited peer: identical response, and the refusal issues no transaction.
    let limited_addr = peer([10, 0, 2, 1]);
    for i in 0..10 {
        let attempt = start_login(&router, limited_addr, &format!("limited{i}@example.invalid")).await;
        assert_eq!((attempt.status, attempt.body.as_str()), (StatusCode::OK, GENERIC));
    }
    let conn = raw(&data);
    let before = count(&conn, "SELECT COUNT(*) FROM login_transactions");
    drop(conn);
    let refused = start_login(&router, limited_addr, "over@example.invalid").await;
    assert_eq!((refused.status, refused.body.as_str()), (StatusCode::OK, GENERIC));
    assert_binding_shape(&refused);
    let conn = raw(&data);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM login_transactions"), before, "a limited start must not issue a transaction");
    assert_eq!(sink.deliveries().len(), 1);
}

#[tokio::test]
async fn cookies_are_secure_httponly_strict_host_only_and_carry_no_code() {
    let (router, sink, _clock, _root, _data) = browser();
    let addr = peer([127, 0, 0, 1]);
    let get = send(&router, with_peer(request("GET", "/login", None, None, None, ""), addr)).await;
    assert_eq!(get.status(), StatusCode::OK);
    let nonce = cookie_value(&get, "__Host-auth-preauth=");
    // The pre-auth nonce is a 32-byte random token, hex-encoded.
    assert_eq!(nonce.len(), 64);
    assert_eq!(
        set_cookie_line(&get, "__Host-auth-preauth="),
        format!("__Host-auth-preauth={nonce}; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age=1800")
    );
    let proof = form_csrf(&text(get).await);
    let started = attempt(
        send(
            &router,
            with_peer(
                request("POST", "/login", Some(&format!("__Host-auth-preauth={nonce}")), Some(&proof), Some(ORIGIN), "email=ada%40example.invalid"),
                addr,
            ),
        )
        .await,
    )
    .await;
    assert_eq!(started.status, StatusCode::OK);
    let binding = started.binding.clone().unwrap();
    assert_eq!(
        started.set_cookie.iter().find(|line| line.starts_with("__Host-auth-preauth=")).unwrap(),
        &format!("__Host-auth-preauth={binding}; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age=1800")
    );
    let code = delivered_code(&sink, 0).await;
    assert!(!started.body.contains(&code) && !leaks_code(&started.headers, &code), "the code never enters a response");
    let verified = verify(&router, addr, &binding, &started.csrf.clone().unwrap(), &code).await;
    assert_eq!(verified.status, StatusCode::OK);
    let session = verified.session_cookie.clone().unwrap();
    assert_eq!(session.len(), 64);
    let session_line = verified.set_cookie.iter().find(|line| line.starts_with("__Host-auth-session=")).expect("session cookie").to_owned();
    assert_eq!(session_line, format!("__Host-auth-session={session}; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age=43200"));
    // The pre-auth cookie is cleared on success; the body carries no secret.
    assert!(verified.set_cookie.iter().any(|line| line.starts_with("__Host-auth-preauth=") && line.ends_with("; Max-Age=0")));
    assert!(!verified.body.contains(&session) && !verified.body.contains(&code));
    assert!(!leaks_code(&verified.headers, &code));
    // Host-only means no Domain attribute on any cookie the routes set.
    for line in started.set_cookie.iter().chain(verified.set_cookie.iter()) {
        assert!(!line.contains("Domain="), "{line}");
        assert!(line.starts_with("__Host-"), "{line}");
        assert!(line.contains("; Secure;") && line.contains("; HttpOnly;") && line.contains("; SameSite=Strict;"), "{line}");
    }
}

#[tokio::test]
async fn expired_and_revoked_sessions_are_rejected_at_the_router() {
    let (router, sink, clock, _root, data) = browser();
    let addr = peer([127, 0, 0, 1]);
    let session = sign_in(&router, &sink, addr).await;
    assert!(home(&router, addr, &session).await.contains("Welcome, Ada"));

    // Idle: 30 minutes of quiet ends the session.
    clock.advance(1801);
    assert!(home(&router, addr, &session).await.contains("Staff sign-in"));

    // Absolute: regular use slides the idle window but never passes 12 hours.
    let session = sign_in(&router, &sink, addr).await;
    for _ in 0..28 {
        clock.advance(1500);
        assert!(home(&router, addr, &session).await.contains("Welcome, Ada"));
    }
    clock.advance(1500);
    assert!(home(&router, addr, &session).await.contains("Staff sign-in"));

    // Revoked server-side state is rejected on the next request.
    let session = sign_in(&router, &sink, addr).await;
    assert!(home(&router, addr, &session).await.contains("Welcome, Ada"));
    raw(&data).execute("UPDATE sessions SET revoked = 1", []).unwrap();
    assert!(home(&router, addr, &session).await.contains("Staff sign-in"));
}

#[tokio::test]
async fn closed_mail_worker_refuses_before_issuing() {
    let dir = temp_root();
    let data = dir.path().join("data");
    let mut store = Store::open(&data, Arc::new(ManualClock::new(T0))).unwrap();
    store.bootstrap("ada@example.invalid", "Ada").unwrap();
    store.init_installation().unwrap();
    let (_, token) = store.mint_service_credential(STATUS_AUDIENCE, "lps_00000000000000000000000000000001").unwrap();
    let token = token.to_string();
    let router =
        router::routes(router::Browser::new(store, ORIGIN.into(), "example.invalid".into(), Arc::new(PanicMail)).unwrap().with_admission(true));
    let addr = peer([127, 0, 0, 1]);
    // The first start reaches the worker, which fails deliberately; the
    // transaction and its windows were already committed by that point.
    let first = start_login(&router, addr, "ada@example.invalid").await;
    assert_eq!((first.status, first.body.as_str()), (StatusCode::OK, GENERIC));
    let conn = raw(&data);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM login_transactions"), 1);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM issuance_events"), 4);
    drop(conn);

    // Poll with a malformed address: it fails validation before any row or
    // limiter write, so the probe itself never issues. The first 503 proves the
    // worker's channel is closed.
    let mut closed = false;
    for _ in 0..300 {
        let probe = start_login(&router, addr, "not-an-address").await;
        if probe.status == StatusCode::SERVICE_UNAVAILABLE {
            closed = true;
            break;
        }
        assert_eq!((probe.status, probe.body.as_str()), (StatusCode::OK, GENERIC));
        let conn = raw(&data);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM login_transactions"), 1);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM issuance_events"), 4);
        drop(conn);
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(closed, "the submission worker channel never closed");
    let status: serde_json::Value =
        serde_json::from_str(&text(send(&router, with_peer(status_request(&token, STATUS_AUDIENCE), addr)).await).await).unwrap();
    assert_eq!(status["worker_running"], false, "{status}");

    // A valid address now refuses before issuance.
    let refused = start_login(&router, addr, "ada@example.invalid").await;
    assert_eq!(refused.status, StatusCode::SERVICE_UNAVAILABLE);
    let conn = raw(&data);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM login_transactions"), 1);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM issuance_events"), 4);
}

/// Delivery outcomes reach `/internal/v1/mail/status` and login responses stay
/// identical whether the code was delivered or the transport refused it.
#[tokio::test]
async fn login_response_is_identical_on_mail_success_and_failure_and_failures_are_counted() {
    let dir = temp_root();
    let data = dir.path().join("data");
    let mut store = Store::open(&data, Arc::new(ManualClock::new(T0))).unwrap();
    store.bootstrap("ada@example.invalid", "Ada").unwrap();
    store.init_installation().unwrap();
    let (_, token) = store.mint_service_credential(STATUS_AUDIENCE, "lps_00000000000000000000000000000001").unwrap();
    let token = token.to_string();
    let sink = Arc::new(FakeSink::failing(1, MailError::Timeout));
    let router = router::routes(router::Browser::new(store, ORIGIN.into(), "example.invalid".into(), sink.clone()).unwrap().with_admission(true));
    let addr = peer([10, 6, 0, 1]);

    let failed = start_login(&router, addr, "ada@example.invalid").await;
    let succeeded = start_login(&router, peer([10, 6, 0, 2]), "ada@example.invalid").await;
    assert_eq!((failed.status, failed.body.as_str()), (StatusCode::OK, GENERIC));
    assert_eq!((succeeded.status, succeeded.body.as_str()), (StatusCode::OK, GENERIC));
    assert_eq!(failed.set_cookie.len(), succeeded.set_cookie.len());
    assert_eq!(failed.headers.lines().count(), succeeded.headers.lines().count());

    // The worker records asynchronously; poll until both submissions are counted.
    let mut status = serde_json::Value::Null;
    for _ in 0..200 {
        let reply = send(&router, with_peer(status_request(&token, STATUS_AUDIENCE), addr)).await;
        assert_eq!(reply.status(), StatusCode::OK);
        status = serde_json::from_str(&text(reply).await).unwrap();
        if status["last_success_at"].is_i64() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(status["worker_running"], true, "{status}");
    assert_eq!(status["failed"], 1, "{status}");
    assert_eq!(status["last_failure_kind"], "timeout");
    assert!(status["last_failure_at"].is_i64());
    assert!(status["last_success_at"].is_i64());
    assert_eq!(sink.deliveries().len(), 1, "only the successful submission is recorded by the fake");
}

/// An address Auth accepts but mail composition refuses is counted as a
/// failed submission rather than dropped silently.
#[tokio::test]
async fn uncomposable_login_mail_is_counted_as_failed() {
    let dir = temp_root();
    let data = dir.path().join("data");
    let mut store = Store::open(&data, Arc::new(ManualClock::new(T0))).unwrap();
    store.bootstrap("a!b@example.invalid", "Ada").unwrap();
    store.init_installation().unwrap();
    let (_, token) = store.mint_service_credential(STATUS_AUDIENCE, "lps_00000000000000000000000000000001").unwrap();
    let token = token.to_string();
    let sink = Arc::new(FakeSink::failing(0, MailError::Timeout));
    let router = router::routes(router::Browser::new(store, ORIGIN.into(), "example.invalid".into(), sink.clone()).unwrap().with_admission(true));
    let addr = peer([10, 7, 0, 1]);

    let reply = start_login(&router, addr, "a!b@example.invalid").await;
    assert_eq!((reply.status, reply.body.as_str()), (StatusCode::OK, GENERIC));
    let status: serde_json::Value =
        serde_json::from_str(&text(send(&router, with_peer(status_request(&token, STATUS_AUDIENCE), addr)).await).await).unwrap();
    assert_eq!(status["failed"], 1, "{status}");
    assert_eq!(status["last_failure_kind"], "failed");
    assert!(sink.deliveries().is_empty(), "nothing reached the transport");
}

const STATUS_AUDIENCE: &str = "linchpin:share:management";

fn status_request(token: &str, audience: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri("/internal/v1/mail/status")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::from(format!(r#"{{"audience":"{audience}"}}"#)))
        .unwrap()
}
