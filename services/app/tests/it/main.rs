//! Front-door integration tests. No network calls; all session exchange is stubbed.

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use linchpin_app::{
    licence::{LicenceAuthority, LicenceError, Module, Receipt},
    plan::{PlanBridgeError, PlanExchange},
    router::{AppState, Exchange, LicenceState, routes},
};
use linchpin_auth_client::{Error as AuthError, MailStatus, Result as AuthResult, Secret, admission::PlanProduct, plan::PlanSnapshot};
use std::sync::Arc;
use tower::ServiceExt;

mod ai;
mod app_install;
mod assistant;
mod assistant_plugin;
mod capture;
mod chat;
mod convert;
mod draft;
mod finance;
mod firm_details;
mod plugin_pages;
mod plugins;
mod share_auth;
mod share_sent;
mod sign_drafts;
mod sign_lists;
mod sign_poller;
mod sign_records;

const HOST: &str = "firm.example.ts.net";
const ADMIN_ID: &str = "00112233445566778899aabbccddeeff";
const SESSION: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

struct Stub(bool);
impl Exchange for Stub {
    fn exchange(&self, _t: Secret) -> AuthResult<()> {
        if self.0 { Ok(()) } else { Err(AuthError::Rejected) }
    }
    fn exchange_identity(&self, _t: Secret) -> AuthResult<(String, bool)> {
        if self.0 { Ok((ADMIN_ID.to_owned(), true)) } else { Err(AuthError::Rejected) }
    }
}

/// Staff stub: session valid but is_admin = false.
struct StaffStub;
impl Exchange for StaffStub {
    fn exchange(&self, _t: Secret) -> AuthResult<()> {
        Ok(())
    }
    fn exchange_identity(&self, _t: Secret) -> AuthResult<(String, bool)> {
        Ok((ADMIN_ID.to_owned(), false))
    }
}

fn make_staff_state() -> AppState {
    AppState {
        bridge: Arc::new(StaffStub),
        expected_hostname: Arc::from(HOST),
        plan: None,
        share: None,
        sign: None,
        licence: None,
        firm_settings: None,
        mail: None,
        firm_reviews: Arc::default(),
        credential_checks: Default::default(),
        deployment_id: None,
        auth_installation_id: "lpa_test".into(),
        sign_installation_id: None,
        members: None,
        share_management: None,
        assistant: None,
        capture: None,
        plugins: None,
        draft: None,
        convert: None,
        finance: None,
        time: None,
    }
}

fn make_staff_state_with_plan(plan: Arc<dyn PlanExchange>) -> AppState {
    AppState {
        bridge: Arc::new(StaffStub),
        expected_hostname: Arc::from(HOST),
        plan: Some(plan),
        share: None,
        sign: None,
        licence: None,
        firm_settings: None,
        mail: None,
        firm_reviews: Arc::default(),
        credential_checks: Default::default(),
        deployment_id: None,
        auth_installation_id: "lpa_test".into(),
        sign_installation_id: None,
        members: None,
        share_management: None,
        assistant: None,
        capture: None,
        plugins: None,
        draft: None,
        convert: None,
        finance: None,
        time: None,
    }
}

fn make_state(accept: bool) -> AppState {
    AppState {
        bridge: Arc::new(Stub(accept)),
        expected_hostname: Arc::from(HOST),
        plan: None,
        share: None,
        sign: None,
        licence: None,
        firm_settings: None,
        mail: None,
        firm_reviews: Arc::default(),
        credential_checks: Default::default(),
        deployment_id: None,
        auth_installation_id: "lpa_test".into(),
        sign_installation_id: None,
        members: None,
        share_management: None,
        assistant: None,
        capture: None,
        plugins: None,
        draft: None,
        convert: None,
        finance: None,
        time: None,
    }
}

fn make_state_with_plan(accept: bool, plan: Arc<dyn PlanExchange>) -> AppState {
    AppState {
        bridge: Arc::new(Stub(accept)),
        expected_hostname: Arc::from(HOST),
        plan: Some(plan),
        share: None,
        sign: None,
        licence: None,
        firm_settings: None,
        mail: None,
        firm_reviews: Arc::default(),
        credential_checks: Default::default(),
        deployment_id: None,
        auth_installation_id: "lpa_test".into(),
        sign_installation_id: None,
        members: None,
        share_management: None,
        assistant: None,
        capture: None,
        plugins: None,
        draft: None,
        convert: None,
        finance: None,
        time: None,
    }
}

async fn req(accept: bool, path: &str, host: Option<&str>, cookie: Option<&str>) -> (StatusCode, axum::http::HeaderMap) {
    let mut b = Request::builder().uri(path);
    if let Some(h) = host {
        b = b.header(header::HOST, h);
    }
    if let Some(c) = cookie {
        b = b.header(header::COOKIE, c);
    }
    let r = routes(make_state(accept)).oneshot(b.body(Body::empty()).unwrap()).await.unwrap();
    (r.status(), r.headers().clone())
}

// ── host binding ─────────────────────────────────────────────────────────────

#[tokio::test]
async fn wrong_host_is_rejected_421() {
    for path in ["/", "/app/", "/app/sw.js", "/app/manifest.webmanifest"] {
        let (s, _) = req(true, path, Some("other.ts.net"), None).await;
        assert_eq!(s, StatusCode::MISDIRECTED_REQUEST, "path {path}");
    }
}

#[tokio::test]
async fn missing_host_is_rejected_421() {
    let (s, _) = req(true, "/app/", None, None).await;
    assert_eq!(s, StatusCode::MISDIRECTED_REQUEST);
}

// ── unauthenticated paths (no session needed) ─────────────────────────────────

#[tokio::test]
async fn health_needs_no_host_or_session() {
    let (s, _) = req(false, "/health", None, None).await;
    assert_eq!(s, StatusCode::OK);
}

#[tokio::test]
async fn root_redirects_to_login() {
    let (s, h) = req(false, "/", Some(HOST), None).await;
    assert_eq!(s, StatusCode::FOUND);
    assert_eq!(h[header::LOCATION], "/login");
}

#[tokio::test]
async fn manifest_served_without_session() {
    let (s, h) = req(false, "/app/manifest.webmanifest", Some(HOST), None).await;
    assert_eq!(s, StatusCode::OK);
    assert!(h[header::CONTENT_TYPE].to_str().unwrap().contains("manifest+json"));
    assert_eq!(h[header::CACHE_CONTROL], "no-store");
    let manifest: serde_json::Value = serde_json::from_str(include_str!("../../assets/manifest.webmanifest")).unwrap();
    assert_eq!(manifest["theme_color"], "#1a3a5c");
    assert_eq!(manifest["background_color"], "#1a3a5c");
}

#[tokio::test]
async fn service_worker_served_without_session() {
    let (s, h) = req(false, "/app/sw.js", Some(HOST), None).await;
    assert_eq!(s, StatusCode::OK);
    assert!(h[header::CONTENT_TYPE].to_str().unwrap().contains("javascript"));
    assert_eq!(h[header::CACHE_CONTROL], "no-store");
    assert_eq!(h["service-worker-allowed"], "/app/");
}

#[tokio::test]
async fn shell_stylesheet_compiles_shared_browser_tokens() {
    let response = routes(make_state(false))
        .oneshot(Request::builder().uri("/app/shell.css").header(header::HOST, HOST).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "text/css; charset=utf-8");
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-cache");
    let body = axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
    let css = String::from_utf8(body.to_vec()).unwrap();
    assert_eq!(
        css,
        concat!(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/browser-tokens.css")), "\n", include_str!("../../assets/shell.css"))
    );
    for role in
        ["--text-normal:", "--surface-background:", "--line-focus:", "--size-button:", "--radius-control:", "--type-family:", "--elevation-shadow:"]
    {
        assert!(css.contains(role), "missing shared role {role}");
    }
    assert!(css.contains("prefers-color-scheme: dark") && css.contains("var(--type-family)"));
}

#[tokio::test]
async fn brand_mark_served_without_session() {
    let request = Request::builder().uri("/app/linchpin-favicon.svg").header(header::HOST, HOST).body(Body::empty()).unwrap();
    let response = routes(make_state(false)).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "image/svg+xml");
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-cache");
    assert_eq!(response.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    let body = axum::body::to_bytes(response.into_body(), 65536).await.unwrap();
    assert_eq!(body.as_ref(), include_bytes!("../../assets/linchpin-favicon.svg"));
}

// ── session guard on /app/* ───────────────────────────────────────────────────

#[tokio::test]
async fn live_session_gets_shell_with_no_store() {
    let cookie = format!("__Host-auth-session={SESSION}");
    let (s, h) = req(true, "/app/", Some(HOST), Some(&cookie)).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(h[header::CACHE_CONTROL], "no-store");
    let (s2, _) = req(true, "/app/deep/link", Some(HOST), Some(&cookie)).await;
    assert_eq!(s2, StatusCode::NOT_FOUND);
    let (s3, _) = req(true, "/app/deep/link", Some(HOST), None).await;
    assert_eq!(s3, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn navigation_tag_requires_authorized_session_and_changes_with_cookie() {
    async fn navigation(accept: bool, cookie: &str) -> axum::response::Response {
        let request = Request::builder()
            .uri("/app/")
            .header(header::HOST, HOST)
            .header(header::COOKIE, cookie)
            .header("x-linchpin-navigation", "1")
            .body(Body::empty())
            .unwrap();
        routes(make_state(accept)).oneshot(request).await.unwrap()
    }
    let cookie = format!("__Host-auth-session={SESSION}");
    let response = navigation(true, &cookie).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let tag = response.headers()["x-linchpin-session-tag"].clone();
    assert_ne!(tag, SESSION);
    assert_eq!(tag, navigation(true, &cookie).await.headers()["x-linchpin-session-tag"]);
    let other = navigation(true, &format!("__Host-auth-session={}", "a".repeat(64))).await;
    assert_ne!(tag, other.headers()["x-linchpin-session-tag"]);
    let rejected = navigation(false, &cookie).await;
    assert_eq!(rejected.status(), StatusCode::UNAUTHORIZED);
    assert!(!rejected.headers().contains_key("x-linchpin-session-tag"));
    let (_, ordinary) = req(true, "/app/", Some(HOST), Some(&cookie)).await;
    assert!(!ordinary.contains_key("x-linchpin-session-tag"));
}

#[tokio::test]
async fn missing_session_gets_401() {
    let (empty, _) = req(true, "/app/", Some(HOST), Some("__Host-auth-session=")).await;
    assert_eq!(empty, StatusCode::UNAUTHORIZED);
    let (s, _) = req(true, "/app/", Some(HOST), None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn rejected_session_gets_401() {
    let cookie = format!("__Host-auth-session={SESSION}");
    let (s, _) = req(false, "/app/", Some(HOST), Some(&cookie)).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn malformed_non_hex_session_gets_401() {
    let (s, _) = req(true, "/app/", Some(HOST), Some("__Host-auth-session=not-hex!")).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn duplicate_session_cookie_gets_401() {
    let c = format!("__Host-auth-session={SESSION}; __Host-auth-session={SESSION}");
    let (s, _) = req(true, "/app/", Some(HOST), Some(&c)).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn unrelated_cookie_gets_401() {
    let (s, _) = req(true, "/app/", Some(HOST), Some("other=abc123")).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn staff_shell_routes_and_profile_plan_entry() {
    let cookie = format!("__Host-auth-session={SESSION}");
    // Staff can visit all shell paths except /app/admin (which now requires admin role).
    for (path, active) in [
        ("/app/", "/app/"),
        ("/app/sign", "/app/sign"),
        ("/app/share", "/app/share"),
        ("/app/settings", "/app/settings"),
        ("/app/profile", "/app/profile"),
        ("/app/search", "/app/search"),
    ] {
        let request = Request::builder().uri(path).header(header::HOST, HOST).header(header::COOKIE, &cookie).body(Body::empty()).unwrap();
        let response = routes(make_staff_state()).oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let body = String::from_utf8(axum::body::to_bytes(response.into_body(), 65536).await.unwrap().to_vec()).unwrap();
        assert!(body.contains("<link rel=\"icon\" href=\"/app/linchpin-favicon.svg\" type=\"image/svg+xml\">"), "{path}");
        assert!(body.contains("<img class=\"brand\" src=\"/app/linchpin-favicon.svg\" alt=\"\" aria-hidden=\"true\">"), "{path}");
        assert!(!body.contains("<span class=\"brand\""), "{path}");
        assert!(body.contains(&format!("href=\"{active}\" aria-current=\"page\"")), "{path}");
        let rail = body.split("</nav>").next().unwrap();
        let positions: Vec<_> = [">Home</span>", ">Search</span>", ">Sign</span>", ">Share</span>", ">Settings</span>", ">Profile</span>"]
            .iter()
            .map(|label| rail.find(label).unwrap())
            .collect();
        assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));
        // Staff: no Admin link in the rail.
        assert!(!rail.contains("/app/admin"), "staff rail must not show /app/admin at {path}");
        // Every signed-in page can start in-memory switching (ADR 0027), under one policy.
        assert!(body.contains("<div class=\"staff-shell\" data-session-tag=\""), "{path}");
        // Sign-out lives on Profile; the rail link only opened the account page.
        assert!(!rail.contains("Sign out"), "{path}");
        // A page shows a side panel only when it has content for one.
        assert!(!body.contains("product-panel"), "no empty panel at {path}");
        assert!(!body.contains("Ask Assistant"), "no placeholder tab at {path}");
        // The bar starts the same on every page. The script keeps it as the person left it.
        assert!(rail.contains("data-rail=\"open\""), "{path}");
        assert!(rail.find("rail-toggle").unwrap() < rail.find("<ul>").unwrap(), "the menu control is beside the logo at {path}");
        // The phone bar has Home, Sign and Share. More opens the rest.
        let behind_more: Vec<_> = rail.split("<li class=\"rail-extra\">").skip(1).map(|item| item.split("</li>").next().unwrap()).collect();
        assert_eq!(behind_more.len(), 3, "{path}");
        assert!(["Search", "Settings", "Profile"].iter().zip(&behind_more).all(|(name, item)| item.contains(&format!(">{name}</span>"))), "{path}");
        // Search has no place in the phone bar, so Home starts with it.
        let main = body.split_once("<main").unwrap().1;
        if path == "/app/" {
            assert!(main.find("action=\"/app/search\"").unwrap() < main.find("What do you want to do?").unwrap());
        }
        if path == "/app/profile" {
            // Staff profile page must NOT show the Plan & usage link.
            assert!(!body.contains("href=\"/app/admin\">Settings"), "staff profile must not link to admin");
            assert!(body.contains("href=\"/\">Manage your account"));
        }
        let (status, _) = req(false, path, Some(HOST), None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{path}");
    }
}

#[tokio::test]
async fn staff_cannot_access_admin_routes() {
    let cookie = format!("__Host-auth-session={SESSION}");
    for path in ["/app/admin"] {
        let request = Request::builder().uri(path).header(header::HOST, HOST).header(header::COOKIE, &cookie).body(Body::empty()).unwrap();
        let response = routes(make_staff_state()).oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "staff must get 403 on {path}");
    }
    // POST routes also refuse staff.
    for path in ["/app/admin/licence/code", "/app/admin/licence/check", "/app/admin/sign/activate"] {
        let request = Request::builder()
            .method("POST")
            .uri(path)
            .header(header::HOST, HOST)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::ORIGIN, format!("https://{HOST}"))
            .header(header::COOKIE, &cookie)
            .body(Body::from("code=x&receipt=x"))
            .unwrap();
        let response = routes(make_staff_state_with_plan(Arc::new(StubPlan))).oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "staff must get 403 on POST {path}");
    }
}

#[tokio::test]
async fn admin_link_is_under_profile_not_the_rail() {
    let cookie = format!("__Host-auth-session={SESSION}");
    // Administration belongs under Profile for admins; neither role gets an Admin rail link.
    for state in [make_state(true), make_staff_state()] {
        let request = Request::builder().uri("/app/").header(header::HOST, HOST).header(header::COOKIE, &cookie).body(Body::empty()).unwrap();
        let response = routes(state).oneshot(request).await.unwrap();
        let body = String::from_utf8(axum::body::to_bytes(response.into_body(), 65536).await.unwrap().to_vec()).unwrap();
        let rail = body.split("</nav>").next().unwrap();
        assert!(!rail.contains("/app/admin"), "rail must not show /app/admin");
    }
}

#[tokio::test]
async fn admin_profile_uses_the_shared_settings_address() {
    let cookie = format!("__Host-auth-session={SESSION}");
    // Admin gets link.
    let request = Request::builder().uri("/app/profile").header(header::HOST, HOST).header(header::COOKIE, &cookie).body(Body::empty()).unwrap();
    let response = routes(make_state(true)).oneshot(request).await.unwrap();
    let body = String::from_utf8(axum::body::to_bytes(response.into_body(), 65536).await.unwrap().to_vec()).unwrap();
    assert!(body.contains("href=\"/app/settings\">Settings"), "profile must open the shared directory");
    // Staff does not get link.
    let request = Request::builder().uri("/app/profile").header(header::HOST, HOST).header(header::COOKIE, &cookie).body(Body::empty()).unwrap();
    let response = routes(make_staff_state()).oneshot(request).await.unwrap();
    let body = String::from_utf8(axum::body::to_bytes(response.into_body(), 65536).await.unwrap().to_vec()).unwrap();
    assert!(!body.contains("href=\"/app/admin\">Settings"), "staff profile must not link to admin");
}

// ── #276: profile, workspace frames, public assets ───────────────────────────

#[tokio::test]
async fn profile_requires_session() {
    let (s, _) = req(false, "/app/profile", Some(HOST), None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn profile_ok_with_session() {
    let cookie = format!("__Host-auth-session={SESSION}");
    let (s, _) = req(true, "/app/profile", Some(HOST), Some(&cookie)).await;
    assert_eq!(s, StatusCode::OK);
}

#[tokio::test]
async fn sign_frame_shows_unavailable() {
    let cookie = format!("__Host-auth-session={SESSION}");
    let b = Request::builder().uri("/app/sign").header(header::HOST, HOST).header(header::COOKIE, &cookie);
    let r = routes(make_state(true)).oneshot(b.body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.headers()[header::CACHE_CONTROL], "no-store");
    let body = axum::body::to_bytes(r.into_body(), 65536).await.unwrap();
    // ADR 0014: an unavailable workspace says so.
    assert!(std::str::from_utf8(&body).unwrap().contains("not available yet"), "ADR 0014: frame must name unavailability");
    assert!(!std::str::from_utf8(&body).unwrap().contains("desktop app"));
}

/// Home offers only the tasks that this server can do.
#[tokio::test]
async fn home_names_products_that_are_not_set_up() {
    let get = |state| async move {
        let cookie = format!("__Host-auth-session={SESSION}");
        let request = Request::builder().uri("/app/").header(header::HOST, HOST).header(header::COOKIE, cookie).body(Body::empty()).unwrap();
        let response = routes(state).oneshot(request).await.unwrap();
        String::from_utf8(axum::body::to_bytes(response.into_body(), 65536).await.unwrap().to_vec()).unwrap()
    };
    let none = get(make_state(true)).await;
    assert!(none.contains("Share is not set up on this server.") && none.contains("Sign is not set up on this server."));
    assert!(!none.contains("Share files") && !none.contains("Request signatures"), "no task for a product that is not set up");
    let sign = get(sign_relay::state(Ok(Reply { status: 200, body: b"{}".to_vec() })).0).await;
    assert!(
        sign.contains("<a class=\"workspace-item\" href=\"/app/sign\"><strong>Request signatures</strong>") && !sign.contains("Sign is not set up")
    );
}

/// Without sign-in email a new member cannot sign in, so the pages say it.
#[tokio::test]
async fn email_page_warns_only_when_auth_reports_that_sign_in_email_is_off() {
    struct Mail(Option<bool>);
    impl Exchange for Mail {
        fn exchange(&self, _t: Secret) -> AuthResult<()> {
            Ok(())
        }
        fn exchange_identity(&self, _t: Secret) -> AuthResult<(String, bool)> {
            Ok((ADMIN_ID.to_owned(), true))
        }
        fn mail_status(&self) -> AuthResult<MailStatus> {
            let worker_running = self.0.ok_or(AuthError::Unavailable)?;
            Ok(MailStatus { worker_running, failed: 0, last_failure_at: None, last_success_at: None, last_failure_kind: None })
        }
    }
    for (state, warns) in [(Some(false), true), (Some(true), false), (None, false)] {
        let app = AppState { bridge: Arc::new(Mail(state)), ..make_state(true) };
        let cookie = format!("__Host-auth-session={SESSION}");
        let request =
            Request::builder().uri("/app/admin/email").header(header::HOST, HOST).header(header::COOKIE, cookie).body(Body::empty()).unwrap();
        let response = routes(app).oneshot(request).await.unwrap();
        let body = axum::body::to_bytes(response.into_body(), 65536).await.unwrap();
        assert_eq!(std::str::from_utf8(&body).unwrap().contains("cannot send sign-in emails"), warns);
    }
}

/// The page and the settings list describe the firm mail setting itself, with Sign off.
#[tokio::test]
async fn email_page_shows_firm_mail_without_sign() {
    use linchpin_sendmail::{FirmMail, MailSource};
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.json");
    let write = |text: &str| {
        std::fs::write(&path, text).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    };
    let app = AppState { mail: Some(Arc::new(FirmMail::sign(MailSource::File(path.clone())))), ..make_state(true) };
    assert!(app.sign.is_none());
    // The same running application follows the file.
    let (program, off) = (r#"{"executable":"/usr/sbin/sendmail"}"#, "\"disabled\"");
    let password = dir.path().join("synthetic-password-file");
    std::fs::write(&password, "synthetic").unwrap();
    std::fs::set_permissions(&password, std::fs::Permissions::from_mode(0o600)).unwrap();
    let smtp = serde_json::json!({ "smtp": {
        "host": "smtp.example.invalid", "port": 2525, "tls": "starttls", "from": "mail@example.invalid",
        "username": "synthetic-user", "password_file": password,
    } })
    .to_string();
    for (setting, path, text) in [
        (off, "/app/admin/email", "Firm mail is not configured."),
        (off, "/app/admin/email", "<div data-auth-mail><p><a href=\"/mail\">Set up email</a></p></div><script src=\"/auth.js\" defer></script>"),
        (program, "/app/admin/email", "The server operator controls email"),
        (&smtp, "/app/admin/email", "<dd>smtp.example.invalid</dd><dt>Port</dt><dd>2525</dd><dt>Security</dt><dd>STARTTLS</dd>"),
        (&smtp, "/app/admin/email", "<dt>Sender</dt><dd>mail@example.invalid</dd>"),
        (&smtp, "/app/admin/email", "<summary>Change email server</summary><div data-auth-mail>"),
        (&smtp, "/app/admin/email?done=email", "Email is changed."),
        (&smtp, "/app/admin/email?done=email-no-notice", "Tell them about the change."),
        ("not a setting", "/app/admin/email", "cannot read the mail setting"),
        (&smtp, "/app/admin", "Firm mail configured"),
        (off, "/app/admin", "Firm mail not configured"),
    ] {
        write(setting);
        let cookie = format!("__Host-auth-session={SESSION}");
        let request = Request::builder().uri(path).header(header::HOST, HOST).header(header::COOKIE, cookie).body(Body::empty()).unwrap();
        let response = routes(app.clone()).oneshot(request).await.unwrap();
        let body = axum::body::to_bytes(response.into_body(), 65536).await.unwrap();
        let body = std::str::from_utf8(&body).unwrap();
        assert!(body.contains(text), "{path} {text}");
        assert!(!body.contains("synthetic-"), "the page shows the user name or the password file");
    }
}

/// Configured Sign serves the workspace page and the module; the page uploads nothing.
#[tokio::test]
async fn sign_configured_serves_workspace_and_module() {
    let state = || sign_relay::state(Ok(Reply { status: 200, body: b"{}".to_vec() })).0;
    let cookie = format!("__Host-auth-session={SESSION}");
    let b = Request::builder().uri("/app/sign").header(header::HOST, HOST).header(header::COOKIE, &cookie);
    let r = routes(state()).oneshot(b.body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let body = String::from_utf8(axum::body::to_bytes(r.into_body(), 65536).await.unwrap().to_vec()).unwrap();
    assert!(body.contains("id=\"sign-file\"") && body.contains("/app/sign/boot.js"));
    assert!(body.contains(">Loading Sign…</p>\n<noscript><p>Sign needs JavaScript"));
    // #278: new element IDs the WASM module requires.
    for id in [
        "sign-overlay",
        "sign-recip-open",
        "sign-recip-form",
        "sign-recip-add",
        "sign-recip-cancel",
        "sign-recip-list",
        "sign-field-kind",
        "sign-field-recip",
        "sign-field-add",
        "sign-selected",
        "sign-selected-recip",
        "sign-field-delete",
        "sign-pkg-title",
        "sign-pkg-message",
        "sign-pkg-order",
        "sign-recip-error",
    ] {
        assert!(body.contains(&format!("id=\"{id}\"")), "missing id={id}");
    }
    let at = |needle: &str| body.find(needle).unwrap_or_else(|| panic!("missing {needle}"));
    assert!(at("<summary>Request</summary>") < at("<summary>Document</summary>"));
    assert!(at("<summary>Document</summary>") < at("id=\"sign-thumbnails\""));
    // Actions are in the workspace header and Review is a workspace step; Tools holds only field tools.
    assert!(at("id=\"sign-save\"") < at("id=\"sign-send\"") && at("id=\"sign-send\"") < at("id=\"sign-reviewed\""));
    assert!(at("id=\"sign-reviewed\"") < at("id=\"sign-viewer\"") && at("id=\"sign-viewer\"") < at("id=\"sign-field-editor\""));
    assert!(!body.contains("<summary>Review</summary>"));
    assert!(!body.contains("id=\"sign-drafts\"") && !body.contains("id=\"sign-records\""), "saved work is listed on its own pages");
    assert!(body.contains("data-workspace-name=\"Sign\"") && !body.contains("<summary>Drafts</summary>"));
    assert!(body.contains("role=\"group\" aria-label=\"Field placement canvas\"") && !body.contains("role=\"application\""));
    assert!(!body.contains("not available yet"));

    for (path, kind) in [
        ("/app/sign/boot.js", "text/javascript"),
        ("/app/sign/sign_bg.wasm", "application/wasm"),
        ("/app/sign/worker-client.js", "text/javascript"),
        ("/app/sign/page-worker.js", "text/javascript"),
    ] {
        let r = routes(state()).oneshot(Request::builder().uri(path).header(header::HOST, HOST).body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(r.status(), StatusCode::OK, "{path}");
        assert!(r.headers()[header::CONTENT_TYPE].to_str().unwrap().starts_with(kind), "{path}");
    }
    let r =
        routes(state()).oneshot(Request::builder().uri("/app/sign/boot.js").header(header::HOST, HOST).body(Body::empty()).unwrap()).await.unwrap();
    let boot = String::from_utf8(axum::body::to_bytes(r.into_body(), 65536).await.unwrap().to_vec()).unwrap();
    assert!(boot.contains("worker-client.js") && boot.contains("globalThis[app + 'Worker']"));
    // Unconfigured: no module, wrong host refused.
    let r = routes(make_state(true))
        .oneshot(Request::builder().uri("/app/sign/sign.js").header(header::HOST, HOST).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
    let r = routes(state())
        .oneshot(Request::builder().uri("/app/sign/sign.js").header(header::HOST, "evil.example").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::MISDIRECTED_REQUEST);
}

#[tokio::test]
async fn share_frame_requires_session() {
    let (s, _) = req(false, "/app/share", Some(HOST), None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn icons_served_without_session() {
    for path in ["/app/icon-192.png", "/app/icon-512.png", "/app/shell.css", "/app/shell.js", "/app/offline"] {
        let (s, h) = req(false, path, Some(HOST), None).await;
        assert_eq!(s, StatusCode::OK, "path {path}");
        let ct = h[header::CONTENT_TYPE].to_str().unwrap();
        let ok = match path {
            p if p.ends_with(".png") => ct.contains("image/png"),
            p if p.ends_with(".css") => ct.contains("text/css"),
            p if p.ends_with(".js") => ct.contains("javascript"),
            _ => ct.contains("text/html"),
        };
        assert!(ok, "wrong Content-Type {ct} for {path}");
    }
}

// ── font routes ───────────────────────────────────────────────────────────────

#[tokio::test]
async fn font_routes_serve_woff2_with_correct_hash() {
    let provenance: serde_json::Value =
        serde_json::from_str(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../linchpin/plans/prototypes/current/font-provenance.json")))
            .expect("font-provenance.json must be valid JSON");
    let assets = provenance["assets"].as_array().expect("assets array");
    for asset in assets {
        let file = asset["file"].as_str().unwrap();
        let expected = asset["sha256"].as_str().unwrap();
        let path = format!("/app/fonts/{file}");
        let r =
            routes(make_state(false)).oneshot(Request::builder().uri(&path).header(header::HOST, HOST).body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(r.status(), StatusCode::OK, "path {path}");
        let ct = r.headers()[header::CONTENT_TYPE].to_str().unwrap();
        assert!(ct.contains("font/woff2"), "wrong Content-Type {ct} for {path}");
        let body = axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap();
        use sha2::Digest;
        let got = sha2::Sha256::digest(&body);
        let got_hex: String = got.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(got_hex, expected, "SHA-256 mismatch for {file}");
        // Wrong host must still be 421.
        let (s, _) = req(false, &path, Some("evil.example"), None).await;
        assert_eq!(s, StatusCode::MISDIRECTED_REQUEST, "font {file} wrong host must be 421");
    }
}

// ── #277: plan and usage, receipt activation ──────────────────────────────────

/// A stub plan exchange: `read` returns a minimal valid snapshot; `activate`
/// returns `Denied` for Share and `Ok` for Sign.
struct StubPlan;
impl PlanExchange for StubPlan {
    fn read(&self, product: PlanProduct, _session: Secret) -> Result<PlanSnapshot, PlanBridgeError> {
        Ok(PlanSnapshot {
            plan: linchpin_auth_client::plan::PlanKind::Free,
            used: 2,
            limit: matches!(product, PlanProduct::Sign).then_some(10),
            remaining: matches!(product, PlanProduct::Sign).then_some(8),
            resets_at: 9_999_999_999,
            observed_at: 1_000_000,
            entitlement_expires_at: None,
            modules: None,
        })
    }
    fn activate(&self, product: PlanProduct, _session: Secret, _receipt: &str) -> Result<PlanSnapshot, PlanBridgeError> {
        match product {
            PlanProduct::Sign => self.read(product, Secret::from_string("x".repeat(64))),
            PlanProduct::Share => Err(PlanBridgeError::Denied),
        }
    }
    fn admit_activation(&self, _product: PlanProduct, _session: Secret) -> Result<(), PlanBridgeError> {
        Ok(())
    }
}

#[tokio::test]
async fn onboarding_requires_an_admin_session_and_lists_setup_destinations() {
    let path = "/app/admin/onboarding";
    let cookie = format!("__Host-auth-session={SESSION}");
    assert_eq!(req(true, path, Some(HOST), None).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(req(true, path, Some("wrong.example"), Some(&cookie)).await.0, StatusCode::MISDIRECTED_REQUEST);

    let request = || Request::builder().uri(path).header(header::HOST, HOST).header(header::COOKIE, &cookie).body(Body::empty()).unwrap();
    assert_eq!(routes(make_staff_state()).oneshot(request()).await.unwrap().status(), StatusCode::FORBIDDEN);
    let response = routes(make_state(true)).oneshot(request()).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), 65536).await.unwrap();
    let body = std::str::from_utf8(&body).unwrap();
    let (_, checklist) = body.split_once("aria-label=\"Firm setup checklist\">").expect("named firm setup checklist");
    let (steps, optional) = checklist.split_once("</ol>").expect("closed checklist");
    // Each step with its state, and the one that is open. Email comes before People: a new person signs in with an emailed code.
    let read = |list: &str| -> Vec<(String, String, bool)> {
        let summaries = list.split("<details class=\"setup-step\"").skip(1);
        summaries
            .map(|step| {
                let (tag, rest) = step.split_once("<summary><span class=\"grow\">").unwrap();
                let (title, rest) = rest.split_once("</span>").unwrap();
                let state = rest.split_once("</summary>").unwrap().0;
                let state = ["Done", "Not set up", "Needs attention", "Unavailable", "Configured"]
                    .into_iter()
                    .find(|name| state.contains(name))
                    .unwrap_or_default();
                (title.to_owned(), state.to_owned(), tag.contains(" open"))
            })
            .collect()
    };
    let row = |title: &str, state: &str, open: bool| (title.to_owned(), state.to_owned(), open);
    assert_eq!(
        read(steps),
        [
            row("Firm details", "Not set up", true),
            row("Email", "Not set up", false),
            row("People", "Unavailable", false),
            row("Sharing", "Not set up", false)
        ]
    );
    assert_eq!(read(optional), ["Signing", "Plugins", "Recording"].map(|title| row(title, "Not set up", false)));
    assert!(!checklist.contains("<form") && !checklist.contains("data-auth-mail"));
    assert!(body.contains("0 of 4 steps done"));
    assert!(body.contains("It does not confirm that a service works."), "configuration must not look like verification");
    assert!(body.contains("href=\"/app/admin/onboarding\" aria-current=\"page\""), "the checklist must keep the settings navigation");
    let admin = routes(make_state(true))
        .oneshot(Request::builder().uri("/app/admin").header(header::HOST, HOST).header(header::COOKIE, &cookie).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let body = axum::body::to_bytes(admin.into_body(), 65536).await.unwrap();
    assert!(std::str::from_utf8(&body).unwrap().contains("href=\"/app/admin/onboarding\""));
}

#[tokio::test]
async fn admin_unconfigured_shows_unavailable() {
    let cookie = format!("__Host-auth-session={SESSION}");
    let (s, _) = req(true, "/app/admin", Some(HOST), Some(&cookie)).await;
    assert_eq!(s, StatusCode::OK); // page renders, says "not configured"
}

#[tokio::test]
async fn admin_plan_read_ok() {
    let cookie = format!("__Host-auth-session={SESSION}");
    let state = make_state_with_plan(true, Arc::new(StubPlan));
    let b = Request::builder().uri("/app/admin/plan").header(header::HOST, HOST).header(header::COOKIE, &cookie);
    let r = routes(state).oneshot(b.body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let body = axum::body::to_bytes(r.into_body(), 65536).await.unwrap();
    let text = std::str::from_utf8(&body).unwrap();
    assert!(text.contains("Sign"), "Sign section missing");
    assert!(text.contains("Share"), "Share section missing");
    assert!(text.contains("Free"), "plan kind missing");
    assert!(text.contains("<h1>Plan and usage</h1>"), "plan heading missing");
    assert!(
        text.contains("href=\"/app/admin/plan\" aria-current=\"page\"") || text.contains("href=\"/app/admin/plan\" aria-current"),
        "plan nav current missing"
    );
    assert!(text.contains("<h2 id=\"h-licence\">Licence</h2>"), "Licence section missing");
}

#[tokio::test]
async fn admin_settings_directory_groups_all_destinations() {
    let cookie = || format!("__Host-auth-session={SESSION}");
    let get = |state: axum::Router, path: &'static str, nav: bool, cookie: String| async move {
        let mut req = Request::builder().uri(path).header(header::HOST, HOST).header(header::COOKIE, &cookie);
        if nav {
            req = req.header("x-linchpin-navigation", "1");
        }
        let r = state.oneshot(req.body(Body::empty()).unwrap()).await.unwrap();
        (r.status(), r.headers().clone(), String::from_utf8(axum::body::to_bytes(r.into_body(), 65536).await.unwrap().to_vec()).unwrap())
    };
    let (status, _, text) = get(routes(make_state(true)), "/app/admin", false, cookie()).await;
    assert_eq!(status, StatusCode::OK);
    assert!(text.contains("<h1>Settings</h1>"));
    assert!(!text.contains("<form"), "directory landing must have no inline editable forms");
    // Links grouped under their headings, in order.
    assert_eq!(text.matches("href=\"/app/admin/onboarding\" data-settings-destination").count(), 1);
    let groups: [(&str, &[&str]); 3] = [
        ("<h2 id=\"h-settings-firm\">Firm and access</h2>", &["/app/admin/firm", "/app/admin/people", "/app/admin/email"]),
        (
            "<h2 id=\"h-settings-tools\">Tools and integrations</h2>",
            &["/app/admin/signing", "/app/admin/sharing", "/app/admin/recording", "/app/admin/plugins", "/app/admin/ai"],
        ),
        ("<h2 id=\"h-settings-plan\">Plan and operations</h2>", &["/app/admin/plan", "/app/admin/system"]),
    ];
    let mut last = 0;
    for (i, (heading, hrefs)) in groups.iter().enumerate() {
        let pos = text.find(heading).unwrap_or_else(|| panic!("missing heading {heading}"));
        assert!(pos > last, "heading order wrong for {heading}");
        last = pos;
        // Bound to the next group heading (or end of body for the last group)
        // so a link in the wrong group fails.
        let end = groups.get(i + 1).and_then(|(next, _)| text[pos + 1..].find(next)).map(|off| pos + 1 + off).unwrap_or(text.len());
        let section = &text[pos..end];
        for href in *hrefs {
            assert!(section.contains(&format!("href=\"{href}\" data-settings-destination")), "group {heading} missing {href}");
            // Each target is reachable and admin-gated. People is the only
            // target that may be SERVICE_UNAVAILABLE (unconfigured members).
            let (s, _, _) = get(routes(make_state(true)), href, false, cookie()).await;
            let expected = if href == &"/app/admin/people" { StatusCode::SERVICE_UNAVAILABLE } else { StatusCode::OK };
            assert_eq!(s, expected, "admin target {href}");
            let (s, _, _) = get(routes(make_staff_state()), href, false, cookie()).await;
            assert_eq!(s, StatusCode::FORBIDDEN, "staff target {href}");
        }
    }
    // There is no Audit page until it has records to show.
    assert!(!text.contains("/app/admin/audit") && !text.contains("All settings"));
    let (status, _, _) = get(routes(make_state(true)), "/app/admin/audit", false, cookie()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(text.contains(
        "<li><a href=\"/app/admin/plugins\" data-settings-destination>Manage plugins</a> <span class=\"status\">Not configured</span></li>"
    ));
    assert!(text.contains("Plan not configured"), "local-config status (s.plan) expected");
    // Without a store the firm page says so; nav marks the real Plan route.
    let (_, _, firm) = get(routes(make_state(true)), "/app/admin/firm", false, cookie()).await;
    assert!(firm.contains("Firm settings are not configured on this server.") && !firm.contains("/app/admin/firm/save"));
    let (_, _, plan) = get(routes(make_state(true)), "/app/admin/plan", false, cookie()).await;
    assert!(plan.contains("<h1>Plan and usage</h1>"));
    assert!(plan.contains("href=\"/app/admin/plan\" aria-current=\"page\""));
    // /app/settings renders the same directory for admins under shell navigation
    // (fetch redirect:error), with the session-tag header; staff see only personal settings.
    let (status, headers, settings) = get(routes(make_state(true)), "/app/settings", true, cookie()).await;
    assert_eq!(status, StatusCode::OK);
    assert!(settings.contains("<h1>Settings</h1>") && settings.contains("Firm and access"));
    assert!(headers.contains_key("x-linchpin-session-tag"), "navigation request must get session tag");
    assert_eq!(settings.matches("aria-current").count(), 1, "/app/settings must mark exactly one current link");
    assert!(settings.contains("href=\"/app/settings\" aria-current=\"page\""), "rail Settings is current on the alias");
    let (_, _, admin_page) = get(routes(make_state(true)), "/app/admin", false, cookie()).await;
    assert_eq!(admin_page.matches("aria-current").count(), 1, "/app/admin must mark exactly one current link");
    assert!(admin_page.contains("href=\"/app/settings\" aria-current=\"page\""));
    let (status, _, staff) = get(routes(make_staff_state()), "/app/settings", true, cookie()).await;
    assert_eq!(status, StatusCode::OK);
    assert!(staff.contains("Workspace settings are not available yet."));
}

#[tokio::test]
async fn admin_sections_require_admin() {
    let cookie = format!("__Host-auth-session={SESSION}");
    let paths = ["/app/admin/signing", "/app/admin/sharing", "/app/admin/email", "/app/admin/ai", "/app/admin/system"];
    for path in paths {
        let r = routes(make_state(true))
            .oneshot(Request::builder().uri(path).header(header::HOST, HOST).header(header::COOKIE, &cookie).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK, "admin on {path}");
        let body = String::from_utf8(axum::body::to_bytes(r.into_body(), 65536).await.unwrap().to_vec()).unwrap();
        let main = body.split_once("<main").unwrap().1;
        assert!(body.contains("<nav aria-label=\"Admin sections\">") && !main.contains("Admin sections"), "sections in the rail on {path}");
        assert!(body.contains("href=\"/app/settings\" class=\"rail-active\""), "Settings stays marked on {path}");
        let groups: Vec<_> =
            ["id=\"rail-firm\"", "/app/admin/people", "id=\"rail-tools\"", "/app/admin/plugins", "id=\"rail-plan\"", "/app/admin/plan"]
                .iter()
                .map(|part| body.find(part).unwrap())
                .collect();
        assert!(groups.windows(2).all(|pair| pair[0] < pair[1]), "the places are in the groups of the Settings page on {path}");
        assert!(body.contains(&format!("href=\"{path}\" aria-current=\"page\"")), "{path}");
        for other in paths {
            assert!(body.contains(&format!("href=\"{other}\"")), "nav link {other} on {path}");
        }
        let r = routes(make_staff_state())
            .oneshot(Request::builder().uri(path).header(header::HOST, HOST).header(header::COOKIE, &cookie).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::FORBIDDEN, "staff on {path}");
        let r =
            routes(make_state(false)).oneshot(Request::builder().uri(path).header(header::HOST, HOST).body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED, "no session on {path}");
    }
}

#[tokio::test]
async fn admin_sections_show_truthful_states() {
    let cookie = format!("__Host-auth-session={SESSION}");
    let get = |path: &'static str| {
        let cookie = cookie.clone();
        async move {
            let r = routes(make_state(true))
                .oneshot(Request::builder().uri(path).header(header::HOST, HOST).header(header::COOKIE, &cookie).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::OK, "{path}");
            String::from_utf8(axum::body::to_bytes(r.into_body(), 65536).await.unwrap().to_vec()).unwrap()
        }
    };
    let email = get("/app/admin/email").await;
    assert!(email.contains("Firm mail is not configured."));
    assert!(!email.contains("Firm mail is configured"));
    assert!(email.contains("The server operator controls email") && !email.contains("href=\"/mail\""));
    assert!(get("/app/admin/signing").await.contains("Sign is not set up on this server."));
    let sharing = get("/app/admin/sharing").await;
    assert!(sharing.contains("Share sender management is not configured"));
    assert!(sharing.contains("href=\"/app/admin/people\""));
    let system = get("/app/admin/system").await;
    assert!(system.contains("Auth TLS mode could not be checked."));
    assert!(system.contains("does not verify them"));
}

/// Counts `tls_mode` calls so a gate bypass that reaches protected reads is visible.
struct CountingBridge {
    is_admin: bool,
    tls_calls: Arc<std::sync::atomic::AtomicUsize>,
}
impl Exchange for CountingBridge {
    fn exchange(&self, _t: Secret) -> AuthResult<()> {
        Ok(())
    }
    fn exchange_identity(&self, _t: Secret) -> AuthResult<(String, bool)> {
        Ok((ADMIN_ID.to_owned(), self.is_admin))
    }
    fn tls_mode(&self) -> AuthResult<linchpin_auth_client::TlsMode> {
        self.tls_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Err(AuthError::Unavailable)
    }
}

fn counting_state(is_admin: bool, tls_calls: Arc<std::sync::atomic::AtomicUsize>) -> AppState {
    AppState {
        bridge: Arc::new(CountingBridge { is_admin, tls_calls }),
        expected_hostname: Arc::from(HOST),
        plan: None,
        share: None,
        sign: None,
        licence: None,
        firm_settings: None,
        mail: None,
        firm_reviews: Arc::default(),
        credential_checks: Default::default(),
        deployment_id: None,
        auth_installation_id: "lpa_test".into(),
        sign_installation_id: None,
        members: None,
        share_management: None,
        assistant: None,
        capture: None,
        plugins: None,
        draft: None,
        convert: None,
        finance: None,
        time: None,
    }
}

/// Counts identity exchanges so a double gate is visible.
struct CountingIdentityBridge {
    is_admin: bool,
    calls: Arc<std::sync::atomic::AtomicUsize>,
}
impl Exchange for CountingIdentityBridge {
    fn exchange(&self, _t: Secret) -> AuthResult<()> {
        Ok(())
    }
    fn exchange_identity(&self, _t: Secret) -> AuthResult<(String, bool)> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok((ADMIN_ID.to_owned(), self.is_admin))
    }
}
fn counting_identity_state(is_admin: bool, calls: Arc<std::sync::atomic::AtomicUsize>) -> AppState {
    AppState {
        bridge: Arc::new(CountingIdentityBridge { is_admin, calls }),
        expected_hostname: Arc::from(HOST),
        plan: None,
        share: None,
        sign: None,
        licence: None,
        firm_settings: None,
        mail: None,
        firm_reviews: Arc::default(),
        credential_checks: Default::default(),
        deployment_id: None,
        auth_installation_id: "lpa_test".into(),
        sign_installation_id: None,
        members: None,
        share_management: None,
        assistant: None,
        capture: None,
        plugins: None,
        draft: None,
        convert: None,
        finance: None,
        time: None,
    }
}
#[tokio::test]
async fn settings_and_admin_each_exchange_once() {
    let cookie = format!("__Host-auth-session={SESSION}");
    for (path, is_admin) in [("/app/settings", true), ("/app/admin", true), ("/app/settings", false)] {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let r = routes(counting_identity_state(is_admin, calls.clone()))
            .oneshot(Request::builder().uri(path).header(header::HOST, HOST).header(header::COOKIE, &cookie).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK, "{path}");
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1, "{path} must exchange exactly once");
    }
}

#[tokio::test]
async fn admin_sections_denied_requests_do_not_read_tls() {
    let cookie = format!("__Host-auth-session={SESSION}");
    for path in ["/app/admin/signing", "/app/admin/sharing", "/app/admin/email", "/app/admin/ai", "/app/admin/system"] {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let r = routes(counting_state(false, calls.clone()))
            .oneshot(Request::builder().uri(path).header(header::HOST, HOST).header(header::COOKIE, &cookie).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::FORBIDDEN, "staff on {path}");
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0, "staff read TLS on {path}");
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let r = routes(counting_state(true, calls.clone()))
            .oneshot(Request::builder().uri(path).header(header::HOST, HOST).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED, "no session on {path}");
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0, "no-session read TLS on {path}");
    }
    // Sanity: an admin System request does reach the TLS read.
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let r = routes(counting_state(true, calls.clone()))
        .oneshot(Request::builder().uri("/app/admin/system").header(header::HOST, HOST).header(header::COOKIE, &cookie).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[tokio::test]
async fn admin_requires_session() {
    let state = make_state_with_plan(false, Arc::new(StubPlan));
    let b = Request::builder().uri("/app/admin").header(header::HOST, HOST).body(Body::empty()).unwrap();
    let r = routes(state).oneshot(b).await.unwrap();
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn admin_activate_denied_returns_403() {
    let cookie = format!("__Host-auth-session={SESSION}");
    let state = make_state_with_plan(true, Arc::new(StubPlan));
    let body_str = "receipt=FAKE-RECEIPT";
    let r = routes(state)
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/app/admin/share/activate")
                .header(header::HOST, HOST)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header(header::COOKIE, &cookie)
                .body(Body::from(body_str))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn admin_activate_sign_ok() {
    let cookie = format!("__Host-auth-session={SESSION}");
    let state = make_state_with_plan(true, Arc::new(StubPlan));
    let body_str = "receipt=FAKE-RECEIPT";
    let r = routes(state)
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/app/admin/sign/activate")
                .header(header::HOST, HOST)
                .header(header::ORIGIN, ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header(header::COOKIE, &cookie)
                .body(Body::from(body_str))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
}

#[tokio::test]
async fn admin_forms_without_an_origin_are_refused() {
    const BODY: &str = "receipt=x&code=x&id=x&name=Acme&expected=&review=r&subject=S&message=M&expected_subject=S&expected_message=M";
    for path in [
        "/app/admin/sign/activate",
        "/app/admin/licence/code",
        "/app/admin/licence/check",
        "/app/admin/firm/save",
        "/app/admin/firm/lawyer/remove",
        "/app/admin/sign/invitation/review",
        "/app/admin/sign/invitation/confirm",
        "/app/admin/sign/invitation/reset",
        "/app/admin/sign/invitation/reset/confirm",
    ] {
        let mut request = form_post(path, BODY);
        request.headers_mut().remove(header::ORIGIN);
        let (status, body) = send(make_state_with_plan(true, Arc::new(StubPlan)), request).await;
        assert_eq!((status, body.as_str()), (StatusCode::FORBIDDEN, "cross-origin request refused"), "{path}");
    }
}

#[tokio::test]
async fn admin_activate_cross_origin_is_refused() {
    let cookie = format!("__Host-auth-session={SESSION}");
    let r = routes(make_state_with_plan(true, Arc::new(StubPlan)))
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/app/admin/sign/activate")
                .header(header::HOST, HOST)
                .header(header::ORIGIN, "https://evil.example")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header(header::COOKIE, &cookie)
                .body(Body::from("receipt=x"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn admin_activate_never_echoes_receipt() {
    let cookie = format!("__Host-auth-session={SESSION}");
    let r = routes(make_state_with_plan(true, Arc::new(StubPlan)))
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/app/admin/sign/activate")
                .header(header::HOST, HOST)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header(header::COOKIE, &cookie)
                .body(Body::from("receipt=SECRET-RECEIPT-VALUE"))
                .unwrap(),
        )
        .await
        .unwrap();
    let body = axum::body::to_bytes(r.into_body(), 65536).await.unwrap();
    assert!(!std::str::from_utf8(&body).unwrap().contains("SECRET-RECEIPT-VALUE"));
}

#[tokio::test]
async fn admin_activate_unknown_product_is_404() {
    let cookie = format!("__Host-auth-session={SESSION}");
    let state = make_state_with_plan(true, Arc::new(StubPlan));
    let r = routes(state)
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/app/admin/unknown/activate")
                .header(header::HOST, HOST)
                .header(header::ORIGIN, ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header(header::COOKIE, &cookie)
                .body(Body::from("receipt=x"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
}

// ── browser Share proxy (#279) ───────────────────────────────────────────────

use linchpin_app::{
    router::ShareState,
    share::{ForwardError, Method, ModuleFile, ModuleFiles, Reply, ShareExchange, ShareForward, Upstream},
};
use std::sync::Mutex;

const SHARE_ID: &str = "AAAAAAAAAAAAAAAAAAAAAA";
const TOKEN: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
const ORIGIN: &str = "https://firm.example.ts.net";

fn set_firm_name(store: &linchpin_app::firm_settings::FirmSettingsStore, name: &str) {
    store.update(|settings| linchpin_app::firm_settings::FirmSettings { firm_name: Some(name.into()), ..settings }).unwrap();
}

/// The files of a Share or Sign module.
fn module_files(js: &str) -> ModuleFiles {
    ModuleFiles { js: ModuleFile::new(js.into()).unwrap(), wasm: ModuleFile::new(b"\0asm".to_vec()).unwrap() }
}

/// Auth stub: `Ok` returns the delegated token; `Err` maps to the given error.
struct ShareAuth(Mutex<Option<AuthError>>);
impl ShareExchange for ShareAuth {
    fn delegate(&self, _s: Secret) -> AuthResult<Secret> {
        match self.0.lock().unwrap().take() {
            Some(e) => Err(e),
            None => Ok(Secret::from_string(TOKEN.to_owned())),
        }
    }
}

/// Forward stub: records calls and answers with a fixed result.
struct ShareUp {
    calls: Mutex<Vec<(Method, String, String)>>,
    answer: Mutex<Option<Result<Reply, ForwardError>>>,
}
impl ShareForward for ShareUp {
    fn forward(&self, r: Upstream) -> Result<Reply, ForwardError> {
        self.calls.lock().unwrap().push((r.method, r.path, r.bearer));
        self.answer.lock().unwrap().take().unwrap_or(Err(ForwardError::NotSent))
    }
}

fn share_state(auth: Option<AuthError>, answer: Result<Reply, ForwardError>, with_share: bool) -> (AppState, Arc<ShareUp>) {
    let up = Arc::new(ShareUp { calls: Mutex::new(vec![]), answer: Mutex::new(Some(answer)) });
    let share = with_share.then(|| {
        Arc::new(ShareState {
            exchange: Arc::new(ShareAuth(Mutex::new(auth))),
            forward: up.clone(),
            public_origin: "https://share.firm.example".into(),
            files: Arc::new(module_files("js")),
        })
    });
    let state = AppState {
        bridge: Arc::new(Stub(true)),
        expected_hostname: Arc::from(HOST),
        plan: None,
        share,
        sign: None,
        licence: None,
        firm_settings: None,
        mail: None,
        firm_reviews: Arc::default(),
        credential_checks: Default::default(),
        deployment_id: None,
        auth_installation_id: "lpa_test".into(),
        sign_installation_id: None,
        members: None,
        share_management: None,
        assistant: None,
        capture: None,
        plugins: None,
        draft: None,
        convert: None,
        finance: None,
        time: None,
    };
    (state, up)
}

fn post(uri: &str, ctype: &str, body: &'static [u8]) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header(header::HOST, HOST)
        .header(header::ORIGIN, ORIGIN)
        .header(header::CONTENT_TYPE, ctype)
        .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
        .body(Body::from(body))
        .unwrap()
}

async fn send(state: AppState, r: Request<Body>) -> (StatusCode, String) {
    let res = routes(state).oneshot(r).await.unwrap();
    let s = res.status();
    let b = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
    (s, String::from_utf8_lossy(&b).into_owned())
}

const CREATE: &str = "/app/share/api/shares";
const JSON: &str = "application/json";

#[tokio::test]
async fn proxy_refuses_missing_or_wrong_origin_without_upstream() {
    let (state, up) = share_state(None, Ok(Reply { status: 201, body: vec![] }), true);
    let no_origin = Request::builder()
        .method("POST")
        .uri(CREATE)
        .header(header::HOST, HOST)
        .header(header::CONTENT_TYPE, JSON)
        .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
        .body(Body::from("{}"))
        .unwrap();
    let (s, _) = send(state, no_origin).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (state, up2) = share_state(None, Ok(Reply { status: 201, body: vec![] }), true);
    let bad = Request::builder()
        .method("POST")
        .uri(CREATE)
        .header(header::HOST, HOST)
        .header(header::ORIGIN, "https://evil.example")
        .header(header::CONTENT_TYPE, JSON)
        .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
        .body(Body::from("{}"))
        .unwrap();
    let (s, body) = send(state, bad).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    assert!(body.contains("forbidden_origin"));
    assert!(up.calls.lock().unwrap().is_empty() && up2.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn proxy_without_cookie_is_401_and_no_upstream() {
    let (state, up) = share_state(None, Ok(Reply { status: 201, body: vec![] }), true);
    let r = Request::builder()
        .method("POST")
        .uri(CREATE)
        .header(header::HOST, HOST)
        .header(header::ORIGIN, ORIGIN)
        .header(header::CONTENT_TYPE, JSON)
        .body(Body::from("{}"))
        .unwrap();
    let (s, body) = send(state, r).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    assert!(body.contains("signed_out"));
    assert!(up.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn proxy_auth_rejected_is_401_signed_out() {
    let (state, up) = share_state(Some(AuthError::Rejected), Ok(Reply { status: 201, body: vec![] }), true);
    let (s, body) = send(state, post(CREATE, JSON, b"{}")).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    assert!(body.contains("signed_out"));
    assert!(up.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn signed_out_page_has_explicit_login_and_no_auto_redirect() {
    let (state, _) = share_state(None, Ok(Reply { status: 201, body: vec![] }), true);
    let r = Request::builder().uri("/app/share").header(header::HOST, HOST).body(Body::empty()).unwrap();
    let res = routes(state).oneshot(r).await.unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    assert!(res.headers().get(header::REFRESH).is_none());
    let body = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
    let body = String::from_utf8_lossy(&body);
    assert!(body.contains("href=\"/login?next=/app/\">Sign in</a>"));
}

#[tokio::test]
async fn proxy_auth_unavailable_is_503_disconnected() {
    let (state, up) = share_state(Some(AuthError::Unavailable), Ok(Reply { status: 201, body: vec![] }), true);
    let (s, body) = send(state, post(CREATE, JSON, b"{}")).await;
    assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE);
    assert!(body.contains("disconnected"));
    assert!(up.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn proxy_bad_id_or_index_is_400_without_upstream() {
    let (state, up) = share_state(None, Ok(Reply { status: 204, body: vec![] }), true);
    let bad_id = "/app/share/api/shares/short/objects/0/parts/0";
    let (s, body) = send(
        state,
        Request::builder()
            .method("PUT")
            .uri(bad_id)
            .header(header::HOST, HOST)
            .header(header::ORIGIN, ORIGIN)
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
            .body(Body::from(vec![0u8; 4]))
            .unwrap(),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(body.contains("invalid_request"));
    let (state, _) = share_state(None, Ok(Reply { status: 204, body: vec![] }), true);
    let bad_part = format!("/app/share/api/shares/{SHARE_ID}/objects/0/parts/abc");
    let (s, _) = send(
        state,
        Request::builder()
            .method("PUT")
            .uri(&bad_part)
            .header(header::HOST, HOST)
            .header(header::ORIGIN, ORIGIN)
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
            .body(Body::from(vec![0u8; 4]))
            .unwrap(),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(up.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn proxy_wrong_media_type_is_415() {
    let (state, up) = share_state(None, Ok(Reply { status: 201, body: vec![] }), true);
    let (s, body) = send(state, post(CREATE, "text/plain", b"{}")).await;
    assert_eq!(s, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert!(body.contains("unsupported_media_type"));
    assert!(up.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn proxy_oversized_part_is_413_without_upstream() {
    let (state, up) = share_state(None, Ok(Reply { status: 204, body: vec![] }), true);
    let uri = format!("/app/share/api/shares/{SHARE_ID}/objects/0/parts/0");
    let big = vec![0u8; 8_325_105];
    let (s, body) = send(
        state,
        Request::builder()
            .method("PUT")
            .uri(&uri)
            .header(header::HOST, HOST)
            .header(header::ORIGIN, ORIGIN)
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
            .body(Body::from(big))
            .unwrap(),
    )
    .await;
    assert_eq!(s, StatusCode::PAYLOAD_TOO_LARGE);
    assert!(body.contains("too_large"));
    assert!(up.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn proxy_passes_share_429_through() {
    let body = br#"{"error":"allowance_exceeded"}"#.to_vec();
    let (state, up) = share_state(None, Ok(Reply { status: 429, body: body.clone() }), true);
    let (s, out) = send(state, post(CREATE, JSON, b"{}")).await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(out.as_bytes(), body.as_slice());
    assert_eq!(up.calls.lock().unwrap()[0].1, "/staff/v1/shares");
}

#[tokio::test]
async fn proxy_passes_create_201_through() {
    let body = br#"{"id":"AAAAAAAAAAAAAAAAAAAAAA"}"#.to_vec();
    let (state, _) = share_state(None, Ok(Reply { status: 201, body: body.clone() }), true);
    let (s, out) = send(state, post(CREATE, JSON, b"{}")).await;
    assert_eq!(s, StatusCode::CREATED);
    assert_eq!(out.as_bytes(), body.as_slice());
}

#[tokio::test]
async fn proxy_connect_failure_is_503_and_post_send_failure_is_504() {
    let (state, _) = share_state(None, Err(ForwardError::NotSent), true);
    let (s, body) = send(state, post(CREATE, JSON, b"{}")).await;
    assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE);
    assert!(body.contains("service_unavailable"));
    let (state, _) = share_state(None, Err(ForwardError::Unknown), true);
    let (s, body) = send(state, post(CREATE, JSON, b"{}")).await;
    assert_eq!(s, StatusCode::GATEWAY_TIMEOUT);
    assert!(body.contains("outcome_unknown"));
}

#[tokio::test]
async fn proxy_never_exposes_delegated_token() {
    let (state, _) = share_state(None, Ok(Reply { status: 201, body: b"{}".to_vec() }), true);
    let res = routes(state).oneshot(post(CREATE, JSON, b"{}")).await.unwrap();
    let mut all = String::new();
    for (k, v) in res.headers() {
        all.push_str(k.as_str());
        all.push_str(v.to_str().unwrap_or(""));
    }
    let b = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
    all.push_str(&String::from_utf8_lossy(&b));
    assert!(!all.contains(TOKEN));
}

#[tokio::test]
async fn share_page_composes_ids_only_when_configured() {
    let (on, _) = share_state(None, Ok(Reply { status: 201, body: vec![] }), true);
    let (s, body) = send(
        on,
        Request::builder()
            .uri("/app/share")
            .header(header::HOST, HOST)
            .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert!(body.contains("id=\"share-compose\"") && body.contains("data-public-origin=\"https://share.firm.example\""));
    assert!(
        body.contains("data-share-drop")
            && body.contains("id=\"share-files\" multiple aria-describedby=\"share-files-replace\"")
            && body.contains("for=\"share-files\"")
    );
    // One view on the left has the files, the message and the link settings. The workspace holds the draft,
    // review and result steps.
    assert_eq!(body.matches("<details").count(), 1);
    let at = |id: &str| body.find(&format!("id=\"{id}\"")).unwrap();
    assert!(at("share-file-list") < at("share-add-files") && at("share-add-files") < at("share-note") && at("share-note") < at("share-expiry"));
    assert!(at("share-expiry") < at("share-review") && at("share-review") < at("share-draft"));
    assert!(at("share-draft") < at("share-reviewed") && at("share-reviewed") < at("share-result"));
    assert!(!body.contains("product-tools") && !body.contains("share-sent-list"), "no right panel, and Sent is its own page");
    assert!(body.contains("<a href=\"/app/share/sent\">Sent</a>"));
    assert!(body.contains("aria-label=\"Share workspace\"") && body.contains("data-workspace-name=\"Share\""));
    assert!(!body.contains("share-open-review") && body.matches("id=\"share-review\"").count() == 1);
    assert!(body.contains("aria-label=\"QR code for the recipient link\"") && body.contains("Send the password separately."));
    // Two controls add files: one that starts a share, and one for a share that has files.
    assert_eq!(body.matches("type=\"file\"").count(), 2);
    assert!(!body.contains(">Add files</button>"));
    assert!(at("share-copy-link") < at("share-qr") && at("share-qr") < at("share-password-row"));
    assert!(body.contains("<option value=\"3600\">1 hour</option><option value=\"86400\">1 day</option><option value=\"604800\" selected>7 days</option><option value=\"2592000\">30 days</option>"));
    assert!(body.contains("<meta name=\"theme-color\" content=\"#f4f6f8\">"));
    assert!(body.contains("<meta name=\"theme-color\" content=\"#14181d\" media=\"(prefers-color-scheme: dark)\">"));
    assert!(body.contains("You haven't copied the link. It can't be shown again. Leave anyway?"));
    assert!(at("share-leave") < at("share-leave-yes") && at("share-leave-yes") < at("share-leave-no"));
    let (off, _) = share_state(None, Ok(Reply { status: 201, body: vec![] }), false);
    let (_, body) = send(
        off,
        Request::builder()
            .uri("/app/share")
            .header(header::HOST, HOST)
            .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert!(body.contains("not available yet") && !body.contains("share-compose"));
}

#[test]
fn shell_drop_reuses_file_input_change_path() {
    let js = include_str!("../../assets/shell.js");
    for event in ["dragenter", "dragover", "dragleave", "drop"] {
        assert!(js.contains(&format!("dropZone.addEventListener('{event}'")), "{event} not wired");
    }
    assert!(js.contains("files.files = event.dataTransfer.files"));
    assert!(js.contains("files.dispatchEvent(new Event('change'"));
}

#[tokio::test]
async fn module_assets_are_404_when_unconfigured() {
    let (state, _) = share_state(None, Ok(Reply { status: 201, body: vec![] }), false);
    let (s, _) = send(state, Request::builder().uri("/app/share/share.js").header(header::HOST, HOST).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn module_assets_served_without_session_when_configured() {
    let (state, _) = share_state(None, Ok(Reply { status: 201, body: vec![] }), true);
    let (s, h) = send(state.clone(), Request::builder().uri("/app/share/boot.js").header(header::HOST, HOST).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::OK);
    assert!(h.contains("await module.default("));
    let res = routes(state)
        .oneshot(Request::builder().uri("/app/share/share_bg.wasm").header(header::HOST, HOST).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers()[header::CONTENT_TYPE], "application/wasm");
}

/// A module file is compressed for a browser that accepts it, and is not sent again until it changes.
#[tokio::test]
async fn module_files_are_compressed_and_not_sent_again() {
    let (share, _) = share_state(None, Ok(Reply { status: 201, body: vec![] }), true);
    let sign = sign_relay::state(Ok(Reply { status: 200, body: b"{}".to_vec() })).0;
    for (state, path, content) in [
        (&share, "/app/share/share.js", &b"js"[..]),
        (&share, "/app/share/share_bg.wasm", b"\0asm"),
        (&sign, "/app/sign/sign.js", b"js"),
        (&sign, "/app/sign/sign_bg.wasm", b"\0asm"),
    ] {
        let get = |name: header::HeaderName, value: String| async move {
            let request = Request::builder().uri(path).header(header::HOST, HOST).header(name, value).body(Body::empty()).unwrap();
            let r = routes(state.clone()).oneshot(request).await.unwrap();
            let (parts, body) = r.into_parts();
            (parts.status, parts.headers, axum::body::to_bytes(body, 65536).await.unwrap())
        };
        let (status, headers, body) = get(header::ACCEPT_ENCODING, "identity".into()).await;
        assert_eq!((status, &body[..], headers.get(header::CONTENT_ENCODING)), (StatusCode::OK, content, None), "{path}");
        assert_eq!((&headers[header::CACHE_CONTROL], &headers[header::VARY]), (&"no-cache".parse().unwrap(), &"accept-encoding".parse().unwrap()));
        let tag = headers[header::ETAG].to_str().unwrap().to_owned();

        let (status, headers, body) = get(header::ACCEPT_ENCODING, "br, gzip, zstd".into()).await;
        let mut plain = vec![];
        flate2::read::GzDecoder::new(&body[..]).read_to_end(&mut plain).unwrap();
        assert_eq!((status, &plain[..], &headers[header::CONTENT_ENCODING]), (StatusCode::OK, content, &"gzip".parse().unwrap()), "{path}");
        assert_eq!(headers[header::ETAG], tag);

        let (status, headers, body) = get(header::IF_NONE_MATCH, format!("\"old\", {tag}")).await;
        assert_eq!((status, body.len()), (StatusCode::NOT_MODIFIED, 0), "{path}");
        assert_eq!(headers[header::ETAG], tag);
        assert_eq!(get(header::IF_NONE_MATCH, "W/\"old\"".into()).await.0, StatusCode::OK, "{path}");
    }
}

#[tokio::test]
async fn proxy_lists_own_shares_and_returns_body() {
    let body = br#"{"shares":[]}"#.to_vec();
    let (state, up) = share_state(None, Ok(Reply { status: 200, body: body.clone() }), true);
    let r = Request::builder()
        .method("GET")
        .uri(CREATE)
        .header(header::HOST, HOST)
        .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
        .body(Body::empty())
        .unwrap();
    let (s, out) = send(state, r).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(out.as_bytes(), body.as_slice());
    let calls = up.calls.lock().unwrap();
    assert!(matches!(calls[0].0, Method::Get) && calls[0].1 == "/staff/v1/shares" && calls[0].2 == TOKEN);
}

#[tokio::test]
async fn proxy_deletes_own_share_by_id() {
    let (state, up) = share_state(None, Ok(Reply { status: 204, body: vec![] }), true);
    let uri = format!("/app/share/api/shares/{SHARE_ID}");
    let r = Request::builder()
        .method("DELETE")
        .uri(&uri)
        .header(header::HOST, HOST)
        .header(header::ORIGIN, ORIGIN)
        .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
        .body(Body::empty())
        .unwrap();
    let (s, _) = send(state, r).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let calls = up.calls.lock().unwrap();
    assert!(matches!(calls[0].0, Method::Delete) && calls[0].1 == format!("/staff/v1/shares/{SHARE_ID}"));
}

#[tokio::test]
async fn proxy_share_list_and_delete_refuse_without_session_or_wrong_host() {
    let (state, up) = share_state(None, Ok(Reply { status: 200, body: vec![] }), true);
    let no_session = Request::builder().method("GET").uri(CREATE).header(header::HOST, HOST).body(Body::empty()).unwrap();
    let (s, _) = send(state, no_session).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (state, _) = share_state(None, Ok(Reply { status: 200, body: vec![] }), true);
    let wrong_host = Request::builder()
        .method("GET")
        .uri(CREATE)
        .header(header::HOST, "evil.example")
        .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
        .body(Body::empty())
        .unwrap();
    let (s, _) = send(state, wrong_host).await;
    assert_eq!(s, StatusCode::MISDIRECTED_REQUEST);
    let (state, _) = share_state(None, Ok(Reply { status: 204, body: vec![] }), true);
    let no_session_del = Request::builder()
        .method("DELETE")
        .uri(format!("/app/share/api/shares/{SHARE_ID}"))
        .header(header::HOST, HOST)
        .header(header::ORIGIN, ORIGIN)
        .body(Body::empty())
        .unwrap();
    let (s, _) = send(state, no_session_del).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (state, _) = share_state(None, Ok(Reply { status: 204, body: vec![] }), true);
    let wrong_host_del = Request::builder()
        .method("DELETE")
        .uri(format!("/app/share/api/shares/{SHARE_ID}"))
        .header(header::HOST, "evil.example")
        .header(header::ORIGIN, ORIGIN)
        .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
        .body(Body::empty())
        .unwrap();
    let (s, _) = send(state, wrong_host_del).await;
    assert_eq!(s, StatusCode::MISDIRECTED_REQUEST);
    assert!(up.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn proxy_delete_rejects_bad_id_without_upstream() {
    let (state, up) = share_state(None, Ok(Reply { status: 204, body: vec![] }), true);
    let r = Request::builder()
        .method("DELETE")
        .uri("/app/share/api/shares/short")
        .header(header::HOST, HOST)
        .header(header::ORIGIN, ORIGIN)
        .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
        .body(Body::empty())
        .unwrap();
    let (s, body) = send(state, r).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(body.contains("invalid_request"));
    assert!(up.calls.lock().unwrap().is_empty());
}

// ── real-socket forwarder (#279 review) ──────────────────────────────────────

use linchpin_app::share::{HttpForward, check_public_origin};
use std::io::{Read, Write};

fn upstream_request() -> Upstream {
    Upstream {
        method: Method::Post,
        path: "/staff/v1/shares".into(),
        content_type: "application/json",
        bearer: TOKEN.into(),
        headers: vec![],
        body: axum::body::Bytes::from_static(b"{}"),
    }
}

/// A one-shot loopback server that answers with a JSON body of `len` bytes.
fn answer_once(len: u64, chunked: bool) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        let mut buf = [0u8; 4096];
        let _ = s.read(&mut buf);
        let framing = if chunked { "transfer-encoding: chunked".into() } else { format!("content-length: {len}") };
        let head = format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n{framing}\r\nconnection: close\r\n\r\n");
        let _ = s.write_all(head.as_bytes());
        if chunked {
            let _ = s.write_all(format!("{len:x}\r\n").as_bytes());
        }
        let _ = s.write_all(&vec![b' '; len as usize]);
        if chunked {
            let _ = s.write_all(b"\r\n0\r\n\r\n");
        }
    });
    format!("http://{addr}")
}

#[test]
fn a_refused_connection_is_not_sent() {
    // Bind then drop to get a loopback port with no listener.
    let addr = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let r = HttpForward::new(&format!("http://{addr}")).forward(upstream_request());
    assert_eq!(r.err(), Some(ForwardError::NotSent));
}

#[test]
fn a_reply_at_the_shared_list_bound_passes_and_one_byte_over_is_refused() {
    // The proxy's bound is the shared list bound, so a whole bounded list is never refused.
    let bound = linchpin_share_workflow::wire::MAX_SHARE_LIST_BYTES as u64;
    let at = HttpForward::new(&answer_once(bound, false)).forward(upstream_request());
    assert_eq!(at.map(|r| r.body.len() as u64).ok(), Some(bound));
    let over = HttpForward::new(&answer_once(bound + 1, false)).forward(upstream_request());
    assert_eq!(over.err(), Some(ForwardError::TooLarge));
    let chunked = HttpForward::new(&answer_once(bound + 1, true)).forward(upstream_request());
    assert_eq!(chunked.err(), Some(ForwardError::TooLarge));
}

#[test]
fn public_origin_refuses_malformed_authorities() {
    assert!(check_public_origin("https://share.example").is_ok());
    for bad in ["https://share.example:invalid", "https://user@share.example", "https://share.example/s", "https://"] {
        assert!(check_public_origin(bad).is_err(), "{bad}");
    }
}

// ── #311: licence by code and check ──────────────────────────────────────────

/// Stub `LicenceAuthority`: activate and fetch return a configured result once.
struct StubLicence {
    result: Mutex<Option<Result<Receipt, LicenceError>>>,
}

impl StubLicence {
    fn ok() -> Arc<Self> {
        Arc::new(Self { result: Mutex::new(Some(Ok(Receipt { receipt: "RECEIPT-TOKEN".into(), revision: 1, expires_at: 9_999_999_999 }))) })
    }
    fn err(e: LicenceError) -> Arc<Self> {
        Arc::new(Self { result: Mutex::new(Some(Err(e))) })
    }
}

impl LicenceAuthority for StubLicence {
    fn activate_module(&self, _: Module, _: &str) -> Result<Receipt, LicenceError> {
        Err(LicenceError::Unavailable)
    }
    fn fetch_module(&self, _: Module) -> Result<Receipt, LicenceError> {
        Err(LicenceError::Unavailable)
    }
    fn activate_code(&self, _code: &str) -> Result<Receipt, LicenceError> {
        self.result.lock().unwrap().take().unwrap_or(Err(LicenceError::Unavailable))
    }
    fn fetch(&self) -> Result<Receipt, LicenceError> {
        self.result.lock().unwrap().take().unwrap_or(Err(LicenceError::Unavailable))
    }
}

/// Plan exchange recording every activation; `fail_share` makes Share refuse it.
struct StubPlanLicence {
    applied: Mutex<Vec<(&'static str, String)>>,
    fail_share: bool,
    admit: Result<(), PlanBridgeError>,
}
impl StubPlanLicence {
    fn new(fail_share: bool) -> Arc<Self> {
        Arc::new(Self { applied: Mutex::new(vec![]), fail_share, admit: Ok(()) })
    }
    fn refusing(e: PlanBridgeError) -> Arc<Self> {
        Arc::new(Self { applied: Mutex::new(vec![]), fail_share: false, admit: Err(e) })
    }
}
impl PlanExchange for StubPlanLicence {
    fn read(&self, _product: PlanProduct, _session: Secret) -> Result<PlanSnapshot, PlanBridgeError> {
        Ok(PlanSnapshot {
            plan: linchpin_auth_client::plan::PlanKind::Free,
            used: 0,
            limit: Some(5),
            remaining: Some(5),
            resets_at: 9_999_999_999,
            observed_at: 1_000_000,
            entitlement_expires_at: None,
            modules: None,
        })
    }
    fn activate(&self, product: PlanProduct, session: Secret, receipt: &str) -> Result<PlanSnapshot, PlanBridgeError> {
        let name = match product {
            PlanProduct::Sign => "sign",
            PlanProduct::Share => "share",
        };
        if self.fail_share && name == "share" {
            return Err(PlanBridgeError::Unavailable);
        }
        self.applied.lock().unwrap().push((name, receipt.to_owned()));
        self.read(product, session)
    }
    fn admit_activation(&self, _product: PlanProduct, _session: Secret) -> Result<(), PlanBridgeError> {
        self.admit
    }
}

fn lic_state(lic: Arc<dyn LicenceAuthority>, plan: Arc<dyn PlanExchange>) -> AppState {
    let licence = Some(Arc::new(LicenceState { authority: lic, fingerprint: "aabbccdd11223344".into(), installer: None }));
    AppState {
        bridge: Arc::new(Stub(true)),
        expected_hostname: Arc::from(HOST),
        plan: Some(plan),
        share: None,
        sign: None,
        licence,
        firm_settings: None,
        mail: None,
        firm_reviews: Arc::default(),
        credential_checks: Default::default(),
        deployment_id: None,
        auth_installation_id: "lpa_test".into(),
        sign_installation_id: None,
        members: None,
        share_management: None,
        assistant: None,
        capture: None,
        plugins: None,
        draft: None,
        convert: None,
        finance: None,
        time: None,
    }
}

fn form_post(uri: &str, body: &'static str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header(header::HOST, HOST)
        .header(header::ORIGIN, ORIGIN)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
        .body(Body::from(body))
        .unwrap()
}

#[tokio::test]
async fn licence_code_and_check_apply_one_receipt_to_both_products() {
    for path in ["/app/admin/licence/code", "/app/admin/licence/check"] {
        let plan = StubPlanLicence::new(false);
        let res = routes(lic_state(StubLicence::ok(), plan.clone())).oneshot(form_post(path, "code=TESTCODE")).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK, "{path}");
        assert_eq!(res.headers()[header::CACHE_CONTROL], "no-store");
        let body = String::from_utf8(axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap().to_vec()).unwrap();
        let applied = plan.applied.lock().unwrap();
        let names: Vec<_> = applied.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, ["sign", "share"], "{path}");
        assert!(applied.iter().all(|(_, r)| r == "RECEIPT-TOKEN"));
        assert!(body.contains("Licence applied to Sign and Share"), "{path}");
        assert!(!body.contains("RECEIPT-TOKEN") && !body.contains("TESTCODE"), "receipt and code are never echoed");
    }
}

#[tokio::test]
async fn licence_refusals_show_a_message_and_apply_nothing() {
    for (path, err, words) in [
        ("/app/admin/licence/code", LicenceError::CodeRefused, "code was refused"),
        ("/app/admin/licence/code", LicenceError::CredentialMismatch, "different licence credential"),
        ("/app/admin/licence/check", LicenceError::NotLinked, "No licence is available for this deployment yet"),
    ] {
        let plan = StubPlanLicence::new(false);
        let (s, body) = send(lic_state(StubLicence::err(err), plan.clone()), form_post(path, "code=X")).await;
        assert!(s.is_client_error(), "{err:?}: {s}");
        assert!(body.contains(words), "{err:?}");
        assert!(plan.applied.lock().unwrap().is_empty(), "{err:?}");
    }
}

/// Counts authority calls, to prove a refused admission never reaches it.
struct CountingLicence(Mutex<u32>);
impl LicenceAuthority for CountingLicence {
    fn activate_module(&self, _: Module, _: &str) -> Result<Receipt, LicenceError> {
        Err(LicenceError::Unavailable)
    }
    fn fetch_module(&self, _: Module) -> Result<Receipt, LicenceError> {
        Err(LicenceError::Unavailable)
    }
    fn activate_code(&self, _code: &str) -> Result<Receipt, LicenceError> {
        *self.0.lock().unwrap() += 1;
        Err(LicenceError::Unavailable)
    }
    fn fetch(&self) -> Result<Receipt, LicenceError> {
        *self.0.lock().unwrap() += 1;
        Err(LicenceError::Unavailable)
    }
}

#[tokio::test]
async fn licence_actions_need_auth_activation_admission_before_the_authority() {
    for (refusal, want) in [
        (PlanBridgeError::Denied, StatusCode::FORBIDDEN),
        (PlanBridgeError::Unavailable, StatusCode::SERVICE_UNAVAILABLE),
        (PlanBridgeError::SessionExpired, StatusCode::UNAUTHORIZED),
    ] {
        for path in ["/app/admin/licence/code", "/app/admin/licence/check"] {
            let lic = Arc::new(CountingLicence(Mutex::new(0)));
            let plan = StubPlanLicence::refusing(refusal);
            let (s, body) = send(lic_state(lic.clone(), plan.clone()), form_post(path, "code=TESTCODE")).await;
            assert_eq!(s, want, "{refusal:?} {path}");
            assert_eq!(*lic.0.lock().unwrap(), 0, "authority must not be called: {refusal:?} {path}");
            assert!(plan.applied.lock().unwrap().is_empty());
            if refusal == PlanBridgeError::Denied {
                assert!(body.contains("requires a firm administrator"), "{path}");
            }
        }
    }
}

#[tokio::test]
async fn licence_partial_apply_names_the_failed_product() {
    let plan = StubPlanLicence::new(true);
    let (s, body) = send(lic_state(StubLicence::ok(), plan.clone()), form_post("/app/admin/licence/check", "")).await;
    assert!(!s.is_success());
    assert!(body.contains("applied to Sign but not to Share"));
    assert!(body.contains("Check for licence"));
}

#[tokio::test]
async fn licence_routes_need_session_and_same_origin() {
    let no_session = Request::builder()
        .method("POST")
        .uri("/app/admin/licence/code")
        .header(header::HOST, HOST)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from("code=X"))
        .unwrap();
    let plan = StubPlanLicence::new(false);
    assert_eq!(send(lic_state(StubLicence::ok(), plan.clone()), no_session).await.0, StatusCode::UNAUTHORIZED);
    let mut cross = form_post("/app/admin/licence/check", "");
    cross.headers_mut().insert(header::ORIGIN, "https://evil.example".parse().unwrap());
    assert_eq!(send(lic_state(StubLicence::ok(), plan.clone()), cross).await.0, StatusCode::FORBIDDEN);
    assert!(plan.applied.lock().unwrap().is_empty());
}

/// The page has a message of this tone that starts with these words. A `bad` or `warn` message interrupts.
fn message(body: &str, tone: &str, words: &str) -> bool {
    let role = if matches!(tone, "bad" | "warn") { "alert" } else { "status" };
    body.split("class=\"message\"").skip(1).any(|part| {
        part.starts_with(&format!(" data-tone=\"{tone}\" role=\"{role}\""))
            && part.split_once("</svg><div>").is_some_and(|(_, text)| text.starts_with(words))
    })
}

#[tokio::test]
async fn licence_admin_page_has_labelled_controls_and_fingerprint() {
    let cookie = format!("__Host-auth-session={SESSION}");
    let r = Request::builder().uri("/app/admin/plan").header(header::HOST, HOST).header(header::COOKIE, &cookie).body(Body::empty()).unwrap();
    let (_, body) = send(lic_state(StubLicence::ok(), StubPlanLicence::new(false)), r).await;
    assert!(body.contains("aabbccdd11223344"));
    assert!(body.contains("<label for=\"licence-code\">Licence code</label>") && body.contains("id=\"licence-code\""));
    assert!(body.contains(">Activate licence</button>"));
    assert!(body.contains(">Check for licence</button>"));
    // The status region appears after an operation.
    let (_, after) = send(lic_state(StubLicence::ok(), StubPlanLicence::new(false)), form_post("/app/admin/licence/check", "")).await;
    assert!(after.contains("role=\"status\""));
}

#[test]
fn licence_credential_file_is_created_private_and_reused() {
    use linchpin_app::licence::load_or_create_credential;
    let dir = std::env::temp_dir().join(format!("linchpin-app-cred-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("credential");
    let _ = std::fs::remove_file(&path);
    let first = load_or_create_credential(&path).unwrap();
    let second = load_or_create_credential(&path).unwrap();
    assert_eq!(first.sha256_hex(), second.sha256_hex(), "the same credential is reused");
    assert!(first.sha256_hex().starts_with(&first.fingerprint) && first.fingerprint.len() < first.sha256_hex().len());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(load_or_create_credential(&path).is_err(), "a readable credential file is refused");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn windows_fixture_plan_origins_satisfy_web_transport_validation() {
    let fixture = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../deploy/firm/windows/wslc-fixture.sh"));
    for key in ["sign_origin", "share_origin"] {
        let field = format!("\"{key}\":\"");
        let value = fixture.split_once(&field).and_then(|(_, rest)| rest.split_once('"')).map(|(value, _)| value).unwrap();
        linchpin_auth_client::Server::parse(value).unwrap();
    }
}

#[test]
fn licence_missing_credential_is_not_created_on_load() {
    use linchpin_app::licence::load_credential;
    let dir = std::env::temp_dir().join(format!("linchpin-app-missing-cred-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("credential");
    assert!(load_credential(&path).is_err());
    assert!(!path.exists(), "strict loading must not replace an absent enrolled credential");
    std::fs::remove_dir_all(&dir).unwrap();
}

// ── #383: firm name ─────────────────────────────────────────────────────────

mod firm_name {
    use super::*;
    use linchpin_app::firm_settings::FirmSettingsStore;

    fn store() -> (Arc<FirmSettingsStore>, std::path::PathBuf) {
        let mut raw = [0u8; 8];
        getrandom::fill(&mut raw).unwrap();
        let suffix: String = raw.iter().map(|b| format!("{b:02x}")).collect();
        let root = std::env::temp_dir().join(format!("linchpin-app-firm-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let dir = root.join(suffix);
        (Arc::new(FirmSettingsStore::open(&dir).unwrap()), dir)
    }

    fn state(bridge: Arc<dyn Exchange>, store: Option<Arc<FirmSettingsStore>>) -> AppState {
        AppState {
            bridge,
            expected_hostname: Arc::from(HOST),
            plan: Some(Arc::new(StubPlan)),
            share: None,
            sign: None,
            licence: None,
            firm_settings: store,
            mail: None,
            firm_reviews: Arc::default(),
            credential_checks: Default::default(),
            deployment_id: None,
            auth_installation_id: "lpa_test".into(),
            sign_installation_id: None,
            members: None,
            share_management: None,
            assistant: None,
            capture: None,
            plugins: None,
            draft: None,
            convert: None,
            finance: None,
            time: None,
        }
    }

    fn admin_get() -> Request<Body> {
        Request::builder()
            .uri("/app/admin/firm")
            .header(header::HOST, HOST)
            .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
            .body(Body::empty())
            .unwrap()
    }

    fn section_get(path: &'static str) -> Request<Body> {
        Request::builder()
            .uri(path)
            .header(header::HOST, HOST)
            .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
            .body(Body::empty())
            .unwrap()
    }

    fn origin() -> String {
        format!("https://{HOST}")
    }

    async fn send_on(app: axum::Router, r: Request<Body>) -> (StatusCode, String) {
        let res = app.oneshot(r).await.unwrap();
        let s = res.status();
        let b = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
        (s, String::from_utf8_lossy(&b).into_owned())
    }

    fn post_to(path: &str, body: &str) -> Request<Body> {
        Request::builder()
            .method("POST")
            .uri(path)
            .header(header::HOST, HOST)
            .header(header::ORIGIN, origin())
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
            .body(Body::from(body.to_owned()))
            .unwrap()
    }

    #[tokio::test]
    async fn admin_saves_invitation_text_and_reset_restores_defaults() {
        let (store, dir) = store();
        let app = routes(state(Arc::new(Stub(true)), Some(store.clone())));
        // The browser sends CRLF in a textarea.
        let saved = "subject=Please+sign+%7Bdocument_title%7D&message=Line+one%0D%0ALine+two+from+%7Bsender_name%7D";
        let (status, review) = send_on(app.clone(), post_to("/app/admin/sign/invitation/review", saved)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(review.contains("href=\"/app/admin/signing\">Cancel"), "invitation confirm Cancel returns to Signing");
        assert!(store.read().unwrap().invite_subject.is_none(), "review step must not write");
        let token = review_token(&review);
        let confirm = format!("subject=Please+sign+%7Bdocument_title%7D&message=Line+one%0D%0ALine+two+from+%7Bsender_name%7D&review={token}");
        let (status, _) = send_on(app.clone(), post_to("/app/admin/sign/invitation/confirm", &confirm)).await;
        assert_eq!(status, StatusCode::OK);
        let stored = store.read().unwrap();
        assert_eq!(stored.invite_subject.as_deref(), Some("Please sign {document_title}"));
        assert_eq!(stored.invite_message.as_deref(), Some("Line one\nLine two from {sender_name}"));
        assert_eq!(stored.invite_actor.as_deref(), Some(ADMIN_ID));
        let (_, page) = send_on(app.clone(), section_get("/app/admin/signing")).await;
        assert!(page.contains("value=\"Please sign {document_title}\""));
        assert!(page.contains("Subject: Please sign Engagement letter"), "preview fills synthetic values");
        assert!(page.contains("https://sign.example.invalid/"));

        let (status, review) = send_on(app.clone(), post_to("/app/admin/sign/invitation/reset", "")).await;
        assert!(review.contains("href=\"/app/admin/signing\">Cancel"), "reset confirm Cancel returns to Signing");
        assert_eq!(status, StatusCode::OK);
        assert!(store.read().unwrap().invite_subject.is_some(), "reset review must not write");
        let token = review_token(&review);
        let (status, _) = send_on(app.clone(), post_to("/app/admin/sign/invitation/reset/confirm", &format!("review={token}"))).await;
        assert_eq!(status, StatusCode::OK);
        let stored = store.read().unwrap();
        assert!(stored.invite_subject.is_none() && stored.invite_message.is_none());
        let (_, page) = send_on(app, section_get("/app/admin/signing")).await;
        assert!(page.contains(&format!("value=\"{}\"", linchpin_app::invite_template::DEFAULT_SUBJECT)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn staff_cannot_change_or_reset_invitation_text() {
        let (store, dir) = store();
        for (path, body) in [
            ("/app/admin/sign/invitation/review", "subject=S&message=M"),
            ("/app/admin/sign/invitation/confirm", "subject=S&message=M&review=x"),
            ("/app/admin/sign/invitation/reset", ""),
            ("/app/admin/sign/invitation/reset/confirm", "review=x"),
        ] {
            let (status, _) = send(state(Arc::new(StaffStub), Some(store.clone())), post_to(path, body)).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
        }
        let stored = store.read().unwrap();
        assert!(stored.invite_subject.is_none() && stored.invite_message.is_none() && stored.invite_actor.is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn invalid_invitation_text_gets_422_and_nothing_is_stored() {
        let (store, dir) = store();
        for body in ["subject=A%0D%0ABcc%3A+x&message=ok", "subject=ok&message=Hello+%7Bfoo%7D", "subject=&message=ok"] {
            let (status, text) = send(state(Arc::new(Stub(true)), Some(store.clone())), post_to("/app/admin/sign/invitation/review", body)).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
            assert!(text.contains("role=\"alert\"") && text.contains("aria-describedby=\"invite-error invite-fields\""), "{body}");
            let stored = store.read().unwrap();
            assert!(stored.invite_subject.is_none() && stored.invite_message.is_none(), "{body}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn invite_post(path: &str, body: &str, session: &str) -> Request<Body> {
        Request::builder()
            .method("POST")
            .uri(path)
            .header(header::HOST, HOST)
            .header(header::ORIGIN, origin())
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::COOKIE, format!("__Host-auth-session={session}"))
            .body(Body::from(body.to_owned()))
            .unwrap()
    }

    const INVITE_BODY: &str = "subject=Sign+now&message=Hello";

    #[tokio::test]
    async fn invitation_confirmation_refuses_replay_tamper_session_and_action_mismatch() {
        let (store, dir) = store();
        let app = routes(state(Arc::new(Stub(true)), Some(store.clone())));
        let save_confirm =
            |token: &str, session: &str| invite_post("/app/admin/sign/invitation/confirm", &format!("{INVITE_BODY}&review={token}"), session);
        // A fresh token issued for the save never confirms a reset.
        let (_, review) = send_on(app.clone(), invite_post("/app/admin/sign/invitation/review", INVITE_BODY, SESSION)).await;
        let token = review_token(&review);
        let (status, _) = send_on(app.clone(), invite_post("/app/admin/sign/invitation/reset/confirm", &format!("review={token}"), SESSION)).await;
        assert_eq!(status, StatusCode::CONFLICT, "action mismatch");
        assert!(store.read().unwrap().invite_subject.is_none(), "action mismatch must not write");
        // A fresh token with tampered values does not confirm.
        let (_, review) = send_on(app.clone(), invite_post("/app/admin/sign/invitation/review", INVITE_BODY, SESSION)).await;
        let token = review_token(&review);
        let tampered = format!("subject=Other&message=Hello&review={token}");
        let (status, _) = send_on(app.clone(), invite_post("/app/admin/sign/invitation/confirm", &tampered, SESSION)).await;
        assert_eq!(status, StatusCode::CONFLICT, "tampered values");
        assert!(store.read().unwrap().invite_subject.is_none(), "tamper must not write");
        // A fresh token from another session does not confirm.
        let (_, review) = send_on(app.clone(), invite_post("/app/admin/sign/invitation/review", INVITE_BODY, SESSION)).await;
        let token = review_token(&review);
        let other = "f".repeat(64);
        let (status, _) = send_on(app.clone(), save_confirm(&token, &other)).await;
        assert_eq!(status, StatusCode::CONFLICT, "cross-session");
        assert!(store.read().unwrap().invite_subject.is_none(), "cross-session must not write");
        // The refused token is consumed, so the exact confirm with it is refused too.
        let (status, _) = send_on(app, save_confirm(&token, SESSION)).await;
        assert_eq!(status, StatusCode::CONFLICT, "consumed token");
        assert!(store.read().unwrap().invite_subject.is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Percent-encodes every byte outside the unreserved set, as a browser does for a form field.
    fn form_encode(s: &str) -> String {
        s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
    }

    #[tokio::test]
    async fn two_thousand_multibyte_message_passes_the_form_cap_and_is_stored() {
        let (store, dir) = store();
        let app = routes(state(Arc::new(Stub(true)), Some(store.clone())));
        // 2000 characters of 4-byte UTF-8 (emoji) is 8000 bytes, which encodes to 24000 bytes: the worst case for the form cap.
        let message = "😀".repeat(2000);
        let body = format!("subject=Sign+now&message={}", form_encode(&message));
        let (status, review) = send_on(app.clone(), invite_post("/app/admin/sign/invitation/review", &body, SESSION)).await;
        assert_eq!(status, StatusCode::OK, "2000 characters must pass review");
        let token = review_token(&review);
        let (status, _) = send_on(app, invite_post("/app/admin/sign/invitation/confirm", &format!("{body}&review={token}"), SESSION)).await;
        assert_eq!(status, StatusCode::OK, "2000 characters must save");
        assert_eq!(store.read().unwrap().invite_message.as_deref(), Some(message.as_str()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A save that exceeds the record cap fails before any write; the typed text is kept and the error shown.
    #[tokio::test]
    async fn failed_write_keeps_submitted_text_and_shows_an_error() {
        let (store, dir) = store();
        // Fill the record to just under the cap: largest firm name that still stores.
        let fits = |n: usize| {
            store.update(|mut s| {
                s.firm_name = Some("n".repeat(n));
                s
            })
        };
        let (mut lo, mut hi) = (0usize, 70_000usize);
        while hi - lo > 1 {
            let mid = (lo + hi) / 2;
            if fits(mid).is_ok() { lo = mid } else { hi = mid }
        }
        fits(lo).unwrap();
        let before = std::fs::read(dir.join("firm-settings.bin")).unwrap();
        let app = routes(state(Arc::new(Stub(true)), Some(store.clone())));
        let (_, review) = send_on(app.clone(), invite_post("/app/admin/sign/invitation/review", INVITE_BODY, SESSION)).await;
        let token = review_token(&review);
        let (status, page) = send_on(app, invite_post("/app/admin/sign/invitation/confirm", &format!("{INVITE_BODY}&review={token}"), SESSION)).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(page.contains("Could not save the invitation text"), "failed write must show an error");
        assert!(page.contains("id=\"invite-subject\"") && page.contains("value=\"Sign now\""), "submitted subject must be kept");
        assert!(page.contains(">Hello</textarea>"), "submitted message must be kept");
        assert_eq!(std::fs::read(dir.join("firm-settings.bin")).unwrap(), before, "refused write must not touch the record");
        assert!(store.read().unwrap().invite_subject.is_none(), "failed write must not change the saved text");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn corrupt_invitation_store_gives_no_false_preview() {
        let (store, dir) = store();
        store.set_invitation(Some(("Subj".into(), "Msg".into())), ADMIN_ID).unwrap();
        let path = dir.join("firm-settings.bin");
        let mut record = std::fs::read(&path).unwrap();
        let last = record.len() - 1;
        record[last] ^= 0xff;
        std::fs::write(&path, &record).unwrap();
        let (status, body) = send(state(Arc::new(Stub(true)), Some(store)), section_get("/app/admin/signing")).await;
        assert_eq!(status, StatusCode::OK);
        assert!(!body.contains("Subject: Please sign"), "built-in preview must not replace an unreadable store");
        assert!(!body.contains("name=\"subject\" type=\"text\" required maxlength"), "no editable form over unknown saved text");
        assert!(body.contains("Invitation text is unavailable"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn corrupt_invitation_store_save_keeps_typed_text_without_preview() {
        let (store, dir) = store();
        store.set_invitation(Some(("Subj".into(), "Msg".into())), ADMIN_ID).unwrap();
        let path = dir.join("firm-settings.bin");
        let mut record = std::fs::read(&path).unwrap();
        let last = record.len() - 1;
        record[last] ^= 0xff;
        std::fs::write(&path, &record).unwrap();
        let app = routes(state(Arc::new(Stub(true)), Some(store)));
        let (_, review) = send_on(app.clone(), invite_post("/app/admin/sign/invitation/review", INVITE_BODY, SESSION)).await;
        let token = review_token(&review);
        let (status, page) = send_on(app, invite_post("/app/admin/sign/invitation/confirm", &format!("{INVITE_BODY}&review={token}"), SESSION)).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(page.contains("Could not save the invitation text"), "failed save must show an error");
        assert!(page.contains("Sign now"), "typed subject must be kept");
        assert!(!page.contains("Subject: Please sign"), "built-in preview must not replace an unreadable store");
        assert_eq!(std::fs::read(&path).unwrap(), record, "unreadable record must not be overwritten");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn invitation_review_returns_no_store_headers() {
        let (store, dir) = store();
        let app = routes(state(Arc::new(Stub(true)), Some(store)));
        let res = app.oneshot(invite_post("/app/admin/sign/invitation/review", INVITE_BODY, SESSION)).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()[header::CACHE_CONTROL], "no-store");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn admin_page_never_shows_the_state_dir_path() {
        let (store, dir) = store();
        let (status, body) = send(state(Arc::new(Stub(true)), Some(store)), admin_get()).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("Firm name"), "firm section must render");
        // AppState carries no credential file paths, so the state dir is the only path to check.
        assert!(!body.contains(dir.to_str().unwrap()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn review_token(body: &str) -> String {
        let start = body.find("name=\"review\" value=\"").expect("review field") + "name=\"review\" value=\"".len();
        body[start..].split('"').next().unwrap().to_owned()
    }

    #[tokio::test]
    async fn no_plan_still_shows_firm_and_sign_sections() {
        let (store, dir) = store();
        let mut app_state = state(Arc::new(Stub(true)), Some(store));
        app_state.plan = None;
        let (status, body) = send(app_state.clone(), admin_get()).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("action=\"/app/admin/firm/save\""), "firm section must render without Plan");
        let (_, body) = send(app_state, section_get("/app/admin/system")).await;
        assert!(body.contains("id=\"h-security\""), "security section must render without Plan");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn corrupt_store_is_not_shown_as_unset() {
        let (store, dir) = store();
        std::fs::write(dir.join("firm-settings.bin"), b"not a record").unwrap();
        let (_, body) = send(state(Arc::new(Stub(true)), Some(store)), admin_get()).await;
        assert!(body.contains("Linchpin cannot read the firm details.") && !body.contains("/app/admin/firm/save"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Reports a TLS mode, as the real Auth bridge does on success.
    struct TlsStub(&'static str);
    impl Exchange for TlsStub {
        fn exchange(&self, _t: Secret) -> AuthResult<()> {
            Ok(())
        }
        fn exchange_identity(&self, _t: Secret) -> AuthResult<(String, bool)> {
            Ok((ADMIN_ID.to_owned(), true))
        }
        fn tls_mode(&self) -> AuthResult<linchpin_auth_client::TlsMode> {
            Ok(linchpin_auth_client::TlsMode { tls: self.0.to_owned(), auth_installation_id: "lpa_test".into() })
        }
    }

    #[tokio::test]
    async fn tls_mode_is_shown_only_when_auth_reports_it() {
        let (store, dir) = store();
        let (_, body) = send(state(Arc::new(TlsStub("reverse_proxy")), Some(store)), section_get("/app/admin/system")).await;
        assert!(body.contains("id=\"h-tls\""));
        assert!(body.contains("reverse_proxy"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn tls_mode_is_unavailable_when_auth_cannot_report_it() {
        let (store, dir) = store();
        let (_, body) = send(state(Arc::new(Stub(true)), Some(store)), section_get("/app/admin/system")).await;
        assert!(body.contains("Auth TLS mode</dt><dd>Unavailable"));
        assert!(!body.contains("private_firm"));
        assert!(!body.contains("reverse_proxy"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn credential_rows_say_not_checked_without_a_successful_read() {
        let (store, dir) = store();
        let (_, body) = send(state(Arc::new(Stub(true)), Some(store)), section_get("/app/admin/system")).await;
        assert!(body.contains("Licensing credential</dt><dd>Not checked"));
        assert!(!body.contains("Licensing credential</dt><dd>Set"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

// ── #278: Sign submission relay ─────────────────────────────────────────────

mod sign_relay {
    use super::*;
    use linchpin_app::{
        firm_sign::{FirmError, FirmForward, Method as FirmMethod, Request as FirmRequest},
        router::{SignAuthorize, SignExchange, SignIdentity, SignState},
        share::Reply,
    };
    use linchpin_auth_client::admission::{AdmissionError, Phase, SignGrant, SignOperation};

    const USER: &str = "0123456789abcdef0123456789abcdef";
    const OTHER: &str = "fedcba9876543210fedcba9876543210";
    const DELEGATED: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    pub(super) struct Auth {
        exchange: Mutex<Option<AuthResult<SignIdentity>>>,
        pub(super) refusal: Mutex<Option<(SignOperation, Phase, AdmissionError)>>,
        calls: Mutex<Vec<(SignOperation, Phase, String, String)>>,
    }

    impl SignExchange for Auth {
        fn exchange(&self, _session: Secret) -> AuthResult<SignIdentity> {
            self.exchange.lock().unwrap().take().unwrap_or_else(|| {
                Ok(SignIdentity {
                    delegated: Arc::new(Secret::from_string(DELEGATED.into())),
                    user_id: USER.into(),
                    profile: linchpin_auth_client::session_bridge::SignProfile {
                        display_name: "Synthetic Owner".into(),
                        email: "owner@example.invalid".into(),
                    },
                })
            })
        }
    }

    impl SignAuthorize for Auth {
        fn check(
            &self,
            _subject: &Secret,
            operation: SignOperation,
            phase: Phase,
            target_id: &str,
            owner: Option<&str>,
        ) -> Result<SignGrant, AdmissionError> {
            self.calls.lock().unwrap().push((operation, phase, target_id.into(), owner.unwrap_or_default().into()));
            if self.refusal.lock().unwrap().as_ref().is_some_and(|(o, p, _)| *o == operation && *p == phase) {
                return Err(self.refusal.lock().unwrap().take().unwrap().2);
            }
            Ok(SignGrant::new(
                std::time::Instant::now() + std::time::Duration::from_secs(2),
                USER.into(),
                "device".into(),
                None,
                owner.map(str::to_owned),
            ))
        }
    }

    pub(super) struct Firm {
        answer: Mutex<Option<Result<Reply, FirmError>>>,
        calls: Mutex<Vec<(FirmMethod, String, String, Vec<u8>)>>,
        name: String,
        fail_destination: Mutex<bool>,
        /// Accept each POST, with evidence that matches its request.
        accept: Mutex<bool>,
        pdf_refusal: Mutex<Option<(&'static str, bool)>>,
    }

    impl FirmForward for Firm {
        fn confirm_filed(&self, _: &str, _: &str, _: &str) -> Result<linchpin_app::firm_sign::Confirmation, FirmError> {
            Ok(linchpin_app::firm_sign::Confirmation::Filed)
        }
        fn send(&self, request: FirmRequest<'_>) -> Result<Reply, FirmError> {
            self.calls.lock().unwrap().push((request.method, request.submission_id.into(), request.user_id.into(), request.body.to_vec()));
            if let Some((reason, matching)) = *self.pdf_refusal.lock().unwrap() {
                let history = self.calls.lock().unwrap();
                let sent =
                    history.iter().rev().find(|(method, id, _, _)| *method == linchpin_app::firm_sign::Method::Post && id == request.submission_id);
                let hash = match sent {
                    Some((_, _, _, bytes)) if matching => linchpin_app::firm_sign::sha256_hex(bytes),
                    _ => "00".repeat(32),
                };
                let body = serde_json::json!({
                    "request_id": request.submission_id,
                    "snapshot_sha256": hash,
                    "status": "rejected",
                    "reason": reason,
                });
                return Ok(Reply { status: if reason == "service_busy" { 503 } else { 400 }, body: body.to_string().into_bytes() });
            }
            if *self.accept.lock().unwrap() {
                let hash = linchpin_app::firm_sign::sha256_hex(request.body);
                let body = serde_json::json!({"request_id": request.submission_id, "snapshot_sha256": hash, "status": "send_accepted", "reason": ""});
                return Ok(Reply { status: 200, body: body.to_string().into_bytes() });
            }
            self.answer.lock().unwrap().take().unwrap_or(Err(FirmError::NotSent))
        }
        fn destination(&self, _: &str) -> Result<linchpin_app::firm_sign::Destination, FirmError> {
            if *self.fail_destination.lock().unwrap() {
                return Err(FirmError::NotSent);
            }
            Ok(linchpin_app::firm_sign::Destination {
                destination_id: "synthetic-dest".into(),
                destination_name: Some(self.name.clone()),
                firm_mail_ready: true,
            })
        }
        fn recipients(&self, _: &str, _: &str) -> Result<Vec<linchpin_app::firm_sign::Recipient>, FirmError> {
            Ok(vec![linchpin_app::firm_sign::Recipient { id: 17, email: "signer@example.invalid".into(), signing_order: 1 }])
        }
        fn recipient_link(&self, _: &str, _: &str, _: u64) -> Result<zeroize::Zeroizing<String>, FirmError> {
            Ok(zeroize::Zeroizing::new("https://sign.example.invalid/sign/synthetic-token".into()))
        }
        fn recipients_extended(&self, _: &str, _: &str) -> Result<linchpin_app::firm_sign::RecipientsExtended, FirmError> {
            Err(FirmError::Unknown)
        }
        fn artifact(
            &self,
            _: &str,
            _: &str,
            _: linchpin_app::firm_sign::ArtifactKind,
        ) -> Result<Option<linchpin_app::firm_sign::ArtifactReply>, FirmError> {
            Err(FirmError::Unknown)
        }
    }

    /// Makes the firm destination lookup fail.
    pub(super) fn fail_destination(firm: &Firm) {
        *firm.fail_destination.lock().unwrap() = true;
    }

    /// Refuses the next admission check for `operation` at `phase`.
    pub(super) fn refuse(auth: &Auth, operation: SignOperation, phase: Phase) {
        *auth.refusal.lock().unwrap() = Some((operation, phase, AdmissionError::Denied));
    }

    pub(super) fn state(answer: Result<Reply, FirmError>) -> (AppState, Arc<Auth>, Arc<Firm>) {
        let auth = Arc::new(Auth { exchange: Mutex::new(None), refusal: Mutex::new(None), calls: Mutex::new(vec![]) });
        let firm = Arc::new(Firm {
            answer: Mutex::new(Some(answer)),
            calls: Mutex::new(vec![]),
            name: "Synthetic Destination".into(),
            fail_destination: Mutex::new(false),
            accept: Mutex::new(false),
            pdf_refusal: Mutex::new(None),
        });
        let sign = SignState {
            exchange: auth.clone(),
            admission: auth.clone(),
            firm: firm.clone(),
            files: Arc::new(module_files("js")),
            installation_id: "lps_11111111111111111111111111111111".into(),
            drafts: None,
            mail: None,
            records: None,
            registration: None,
        };
        let app = AppState {
            bridge: Arc::new(Stub(true)),
            expected_hostname: Arc::from(HOST),
            plan: None,
            share: None,
            sign: Some(Arc::new(sign)),
            licence: None,
            firm_settings: None,
            mail: None,
            firm_reviews: Arc::default(),
            credential_checks: Default::default(),
            deployment_id: None,
            auth_installation_id: "lpa_test".into(),
            sign_installation_id: None,
            members: None,
            share_management: None,
            assistant: None,
            capture: None,
            plugins: None,
            draft: None,
            convert: None,
            finance: None,
            time: None,
        };
        (app, auth, firm)
    }

    pub(super) fn mount(answer: Result<Reply, FirmError>, dir: &sign_drafts::Dir) -> (AppState, Arc<Auth>, Arc<Firm>) {
        let (mut app, auth, firm) = state(answer);
        let cfg = Arc::get_mut(app.sign.as_mut().unwrap()).unwrap();
        cfg.drafts = Some(Arc::new(linchpin_app::sign_drafts::DraftStore::open(&dir.0).unwrap()));
        cfg.mail = Some(Arc::new(linchpin_sendmail::FakeSink::new()));
        (app, auth, firm)
    }

    #[tokio::test]
    async fn prepared_sign_is_not_ready_and_opening_pages_does_not_contact_hosted_sign() {
        use linchpin_app::sign_registration::{Allowance, CallError, Hosted, Registrar, Registration};
        struct Uncalled;
        impl Hosted for Uncalled {
            fn register(&self, _: &str) -> Result<Registration, CallError> {
                panic!("page opens must not register")
            }
            fn registration(&self) -> Result<Registration, CallError> {
                panic!("page opens must not ask Ops before registration")
            }
            fn confirm(&self, _: &str) -> Result<Registration, CallError> {
                panic!("page opens must not confirm")
            }
            fn move_here(&self) -> Result<Registration, CallError> {
                panic!("page opens must not move an account")
            }
            fn deactivate(&self) -> Result<Registration, CallError> {
                panic!("page opens must not turn off Sign")
            }
            fn allowance(&self, _: &str) -> Result<Allowance, CallError> {
                panic!("page opens must not ask Sign before registration")
            }
        }
        let dir = sign_drafts::Dir::new();
        let (mut app, auth, firm) = mount(Err(FirmError::Unknown), &dir);
        Arc::get_mut(app.sign.as_mut().unwrap()).unwrap().registration = Some(Arc::new(Registrar::new(Arc::new(Uncalled), dir.0.clone(), true)));
        let get = |path: &str| {
            Request::builder()
                .uri(path)
                .header(header::HOST, HOST)
                .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
                .body(Body::empty())
                .unwrap()
        };
        let (status, checklist) = send(app.clone(), get("/app/admin/onboarding")).await;
        assert_eq!(status, StatusCode::OK);
        let step = checklist.split_once("id=\"step-signing\"").unwrap().1.split_once("</summary>").unwrap().0;
        assert!(step.contains("Not set up"));
        let (status, admin) = send(app.clone(), get("/app/admin/signing")).await;
        assert_eq!(status, StatusCode::OK);
        assert!(!admin.contains("Synthetic Destination"));
        let (status, staff) = send(app.clone(), get("/app/sign")).await;
        assert_eq!(status, StatusCode::OK);
        assert!(!staff.contains("id=\"sign-workspace\""));
        let (status, _) = send(app, get("/app/sign/api/destination")).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(auth.calls.lock().unwrap().is_empty() && firm.calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn sign_admin_confirms_the_intercepted_code_only_from_same_origin() {
        use linchpin_app::sign_registration::{AccountState, Allowance, CallError, Hosted, OpsState, Registrar, Registration};
        #[derive(Default)]
        struct Licensing {
            delivered: Mutex<Vec<&'static str>>,
            confirmed: Mutex<bool>,
        }

        impl Licensing {
            fn answer(&self) -> Registration {
                Registration {
                    state: if *self.confirmed.lock().unwrap() { OpsState::Active } else { OpsState::Pending },
                    email: Some("admin@example.invalid".into()),
                    expires_at: None,
                    pending_email: None,
                    contact: None,
                }
            }
        }

        impl Hosted for Licensing {
            fn register(&self, _: &str) -> Result<Registration, CallError> {
                self.delivered.lock().unwrap().push("482913");
                Ok(self.answer())
            }
            fn registration(&self) -> Result<Registration, CallError> {
                Ok(self.answer())
            }
            fn confirm(&self, code: &str) -> Result<Registration, CallError> {
                if !self.delivered.lock().unwrap().contains(&code) {
                    return Err(CallError::WrongCode { attempts_left: 4 });
                }
                *self.confirmed.lock().unwrap() = true;
                Ok(self.answer())
            }
            fn move_here(&self) -> Result<Registration, CallError> {
                Err(CallError::WrongState)
            }
            fn deactivate(&self) -> Result<Registration, CallError> {
                Err(CallError::WrongState)
            }
            fn allowance(&self, _: &str) -> Result<Allowance, CallError> {
                Ok(Allowance { state: AccountState::Active, limit: Some(10), used: 3, remaining: Some(7), resets_at: 1801526400 })
            }
        }

        let dir = sign_drafts::Dir::new();
        let (mut app, _, _) = mount(Err(FirmError::Unknown), &dir);
        let sent = Arc::new(Licensing::default());
        let registrar = Arc::new(Registrar::new(sent.clone(), dir.0.clone(), true));
        registrar.register("admin@example.invalid").unwrap();
        Arc::get_mut(app.sign.as_mut().unwrap()).unwrap().registration = Some(registrar);
        let authenticated = || Request::builder().header(header::HOST, HOST).header(header::COOKIE, format!("__Host-auth-session={SESSION}"));
        let page = || authenticated().uri("/app/admin/signing").body(Body::empty()).unwrap();
        let post = |origin: &str, code: &str| {
            authenticated()
                .method("POST")
                .uri("/app/admin/signing")
                .header(header::ORIGIN, origin)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(format!("action=code&code={code}")))
                .unwrap()
        };
        let (status, pending) = send(app.clone(), page()).await;
        assert_eq!(status, StatusCode::OK);
        assert!(pending.contains("Code from the email") && !pending.contains("482913"));
        let code = sent.delivered.lock().unwrap()[0];
        assert_eq!(send(app.clone(), post("https://other.example.invalid", code)).await.0, StatusCode::FORBIDDEN);
        let origin = format!("https://{HOST}");
        let (_, wrong) = send(app.clone(), post(&origin, "000000")).await;
        assert!(wrong.contains("Tries left: 4"));
        assert!(!*sent.confirmed.lock().unwrap());
        assert_eq!(send(app.clone(), post(&origin, code)).await.0, StatusCode::SEE_OTHER);
        let (status, ready) = send(app, page()).await;
        assert_eq!(status, StatusCode::OK);
        assert!(ready.contains("3 of 10 used") && ready.contains("data-local"));
        assert!(*sent.confirmed.lock().unwrap());
    }

    async fn saved(app: &AppState) -> (String, serde_json::Value) {
        let created = send(app.clone(), draft_call("POST", "", serde_json::json!({"pdf": "JVBERi0xLjQKJSVFT0YK", "package": {"signing_order":"parallel", "recipients":[{"email":"signer@example.invalid"}]}}))).await;
        assert_eq!(created.0, StatusCode::CREATED);
        let d: serde_json::Value = serde_json::from_str(&created.1).unwrap();
        let id = d["id"].as_str().unwrap();
        (id.into(), serde_json::json!({"revision": d["revision"], "destination_id":"synthetic-dest","seal_acknowledged":true}))
    }

    /// The whole path: only Send saves what the poller needs to invite, file and copy.
    #[tokio::test]
    async fn a_sent_request_is_followed_filed_and_locked() {
        use crate::sign_poller::Stub;
        use linchpin_app::{
            firm_sign::{EnvelopeState, SignerStatus},
            sign_drafts::{DraftError, SubmissionStatus},
            sign_poller::poll_once,
            sign_records::RecordStore,
        };
        let dir = sign_drafts::Dir::new();
        let (mut app, _, firm) = mount(Err(FirmError::Unknown), &dir);
        *firm.accept.lock().unwrap() = true;
        let sink = Arc::new(linchpin_sendmail::FakeSink::new());
        let sign = Arc::get_mut(app.sign.as_mut().unwrap()).unwrap();
        sign.mail = Some(sink.clone());
        let drafts = sign.drafts.clone().unwrap();
        sign.records = Some(Arc::new(RecordStore::new(drafts.records_dir(), drafts)));
        let settings = Arc::new(linchpin_app::firm_settings::FirmSettingsStore::open(&dir.0).unwrap());
        set_firm_name(&settings, "Synthetic Law LLP");
        app.firm_settings = Some(settings.clone());
        let package = serde_json::json!({"signing_order": "parallel", "title": "Synthetic Lease", "recipients": [{"name": "Signer One", "email": "Signer1@Example.invalid"}]});
        let created = send(app.clone(), draft_call("POST", "", serde_json::json!({"pdf": "JVBERi0xLjQKJSVFT0YK", "package": package}))).await;
        let d: serde_json::Value = serde_json::from_str(&created.1).unwrap();
        let id = d["id"].as_str().unwrap();
        let withholding = serde_json::json!({"revision": d["revision"], "destination_id": "synthetic-dest"});
        let (status, body) = send(app.clone(), draft_call("POST", &format!("/{id}/send"), withholding)).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(body.contains("seal_acknowledgment_required"));
        assert!(firm.calls.lock().unwrap().is_empty());
        let confirm = serde_json::json!({"revision": d["revision"], "destination_id": "synthetic-dest", "seal_acknowledged": true});
        let (status, body) = send(app.clone(), draft_call("POST", &format!("/{id}/send"), confirm)).await;
        assert_eq!(status, StatusCode::OK, "{body}");

        assert!(settings.read().unwrap().sign_seal_acknowledged);
        let store = app.sign.as_ref().unwrap().drafts.clone().unwrap();
        let stub = Arc::new(Stub::new(vec![SignerStatus::Pending], EnvelopeState::InProgress));
        let hosted: Arc<dyn FirmForward> = stub.clone();
        let mail: Arc<dyn linchpin_sendmail::MailTransport> = sink.clone();
        assert_eq!(poll_once(&store, &hosted, &mail), (1, 1, 0, 0));
        assert!(sink.deliveries()[0].1.contains("Reply-To: owner@example.invalid"));
        stub.set(vec![SignerStatus::Signed], EnvelopeState::Completed);
        assert_eq!(poll_once(&store, &hosted, &mail), (1, 0, 0, 0), "completed");
        assert_eq!(poll_once(&store, &hosted, &mail), (1, 0, 1, 0), "filed");
        assert_eq!(poll_once(&store, &hosted, &mail), (0, 0, 0, 0), "nothing left to do");

        let sent = sink.deliveries();
        assert_eq!(
            sent.iter().map(|m| m.0.as_str()).collect::<Vec<_>>(),
            ["signer1@example.invalid", "signer1@example.invalid", "owner@example.invalid"]
        );
        assert!(sent[1..].iter().all(|m| m.1.contains("Subject: Signing complete: Synthetic Lease")));
        assert!(sent[1..].iter().all(|m| m.1.contains("\r\nFirm: Synthetic Law LLP\r\nOwner: Synthetic Owner\r\n")));

        // A copy that staff send from the page has the firm name from Send, also after a name change.
        set_firm_name(&settings, "Renamed Law LLP");
        let copy = |confirmed| serde_json::json!({"kind": "completed_copy", "slot": "sender", "confirm_duplicate": confirmed});
        let (status, _) = send(app.clone(), draft_call("POST", &format!("/{id}/invitations"), copy(false))).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(sink.deliveries().len(), 3);
        let (status, body) = send(app.clone(), draft_call("POST", &format!("/{id}/invitations"), copy(true))).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let sent = sink.deliveries();
        assert_eq!((sent.len(), sent[3].0.as_str()), (4, "owner@example.invalid"));
        assert!(sent[3].1.contains("\r\nFirm: Synthetic Law LLP\r\nOwner: Synthetic Owner\r\n"));
        for name in ["signing-certificate.pdf", "audit-log.pdf"] {
            assert!(!sent[1].1.contains(name));
            assert!(sent[2].1.contains(name));
            assert!(sent[3].1.contains(name));
        }
        let audit = linchpin_app::firm_sign::ArtifactKind::AuditLog;
        std::fs::remove_file(store.records_dir().join(id).join(audit.filename())).unwrap();
        let (status, _) = send(app.clone(), draft_call("POST", &format!("/{id}/invitations"), copy(true))).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(sink.deliveries().len(), 4);

        let records = RecordStore::new(store.records_dir(), store.clone());
        let oversized = vec![0; linchpin_sendmail::MAX_LARGE_MESSAGE_BYTES];
        records.write_artifact(id, audit, &oversized).unwrap();
        let (status, body) = send(app.clone(), draft_call("POST", &format!("/{id}/invitations"), copy(true))).await;
        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{body}");
        assert_eq!(body, r#"{"error":"copy_incomplete"}"#);
        assert_eq!(sink.deliveries().len(), 4);
        let (status, body) = send(app.clone(), draft_call("GET", &format!("/{id}/status"), serde_json::Value::Null)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let lifecycle = serde_json::from_str::<serde_json::Value>(&body).unwrap()["lifecycle"].clone();
        assert_eq!(lifecycle["completed_copies"], "incomplete");
        assert_eq!(firm.calls.lock().unwrap().iter().filter(|call| call.0 == FirmMethod::Post).count(), 1);

        let meta = RecordStore::new(store.records_dir(), store.clone()).read_meta(id).unwrap().unwrap();
        assert_eq!((meta.title.as_str(), meta.signers[0].name.as_str(), meta.owner_id.as_str()), ("Synthetic Lease", "Signer One", USER));

        // The record has the draft's ID, so the request must not open for a second Send.
        let draft = store.read(id).unwrap();
        assert_eq!(draft.submission.as_ref().unwrap().status, SubmissionStatus::Filed);
        assert!(matches!(store.start_submission(id, USER, &draft.revision, |_, _| Ok(vec![])), Err(DraftError::SubmissionLocked)));
        let reopened = send(app, draft_call("GET", &format!("/{id}"), serde_json::Value::Null)).await;
        assert!(reopened.1.contains(r#""status":"send_accepted""#), "{}", reopened.1);
    }

    #[tokio::test]
    async fn staff_send_a_refused_invitation_again_until_it_is_accepted() {
        use linchpin_sendmail::{FakeSink, MailError};
        for (error, first) in [(MailError::Failed, "failed"), (MailError::Timeout, "uncertain")] {
            let dir = sign_drafts::Dir::new();
            let (mut app, _, firm) = mount(Err(FirmError::Unknown), &dir);
            *firm.accept.lock().unwrap() = true;
            let sink = Arc::new(FakeSink::failing(2, error));
            Arc::get_mut(app.sign.as_mut().unwrap()).unwrap().mail = Some(sink.clone());
            let (id, confirm) = saved(&app).await;
            assert_eq!(send(app.clone(), draft_call("POST", &format!("/{id}/send"), confirm)).await.0, StatusCode::OK);
            let again = |confirmed: Option<bool>| {
                let mut body = serde_json::json!({"kind": "invitation", "slot": 0});
                if let Some(confirmed) = confirmed {
                    body["confirm_duplicate"] = confirmed.into();
                }
                send(app.clone(), draft_call("POST", &format!("/{id}/invitations"), body))
            };
            let ok = |mail: &str| (StatusCode::OK, serde_json::json!({"status": "send_accepted", "mail": mail}).to_string());
            // The mail server refuses the first try (Send) and the second try (from the page).
            let confirmed = if first == "failed" {
                None
            } else {
                assert_eq!(again(None).await, (StatusCode::CONFLICT, r#"{"error":"confirm_required"}"#.to_owned()), "it may have gone out");
                Some(true)
            };
            assert_eq!(parsed(&again(confirmed).await), parsed(&ok(first)));
            assert!(sink.deliveries().is_empty());
            assert_eq!(parsed(&again(confirmed).await), parsed(&ok("accepted")));
            assert_eq!(sink.deliveries().len(), 1);
            // An accepted invitation never goes out twice, also with confirmation.
            assert_eq!(parsed(&again(Some(true)).await), parsed(&ok("accepted")));
            assert_eq!(sink.deliveries().len(), 1);
        }
    }

    fn parsed((status, body): &(StatusCode, String)) -> (StatusCode, serde_json::Value) {
        (*status, serde_json::from_str(body).unwrap())
    }

    /// The page says that a message went out only on a success status, so the status must be true.
    #[tokio::test]
    async fn staff_send_a_finished_message_again_and_get_the_real_result() {
        use crate::sign_poller::Stub;
        use linchpin_app::{
            firm_sign::{EnvelopeState, SignerStatus},
            sign_drafts::{LedgerKind, LedgerOutcome},
            sign_poller::poll_once,
            sign_records::RecordStore,
        };
        use linchpin_sendmail::{FakeSink, MailError, MailTransport};
        for (signer, state, name, kind, subject) in [
            (
                SignerStatus::Signed,
                EnvelopeState::Completed,
                "completed_copy",
                LedgerKind::CompletedCopy,
                "Subject: Signing complete: Synthetic Lease",
            ),
            (SignerStatus::Declined, EnvelopeState::Declined, "owner_notice", LedgerKind::OwnerNotice, "Subject: Signing update: Synthetic Lease"),
        ] {
            for (error, code) in [(MailError::Failed, "mail_failed"), (MailError::Timeout, "mail_uncertain")] {
                let dir = sign_drafts::Dir::new();
                let (mut app, _, firm) = mount(Err(FirmError::Unknown), &dir);
                *firm.accept.lock().unwrap() = true;
                let sink = Arc::new(FakeSink::failing(1, error));
                let sign = Arc::get_mut(app.sign.as_mut().unwrap()).unwrap();
                sign.mail = Some(sink.clone());
                let store = sign.drafts.clone().unwrap();
                sign.records = Some(Arc::new(RecordStore::new(store.records_dir(), store.clone())));
                let package = serde_json::json!({"signing_order": "parallel", "title": "Synthetic Lease", "recipients": [{"name": "Signer One", "email": "signer1@example.invalid"}]});
                let created = send(app.clone(), draft_call("POST", "", serde_json::json!({"pdf": "JVBERi0xLjQKJSVFT0YK", "package": package}))).await;
                let d: serde_json::Value = serde_json::from_str(&created.1).unwrap();
                let id = d["id"].as_str().unwrap();
                let confirm = serde_json::json!({"revision": d["revision"], "destination_id": "synthetic-dest", "seal_acknowledged": true});
                assert_eq!(send(app.clone(), draft_call("POST", &format!("/{id}/send"), confirm)).await.0, StatusCode::OK);

                // The background work finishes the request and sends each message once.
                let hosted: Arc<dyn FirmForward> = Arc::new(Stub::new(vec![signer], state));
                let first = Arc::new(FakeSink::new());
                let mail: Arc<dyn MailTransport> = first.clone();
                poll_once(&store, &hosted, &mail);
                poll_once(&store, &hosted, &mail);
                let sent_first = first.deliveries().len();
                assert!(first.deliveries().iter().any(|m| m.0 == "owner@example.invalid" && m.1.contains(subject)), "{name}");

                let slot = if name == "completed_copy" { serde_json::json!("owner") } else { serde_json::json!(0) };
                let again = |confirmed: bool| {
                    let body = serde_json::json!({"kind": name, "slot": slot, "confirm_duplicate": confirmed});
                    send(app.clone(), draft_call("POST", &format!("/{id}/invitations"), body))
                };
                let entry = || {
                    let ledger = store.read(id).unwrap().submission.unwrap().ledger;
                    let e = ledger.into_iter().rfind(|e| e.kind == kind).unwrap();
                    (e.attempts, e.outcome)
                };
                assert_eq!(entry(), (1, Some(LedgerOutcome::Accepted)));
                assert_eq!(again(false).await, (StatusCode::CONFLICT, r#"{"error":"confirm_required"}"#.to_owned()));

                assert_eq!(again(true).await, (StatusCode::SERVICE_UNAVAILABLE, format!(r#"{{"error":"{code}"}}"#)), "{name}");
                assert!(sink.deliveries().is_empty());
                let expected = if code == "mail_failed" { LedgerOutcome::Failed } else { LedgerOutcome::Uncertain };
                assert_eq!(entry(), (2, Some(expected)));

                let (status, body) = again(true).await;
                assert_eq!(status, StatusCode::OK, "{name}: {body}");
                let sent = sink.deliveries();
                assert_eq!((sent.len(), sent[0].0.as_str()), (1, "owner@example.invalid"));
                assert!(sent[0].1.contains(subject));
                assert_eq!(entry(), (3, Some(LedgerOutcome::Accepted)));

                // Only staff start another attempt.
                poll_once(&store, &hosted, &mail);
                assert_eq!(first.deliveries().len(), sent_first);
            }
        }
    }

    #[tokio::test]
    async fn sign_pdf_rejection_requires_matching_identity_and_preserves_the_pdf() {
        for (reason, later, matching) in [
            ("unsupported_pdf_form", false, true),
            ("unsupported_pdf_form", false, false),
            ("signed_pdf", false, true),
            ("signed_pdf", true, true),
            ("signed_pdf", true, false),
        ] {
            let dir = sign_drafts::Dir::new();
            let (app, _, firm) = mount(Err(FirmError::Unknown), &dir);
            let (id, confirm) = saved(&app).await;
            let store = app.sign.as_ref().unwrap().drafts.as_ref().unwrap().clone();
            let original = store.read(&id).unwrap().pdf;
            let path = format!("/{id}/send");
            let retry = confirm.clone();
            let (status, body) = if later {
                let (status, body) = send(app.clone(), draft_call("POST", &path, confirm)).await;
                assert_eq!(status, StatusCode::CONFLICT, "{body}");
                assert!(body.contains("outcome_unknown"));
                *firm.pdf_refusal.lock().unwrap() = Some((reason, matching));
                send(app.clone(), draft_call("GET", &format!("/{id}/status"), serde_json::Value::Null)).await
            } else {
                *firm.pdf_refusal.lock().unwrap() = Some((reason, matching));
                send(app.clone(), draft_call("POST", &path, confirm)).await
            };
            if matching {
                assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
                assert_eq!(serde_json::from_str::<serde_json::Value>(&body).unwrap()["error"], reason);
                let provider_calls = firm.calls.lock().unwrap().len();
                for _ in 0..2 {
                    let (status, body) = send(app.clone(), draft_call("GET", &format!("/{id}/status"), serde_json::Value::Null)).await;
                    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
                    assert_eq!(serde_json::from_str::<serde_json::Value>(&body).unwrap()["error"], reason);
                }
                let (status, reopened) = send(app.clone(), draft_call("GET", &format!("/{id}"), serde_json::Value::Null)).await;
                assert_eq!(status, StatusCode::OK);
                let reopened: serde_json::Value = serde_json::from_str(&reopened).unwrap();
                assert_eq!(reopened["status"], "rejected");
                assert_eq!(reopened["pdf_rejection"], reason);
                assert_eq!(StatusCode::CONFLICT, send(app, draft_call("POST", &path, retry)).await.0);
                assert_eq!(firm.calls.lock().unwrap().len(), provider_calls);
            } else {
                assert_eq!(status, StatusCode::CONFLICT);
                assert!(body.contains("outcome_unknown"));
            }
            assert_eq!(store.read(&id).unwrap().pdf.as_slice(), original.as_slice());
        }
    }

    #[tokio::test]
    async fn a_busy_signing_service_is_not_sent_only_for_the_matching_request() {
        for matching in [true, false] {
            let dir = sign_drafts::Dir::new();
            let (app, _, firm) = mount(Err(FirmError::Unknown), &dir);
            let (id, confirm) = saved(&app).await;
            *firm.pdf_refusal.lock().unwrap() = Some(("service_busy", matching));
            let (status, body) = send(app.clone(), draft_call("POST", &format!("/{id}/send"), confirm)).await;
            let posts = || {
                let calls = firm.calls.lock().unwrap();
                calls.iter().filter(|(method, ..)| *method == linchpin_app::firm_sign::Method::Post).count()
            };
            assert_eq!(posts(), 1);
            if !matching {
                assert_eq!(status, StatusCode::CONFLICT, "{body}");
                assert!(body.contains("outcome_unknown"));
                continue;
            }
            assert_eq!((status, body.as_str()), (StatusCode::SERVICE_UNAVAILABLE, r#"{"error":"service_busy"}"#));
            let (status, reopened) = send(app.clone(), draft_call("GET", &format!("/{id}"), serde_json::Value::Null)).await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(serde_json::from_str::<serde_json::Value>(&reopened).unwrap()["status"], "not_sent");
            assert_eq!(posts(), 1, "nothing sends the request again by itself");
        }
    }

    #[tokio::test]
    async fn sign_legacy_rejected_record_reopens_with_generic_status() {
        use linchpin_app::sign_drafts::SubmissionOutcome;
        let dir = sign_drafts::Dir::new();
        let (app, _, _) = mount(Err(FirmError::Unknown), &dir);
        let (id, confirm) = saved(&app).await;
        let store = app.sign.as_ref().unwrap().drafts.as_ref().unwrap().clone();
        assert_eq!(send(app.clone(), draft_call("POST", &format!("/{id}/send"), confirm)).await.0, StatusCode::CONFLICT);
        let request = store.submission(&id, USER).unwrap().unwrap().request_id;
        store.resolve_submission(&id, USER, &request, SubmissionOutcome::Rejected(None)).unwrap();

        // The encrypted draft record has the same JSON shape as an older record without a reason.
        let saved = store.read(&id).unwrap();
        assert!(serde_json::to_value(&saved).unwrap()["submission"].get("pdf_rejection").is_none());
        let (status, reopened) = send(app.clone(), draft_call("GET", &format!("/{id}"), serde_json::Value::Null)).await;
        assert_eq!(status, StatusCode::OK);
        let reopened: serde_json::Value = serde_json::from_str(&reopened).unwrap();
        assert_eq!(reopened["status"], "rejected");
        assert!(reopened.get("pdf_rejection").is_none());

        let (status, body) = send(app, draft_call("GET", &format!("/{id}/status"), serde_json::Value::Null)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(serde_json::from_str::<serde_json::Value>(&body).unwrap()["error"], "rejected");
    }

    #[tokio::test]
    async fn malformed_post_reply_is_unknown_and_never_echoes_upstream_text() {
        for answer in [
            Ok(Reply { status: 200, body: br#"{"status":"send_accepted","error":"https://sign.example/secret"}"#.to_vec() }),
            Err(FirmError::TooLarge),
        ] {
            let dir = sign_drafts::Dir::new();
            let (app, _, _) = mount(answer, &dir);
            let (id, confirm) = saved(&app).await;
            let (status, body) = send(app, draft_call("POST", &format!("/{id}/send"), confirm)).await;
            assert_eq!(status, StatusCode::CONFLICT);
            assert_eq!(body, r#"{"error":"outcome_unknown"}"#);
        }
    }

    #[tokio::test]
    async fn missing_session_and_auth_denial_never_call_the_firm() {
        let dir = sign_drafts::Dir::new();
        let (app, auth, firm) = mount(Err(FirmError::Unknown), &dir);
        let (id, confirm) = saved(&app).await;
        let path = format!("/{id}/send");
        auth.calls.lock().unwrap().clear();
        let mut no_cookie = draft_call("POST", &path, confirm.clone());
        no_cookie.headers_mut().remove(header::COOKIE);
        assert_eq!(send(app.clone(), no_cookie).await.0, StatusCode::UNAUTHORIZED);
        assert!(auth.calls.lock().unwrap().is_empty() && firm.calls.lock().unwrap().is_empty());

        for phase in [Phase::Admission, Phase::Effect] {
            *auth.refusal.lock().unwrap() = Some((SignOperation::SubmissionSend, phase, AdmissionError::Denied));
            assert_eq!(send(app.clone(), draft_call("POST", &path, confirm.clone())).await.0, StatusCode::FORBIDDEN);
            let store = app.sign.as_ref().unwrap().drafts.as_ref().unwrap();
            assert!(store.submission(&id, USER).unwrap().is_none(), "denial at {phase:?} must not reserve a Send");
            assert!(firm.calls.lock().unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn post_requires_exact_host_origin_id_and_content_type() {
        let dir = sign_drafts::Dir::new();
        let (app, _, firm) = mount(Err(FirmError::Unknown), &dir);
        let (id, confirm) = saved(&app).await;
        let path = format!("/{id}/send");
        let cases = [
            (header::HOST, "other.example", StatusCode::MISDIRECTED_REQUEST),
            (header::ORIGIN, "https://alternate.example.invalid", StatusCode::FORBIDDEN),
            (header::CONTENT_TYPE, "text/plain", StatusCode::UNSUPPORTED_MEDIA_TYPE),
        ];
        for (key, value, want) in cases {
            for duplicate in [true, false] {
                let mut request = draft_call("POST", &path, confirm.clone());
                if duplicate {
                    request.headers_mut().append(key.clone(), value.parse().unwrap());
                } else {
                    request.headers_mut().insert(key.clone(), value.parse().unwrap());
                }
                assert_eq!(send(app.clone(), request).await.0, want, "{key}");
            }
        }
        assert_eq!(send(app, draft_call("POST", "/short/send", confirm)).await.0, StatusCode::BAD_REQUEST);
        assert!(firm.calls.lock().unwrap().is_empty());
    }

    /// Answers every fetch the same way and counts the calls.
    pub(super) struct Authority(Result<(&'static str, i64), LicenceError>, Mutex<u32>);
    impl LicenceAuthority for Authority {
        fn activate_code(&self, _: &str) -> Result<Receipt, LicenceError> {
            self.fetch()
        }
        fn activate_module(&self, _: Module, _: &str) -> Result<Receipt, LicenceError> {
            Err(LicenceError::Unavailable)
        }
        fn fetch_module(&self, _: Module) -> Result<Receipt, LicenceError> {
            Err(LicenceError::Unavailable)
        }
        fn fetch(&self) -> Result<Receipt, LicenceError> {
            *self.1.lock().unwrap() += 1;
            self.0.map(|(receipt, expires_at)| Receipt { receipt: receipt.into(), revision: 1, expires_at })
        }
    }

    const PAID: Result<(&str, i64), LicenceError> = Ok(("LP2.lp2-test.payload.sig", i64::MAX));

    /// Sends a new two-recipient draft. Returns the reply, whether a submission
    /// was reserved, the hosted POST count and the authority call count.
    async fn send_two(order: &str, answer: Result<(&'static str, i64), LicenceError>) -> ((StatusCode, String), bool, usize, u32) {
        let dir = sign_drafts::Dir::new();
        let (mut app, _, firm) = mount(Err(FirmError::NotSent), &dir);
        let authority = Arc::new(Authority(answer, Mutex::new(0)));
        app.licence = Some(Arc::new(LicenceState { authority: authority.clone(), fingerprint: "test".into(), installer: None }));
        let package = serde_json::json!({"signing_order": order, "recipients": [{"email": "a@example.invalid"}, {"email": "b@example.invalid"}]});
        let created = send(app.clone(), draft_call("POST", "", serde_json::json!({"pdf": "JVBERi0xLjQKJSVFT0YK", "package": package}))).await;
        let d: serde_json::Value = serde_json::from_str(&created.1).unwrap();
        let id = d["id"].as_str().unwrap().to_owned();
        let confirm = serde_json::json!({"revision": d["revision"], "destination_id": "synthetic-dest", "seal_acknowledged": true});
        let reply = send(app.clone(), draft_call("POST", &format!("/{id}/send"), confirm)).await;
        let reserved = app.sign.as_ref().unwrap().drafts.as_ref().unwrap().submission(&id, USER).unwrap().is_some();
        let posts = firm.calls.lock().unwrap().len();
        let calls = *authority.1.lock().unwrap();
        (reply, reserved, posts, calls)
    }

    #[tokio::test]
    async fn sequential_send_without_a_paid_plan_is_refused_before_reservation() {
        for answer in [
            Ok(("LP2.lp2-test.payload.sig", 1)),
            Ok(("LP1.other.payload.sig", i64::MAX)),
            Err(LicenceError::NotLinked),
            Err(LicenceError::NotRenewable),
        ] {
            let (reply, reserved, posts, calls) = send_two("sequential", answer).await;
            assert_eq!(reply, (StatusCode::UNPROCESSABLE_ENTITY, r#"{"error":"sequential_unavailable"}"#.into()), "{answer:?}");
            assert_eq!((reserved, posts, calls), (false, 0, 1), "{answer:?}");
        }
    }

    #[tokio::test]
    async fn sequential_send_with_an_unfinished_plan_check_can_be_retried() {
        for answer in [Err(LicenceError::RateLimited), Err(LicenceError::Unavailable)] {
            let (reply, reserved, posts, _) = send_two("sequential", answer).await;
            assert_eq!(reply, (StatusCode::SERVICE_UNAVAILABLE, r#"{"error":"plan_check_unavailable"}"#.into()), "{answer:?}");
            assert_eq!((reserved, posts), (false, 0), "{answer:?}");
        }
    }

    #[tokio::test]
    async fn paid_sequential_send_reaches_the_hosted_service() {
        let (_, reserved, posts, calls) = send_two("sequential", PAID).await;
        assert_eq!((reserved, posts, calls), (true, 1, 1));
    }

    #[tokio::test]
    async fn parallel_send_never_asks_for_the_plan() {
        let (_, _, posts, calls) = send_two("parallel", Err(LicenceError::NotLinked)).await;
        assert_eq!((posts, calls), (1, 0));
    }

    fn draft_call(method: &str, path: &str, payload: serde_json::Value) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri(format!("/app/sign/api/drafts{path}"))
            .header(header::HOST, HOST)
            .header(header::ORIGIN, ORIGIN)
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
            .header(header::AUTHORIZATION, "Bearer not-a-firm-credential")
            .header("x-linchpin-user", OTHER)
            .body(Body::from(payload.to_string()))
            .unwrap()
    }

    #[tokio::test]
    async fn lost_response_recovers_after_reopen_without_a_second_post() {
        use linchpin_app::{firm_sign::sha256_hex, sign_drafts::DraftStore};
        let mut random = [0; 16];
        getrandom::fill(&mut random).unwrap();
        let dir = std::env::temp_dir().join(format!("sign-http-{}", sha256_hex(&random)));
        let (mut app, auth, firm) = state(Err(FirmError::Unknown));
        let state = Arc::get_mut(app.sign.as_mut().unwrap()).unwrap();
        state.drafts = Some(Arc::new(DraftStore::open(&dir).unwrap()));
        let sink = Arc::new(linchpin_sendmail::FakeSink::new());
        state.mail = Some(sink.clone());
        let created = send(app.clone(), draft_call("POST", "", serde_json::json!({"pdf": "JVBERi0xLjQKJSVFT0YK", "package": {"signing_order":"parallel", "recipients":[{"email":"signer@example.invalid"}]}}))).await;
        assert_eq!(created.0, StatusCode::CREATED);
        assert!(firm.calls.lock().unwrap().is_empty());
        let draft: serde_json::Value = serde_json::from_str(&created.1).unwrap();
        let id = draft["id"].as_str().unwrap();
        let path = format!("/{id}/send");
        let confirm = serde_json::json!({"revision": draft["revision"], "destination_id": "synthetic-dest", "seal_acknowledged": true});
        assert_eq!(send(app.clone(), draft_call("POST", &path, confirm.clone())).await.1, r#"{"error":"outcome_unknown"}"#);
        let calls = firm.calls.lock().unwrap().clone();
        let [(FirmMethod::Post, request_id, user, body)] = calls.as_slice() else {
            panic!("expected one POST");
        };
        assert_eq!(user, USER);
        assert!(auth.calls.lock().unwrap().iter().any(|(op, phase, target, owner)| *op == SignOperation::SubmissionSend
            && *phase == Phase::Effect
            && target == request_id
            && owner == USER));
        Arc::get_mut(app.sign.as_mut().unwrap()).unwrap().drafts = None;
        Arc::get_mut(app.sign.as_mut().unwrap()).unwrap().drafts = Some(Arc::new(DraftStore::open(&dir).unwrap()));
        assert_eq!(send(app.clone(), draft_call("POST", &path, confirm)).await.0, StatusCode::CONFLICT);
        let response = serde_json::json!({ "request_id": request_id, "snapshot_sha256": sha256_hex(body), "status": "send_accepted", "reason": "", "signing_links": [{"url":"https://sign.example.invalid/sign/synthetic-secret"}] });
        *firm.answer.lock().unwrap() = Some(Ok(Reply { status: 200, body: response.to_string().into_bytes() }));
        let recovered = send(app.clone(), draft_call("GET", &format!("/{id}/status"), serde_json::Value::Null)).await;
        assert_eq!(recovered.0, StatusCode::OK);
        assert_eq!(serde_json::from_str::<serde_json::Value>(&recovered.1).unwrap(), serde_json::json!({"status":"send_accepted","mail":"pending"}));
        assert!(sink.deliveries().is_empty(), "status must not send mail");
        for _ in 0..2 {
            let mail = send(app.clone(), draft_call("POST", &format!("/{id}/invitations"), serde_json::json!({}))).await;
            assert_eq!(serde_json::from_str::<serde_json::Value>(&mail.1).unwrap(), serde_json::json!({"status":"send_accepted","mail":"accepted"}));
        }
        let deliveries = sink.deliveries();
        assert_eq!(deliveries.len(), 1);
        assert_eq!(deliveries[0].0, "signer@example.invalid");
        assert!(deliveries[0].1.contains("Reply-To: owner@example.invalid"));
        let store = app.sign.as_ref().unwrap().drafts.as_ref().unwrap();
        assert!(store.read(id).unwrap().pdf.is_empty());
        assert_eq!(firm.calls.lock().unwrap().iter().map(|call| call.0).collect::<Vec<_>>(), [FirmMethod::Post, FirmMethod::Get]);
        drop(app);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn get_checks_read_admission_and_maps_transport_outcomes() {
        for first in [FirmError::NotSent, FirmError::Unknown, FirmError::TooLarge, FirmError::Invalid] {
            let no_send = matches!(first, FirmError::NotSent | FirmError::Invalid);
            let dir = sign_drafts::Dir::new();
            let (app, auth, firm) = mount(Err(first), &dir);
            let (id, confirm) = saved(&app).await;
            let (status, _) = send(app.clone(), draft_call("POST", &format!("/{id}/send"), confirm)).await;
            assert_eq!(status, if no_send { StatusCode::SERVICE_UNAVAILABLE } else { StatusCode::CONFLICT });
            // A missing remote transaction is not evidence the original request was unsent.
            *firm.answer.lock().unwrap() = Some(Ok(Reply { status: 404, body: br#"{"error":"not_found"}"#.to_vec() }));
            auth.calls.lock().unwrap().clear();
            let (status, body) = send(app, draft_call("GET", &format!("/{id}/status"), serde_json::Value::Null)).await;
            assert_eq!(status, if no_send { StatusCode::OK } else { StatusCode::CONFLICT });
            assert!(body.contains(if no_send { "not_sent" } else { "outcome_unknown" }));
            let calls = auth.calls.lock().unwrap();
            assert_eq!(calls[0].0, SignOperation::SubmissionRead);
            assert_eq!(calls[0].1, Phase::Admission);
        }
    }

    #[tokio::test]
    async fn invitation_uses_firm_subject_then_draft_message_then_server_link() {
        use linchpin_app::{firm_settings::FirmSettingsStore, firm_sign::sha256_hex, sign_drafts::DraftStore};
        let mut random = [0; 16];
        getrandom::fill(&mut random).unwrap();
        let dir = std::env::temp_dir().join(format!("sign-invite-{}", sha256_hex(&random)));
        let (mut app, _, firm) = state(Err(FirmError::Unknown));
        let sign = Arc::get_mut(app.sign.as_mut().unwrap()).unwrap();
        sign.drafts = Some(Arc::new(DraftStore::open(&dir).unwrap()));
        let sink = Arc::new(linchpin_sendmail::FakeSink::new());
        sign.mail = Some(sink.clone());
        let settings = Arc::new(FirmSettingsStore::open(&dir).unwrap());
        settings
            .update(|mut s| {
                s.firm_name = Some("Synthetic Law LLP".into());
                s.invite_subject = Some("Sign {document_title} for {firm_name}".into());
                s.invite_message = Some("Firm default from {sender_name}.".into());
                s
            })
            .unwrap();
        app.firm_settings = Some(settings.clone());
        let package = serde_json::json!({"signing_order":"parallel", "title":"Synthetic Lease", "message":"Draft note from {sender_name}.", "recipients":[{"email":"signer@example.invalid"}]});
        let created = send(app.clone(), draft_call("POST", "", serde_json::json!({"pdf": "JVBERi0xLjQKJSVFT0YK", "package": package}))).await;
        assert_eq!(created.0, StatusCode::CREATED);
        let draft: serde_json::Value = serde_json::from_str(&created.1).unwrap();
        let id = draft["id"].as_str().unwrap();
        let confirm = serde_json::json!({"revision": draft["revision"], "destination_id": "synthetic-dest", "seal_acknowledged": true});
        send(app.clone(), draft_call("POST", &format!("/{id}/send"), confirm)).await;
        let calls = firm.calls.lock().unwrap().clone();
        let [(FirmMethod::Post, request_id, _, body)] = calls.as_slice() else { panic!("expected one POST") };
        let response = serde_json::json!({ "request_id": request_id, "snapshot_sha256": sha256_hex(body), "status": "send_accepted", "reason": "", "signing_links": [{"url":"https://sign.example.invalid/sign/synthetic-secret"}] });
        *firm.answer.lock().unwrap() = Some(Ok(Reply { status: 200, body: response.to_string().into_bytes() }));
        send(app.clone(), draft_call("GET", &format!("/{id}/status"), serde_json::Value::Null)).await;
        send(app.clone(), draft_call("POST", &format!("/{id}/invitations"), serde_json::json!({}))).await;
        let deliveries = sink.deliveries();
        assert_eq!(deliveries.len(), 1);
        let mail = &deliveries[0].1;
        assert!(mail.contains("\r\nSubject: Sign Synthetic Lease for Synthetic Law LLP\r\n"));
        let at = |needle: &str| mail.find(needle).unwrap_or_else(|| panic!("missing {needle}"));
        // The stub firm always returns "synthetic-token"; recipient_link does not go to the network.
        assert!(at("Draft note from Synthetic Owner.") < at("https://sign.example.invalid/sign/synthetic-token"));
        assert!(!mail.contains("Firm default"), "the draft message wins over the firm default");
        drop(app);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn defaults_endpoint_returns_firm_message_or_built_in_default() {
        use linchpin_app::{firm_settings::FirmSettingsStore, firm_sign::sha256_hex, invite_template::DEFAULT_MESSAGE, sign_drafts::DraftStore};
        let mut random = [0; 16];
        getrandom::fill(&mut random).unwrap();
        let dir = std::env::temp_dir().join(format!("sign-defaults-{}", sha256_hex(&random)));
        let (mut app, _, _) = state(Err(FirmError::Unknown));
        Arc::get_mut(app.sign.as_mut().unwrap()).unwrap().drafts = Some(Arc::new(DraftStore::open(&dir).unwrap()));
        let get = || {
            Request::builder()
                .uri("/app/sign/api/defaults")
                .header(header::HOST, HOST)
                .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
                .body(Body::empty())
                .unwrap()
        };
        let res = routes(app.clone()).oneshot(get()).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()[header::CACHE_CONTROL], "no-store");
        let body = axum::body::to_bytes(res.into_body(), 1 << 16).await.unwrap();
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&body).unwrap()["message"], DEFAULT_MESSAGE);

        let settings = Arc::new(FirmSettingsStore::open(&dir).unwrap());
        settings
            .update(|mut s| {
                s.invite_message = Some("Firm text from {sender_name}.".into());
                s
            })
            .unwrap();
        app.firm_settings = Some(settings);
        let res = routes(app).oneshot(get()).await.unwrap();
        let body = axum::body::to_bytes(res.into_body(), 1 << 16).await.unwrap();
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&body).unwrap()["message"], "Firm text from {sender_name}.");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn corrupt_configured_settings_defaults_is_503_not_builtin() {
        use linchpin_app::{firm_settings::FirmSettingsStore, invite_template::DEFAULT_MESSAGE};
        let dir = sign_drafts::Dir::new();
        let (mut app, _, _) = sign_relay::mount(Err(FirmError::Unknown), &dir);
        app.firm_settings = Some(Arc::new(FirmSettingsStore::open(&dir.0).unwrap()));
        std::fs::write(dir.0.join("firm-settings.bin"), b"not a record").unwrap();
        let res = routes(app).oneshot(sign_defaults_get()).await.unwrap();
        assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(res.headers()[header::CACHE_CONTROL], "no-store");
        let body = axum::body::to_bytes(res.into_body(), 1 << 16).await.unwrap();
        let body = String::from_utf8(body.to_vec()).unwrap();
        assert!(body.contains("firm_settings_unavailable"));
        assert!(!body.contains(DEFAULT_MESSAGE), "corrupt settings must not fall back to the built-in text");
    }

    #[tokio::test]
    async fn corrupt_settings_send_is_503_before_any_submission() {
        use linchpin_app::{firm_settings::FirmSettingsStore, sign_drafts::DraftStore};
        let dir = sign_drafts::Dir::new();
        let (mut app, auth, firm) = mount(Err(FirmError::Unknown), &dir);
        let sink = Arc::new(linchpin_sendmail::FakeSink::new());
        Arc::get_mut(app.sign.as_mut().unwrap()).unwrap().mail = Some(sink.clone());
        let (id, confirm) = saved(&app).await;
        std::fs::write(dir.0.join("firm-settings.bin"), b"not a record").unwrap();
        app.firm_settings = Some(Arc::new(FirmSettingsStore::open(&dir.0).unwrap()));
        auth.calls.lock().unwrap().clear();
        let res = routes(app).oneshot(draft_call("POST", &format!("/{id}/send"), confirm)).await.unwrap();
        assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(res.headers()[header::CACHE_CONTROL], "no-store");
        let body = axum::body::to_bytes(res.into_body(), 1 << 16).await.unwrap();
        assert_eq!(body.as_ref(), br#"{"error":"firm_settings_unavailable"}"#);
        assert!(firm.calls.lock().unwrap().is_empty(), "no firm submission");
        let drafts = DraftStore::open(&dir.0).unwrap();
        assert!(drafts.read(&id).unwrap().submission.is_none(), "no local submission reservation");
        assert!(sink.deliveries().is_empty(), "no mail delivered");
    }

    fn sign_defaults_get() -> Request<Body> {
        Request::builder()
            .uri("/app/sign/api/defaults")
            .header(header::HOST, HOST)
            .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
            .body(Body::empty())
            .unwrap()
    }
}

// ── #383: destination in the admin Sign section and the signed-in shell header ──

mod destination_shell {
    use super::*;
    use linchpin_app::firm_settings::FirmSettingsStore;
    use linchpin_auth_client::admission::{Phase, SignOperation};

    fn store() -> (Arc<FirmSettingsStore>, std::path::PathBuf) {
        let mut raw = [0u8; 8];
        getrandom::fill(&mut raw).unwrap();
        let suffix: String = raw.iter().map(|b| format!("{b:02x}")).collect();
        let root = std::env::temp_dir().join(format!("linchpin-app-dest-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let dir = root.join(suffix);
        (Arc::new(FirmSettingsStore::open(&dir).unwrap()), dir)
    }

    /// Sign-enabled app with an admin session and an optional firm store.
    fn sign_app(store: Option<Arc<FirmSettingsStore>>, dir: &sign_drafts::Dir) -> (AppState, Arc<sign_relay::Auth>, Arc<sign_relay::Firm>) {
        let (mut app, auth, firm) = sign_relay::mount(Ok(linchpin_app::share::Reply { status: 200, body: vec![] }), dir);
        app.firm_settings = store;
        (app, auth, firm)
    }

    fn admin_get() -> Request<Body> {
        sign_get("/app/admin/signing")
    }

    fn sign_get(path: &str) -> Request<Body> {
        Request::builder()
            .uri(path)
            .header(header::HOST, HOST)
            .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
            .body(Body::empty())
            .unwrap()
    }

    fn state(bridge: Arc<dyn Exchange>, store: Option<Arc<FirmSettingsStore>>) -> AppState {
        AppState {
            bridge,
            expected_hostname: Arc::from(HOST),
            plan: Some(Arc::new(StubPlan)),
            share: None,
            sign: None,
            licence: None,
            firm_settings: store,
            mail: None,
            firm_reviews: Arc::default(),
            credential_checks: Default::default(),
            deployment_id: None,
            auth_installation_id: "lpa_test".into(),
            sign_installation_id: None,
            members: None,
            share_management: None,
            assistant: None,
            capture: None,
            plugins: None,
            draft: None,
            convert: None,
            finance: None,
            time: None,
        }
    }

    #[tokio::test]
    async fn admin_sign_section_shows_the_destination_and_email_state() {
        let dir = sign_drafts::Dir::new();
        let (app, _, _) = sign_app(None, &dir);
        let (_, body) = send(app, admin_get()).await;
        assert!(body.contains("<dt>Filing destination</dt><dd>Synthetic Destination</dd>"), "{body}");
        assert!(body.contains("<dt>Email</dt><dd>Ready. Checked <time datetime=\"20"), "{body}");
    }

    #[tokio::test]
    async fn admin_sign_section_says_not_permitted_when_admission_denies_disclosure() {
        let dir = sign_drafts::Dir::new();
        let (app, auth, _) = sign_app(None, &dir);
        sign_relay::refuse(&auth, SignOperation::DraftList, Phase::Disclosure);
        let (status, body) = send(app, admin_get()).await;
        assert_eq!(status, StatusCode::OK, "admin page must still render");
        assert!(body.contains("Not permitted for this account."), "{body}");
        assert!(!body.contains("synthetic-dest"), "denied destination must not be disclosed");
        assert!(!body.contains("Synthetic Destination"));
        assert!(!body.contains(" Checked 20"));
    }

    #[tokio::test]
    async fn admin_sign_section_says_unavailable_when_the_firm_fails() {
        let dir = sign_drafts::Dir::new();
        let (app, _, firm) = sign_app(None, &dir);
        sign_relay::fail_destination(&firm);
        let (_, body) = send(app, admin_get()).await;
        assert!(body.contains("<dd>Unavailable</dd>"), "{body}");
        assert!(!body.contains("synthetic-dest"));
        assert!(!body.contains(" Checked 20"));
    }

    #[tokio::test]
    async fn admin_sign_section_has_no_check_time_when_sign_is_not_configured() {
        let (_, body) = send(state(Arc::new(Stub(true)), None), admin_get()).await;
        assert!(body.contains("Sign is not set up on this server."), "{body}");
        assert!(!body.contains(" Checked 20"), "{body}");
    }

    #[tokio::test]
    async fn only_the_system_page_shows_identifiers() {
        let dir = sign_drafts::Dir::new();
        let (app, _, _) = sign_app(None, &dir);
        let (_, body) = send(app.clone(), admin_get()).await;
        assert!(body.contains("Linchpin sets the filing destination."), "{body}");
        let (_, firm) = send(app.clone(), sign_get("/app/admin/firm")).await;
        for page in [&body, &firm] {
            assert!(!page.contains("lpa_test") && !page.contains("Technical details"), "{page}");
        }
        let (_, system) = send(app, sign_get("/app/admin/system")).await;
        assert!(system.contains("<code>tls</code>"), "{system}");
        assert!(system.contains("Technical details</h2>") && system.contains("<dt>Auth installation ID</dt><dd><code>lpa_"), "{system}");
        assert_eq!(system.matches("<dt>Firm hostname</dt>").count(), 1, "hostname row must appear once");
        assert!(!system.contains("(Shown)") && !system.contains("(Status)"), "{system}");
    }

    #[tokio::test]
    async fn destination_route_uses_the_same_admission_path() {
        let dir = sign_drafts::Dir::new();
        let (app, auth, _) = sign_app(None, &dir);
        sign_relay::refuse(&auth, SignOperation::DraftList, Phase::Disclosure);
        let (status, body) = send(app, sign_get("/app/sign/api/destination")).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(!body.contains("synthetic-dest"));
    }

    #[tokio::test]
    async fn shell_header_shows_escaped_firm_name_on_non_admin_pages() {
        let (store, dir) = store();
        set_firm_name(&store, "<img src=x onerror=alert(1)> & Co");
        let (_, body) = send(state(Arc::new(StaffStub), Some(store)), sign_get("/app/profile")).await;
        assert!(body.contains("&lt;img src=x onerror=alert(1)&gt; &amp; Co"), "{body}");
        assert!(body.contains("<p class=\"firm-name\">&lt;img src=x onerror=alert(1)&gt; &amp; Co</p>"), "{body}");
        assert!(!body.contains("<img src=x"), "firm name must be escaped");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn shell_header_shows_unavailable_for_a_corrupt_store() {
        let (store, dir) = store();
        std::fs::write(dir.join("firm-settings.bin"), b"not a record").unwrap();
        let (_, body) = send(state(Arc::new(StaffStub), Some(store)), sign_get("/app/profile")).await;
        assert!(body.contains("<p class=\"firm-name\">Firm name unavailable</p>"), "{body}");
        assert!(!body.contains("Firm name not set"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn no_plan_admin_pages_still_show_firm_and_sign() {
        let (store, dir) = store();
        let mut app = state(Arc::new(Stub(true)), Some(store));
        app.plan = None;
        let (status, body) = send(app.clone(), sign_get("/app/admin/firm")).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("action=\"/app/admin/firm/save\""));
        let (_, body) = send(app, admin_get()).await;
        assert!(body.contains("<h1>Signing</h1>") && body.contains("id=\"h-invite\""));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

// ── People (#385, phase A) ───────────────────────────────────────────────────

mod people {
    use super::*;
    use linchpin_app::people::{
        Member, MemberLink, MemberPasskey, Members, ShareAdd, ShareEnrolment, ShareManagement, ShareManagementError, ShareSender,
    };
    use std::sync::Mutex;

    const UID: &str = "0123456789abcdef0123456789abcdef";
    const OTHER: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const DID: &str = "fedcba9876543210fedcba9876543210";
    const PID: &str = "00112233445566778899aabbccddeeff";
    const OTHER_SESSION: &str = "1111111111111111111111111111111111111111111111111111111111111111";

    #[derive(Default)]
    struct Fake {
        calls: Mutex<Vec<String>>,
        admin_result: Mutex<Option<AuthError>>,
        strict: Mutex<bool>,
        inactive: Mutex<bool>,
        staff: Mutex<bool>,
        list_fails: Mutex<bool>,
        extra_member: Mutex<bool>,
        extra_passkey: Mutex<bool>,
        extra_link: Mutex<bool>,
        no_passkeys: Mutex<bool>,
        no_links: Mutex<bool>,
        draft_link: Mutex<bool>,
        draft_links_fail: Mutex<bool>,
        draft_limit: Mutex<bool>,
        /// Lists the administrator that is signed in, too.
        caller: Mutex<bool>,
    }
    impl Fake {
        fn log(&self, s: String) {
            self.calls.lock().unwrap().push(s);
        }
        fn calls(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }
        fn mutations(&self) -> Vec<String> {
            self.calls().into_iter().filter(|c| c != "list").collect()
        }
    }
    impl Members for Fake {
        fn list(&self, _: &Secret) -> AuthResult<Vec<Member>> {
            self.log("list".into());
            if *self.list_fails.lock().unwrap() {
                return Err(AuthError::Unavailable);
            }
            let mut members = vec![Member {
                id: UID.into(),
                email: "a@example.invalid".into(),
                display_name: "Ada <b>".into(),
                is_admin: !*self.staff.lock().unwrap(),
                active: !*self.inactive.lock().unwrap(),
                created_at: 0,
            }];
            if *self.extra_member.lock().unwrap() {
                members.push(Member {
                    id: OTHER.into(),
                    email: "other@example.invalid".into(),
                    display_name: "Other".into(),
                    is_admin: true,
                    active: true,
                    created_at: 0,
                });
            }
            if *self.caller.lock().unwrap() {
                members.push(Member {
                    id: ADMIN_ID.into(),
                    email: "caller@example.invalid".into(),
                    display_name: "Caller".into(),
                    is_admin: true,
                    active: true,
                    created_at: 0,
                });
            }
            Ok(members)
        }
        fn add(&self, _: &Secret, email: &str, name: &str, admin: bool) -> AuthResult<String> {
            self.log(format!("add {email} {name} {admin}"));
            Ok(UID.into())
        }
        fn set_active(&self, _: &Secret, id: &str, active: bool) -> AuthResult<()> {
            self.log(format!("active {id} {active}"));
            Ok(())
        }
        fn set_admin(&self, _: &Secret, id: &str, admin: bool) -> AuthResult<()> {
            self.log(format!("admin {id} {admin}"));
            self.admin_result.lock().unwrap().take().map_or(Ok(()), Err)
        }
        fn recovery(&self, _: &Secret, id: &str) -> AuthResult<Secret> {
            self.log(format!("recovery {id}"));
            Ok(Secret::from_string("SYNTH-RECOVERY-CODE".into()))
        }
        fn links(&self, _: &Secret, _: &str) -> AuthResult<Vec<MemberLink>> {
            if *self.no_links.lock().unwrap() {
                return Ok(vec![]);
            }
            let mut links = vec![MemberLink { caller_id: DID.into(), display_name: "Bo".into(), email: "bo@example.invalid".into(), created_at: 0 }];
            if *self.extra_link.lock().unwrap() {
                links.push(MemberLink { caller_id: OTHER.into(), display_name: "Cy".into(), email: "cy@example.invalid".into(), created_at: 0 });
            }
            Ok(links)
        }
        fn grant_link(&self, _: &Secret, caller: &str, owner: &str) -> AuthResult<()> {
            self.log(format!("grant {caller} {owner}"));
            Ok(())
        }
        fn revoke_link(&self, _: &Secret, caller: &str, owner: &str) -> AuthResult<()> {
            self.log(format!("unlink {caller} {owner}"));
            Ok(())
        }
        fn draft_links(&self, _: &Secret, owner: &str) -> AuthResult<Vec<MemberLink>> {
            if *self.draft_links_fail.lock().unwrap() {
                return Err(AuthError::Unavailable);
            }
            let link = MemberLink { caller_id: OTHER.into(), display_name: "Dee <i>".into(), email: "dee@example.invalid".into(), created_at: 0 };
            Ok((owner == UID && *self.draft_link.lock().unwrap()).then_some(link).into_iter().collect())
        }
        fn grant_draft_link(&self, _: &Secret, caller: &str, owner: &str) -> AuthResult<()> {
            self.log(format!("draft_grant {caller} {owner}"));
            if *self.draft_limit.lock().unwrap() { Err(AuthError::Conflict("draft_link_limit_reached")) } else { Ok(()) }
        }
        fn revoke_draft_link(&self, _: &Secret, caller: &str, owner: &str) -> AuthResult<()> {
            self.log(format!("draft_unlink {caller} {owner}"));
            Ok(())
        }
        fn passkeys(&self, _: &Secret, _: &str) -> AuthResult<Vec<MemberPasskey>> {
            if *self.no_passkeys.lock().unwrap() {
                return Ok(vec![]);
            }
            let mut passkeys = vec![MemberPasskey { id: PID.into(), rp_id: "example.invalid".into(), created_at: 0 }];
            if *self.extra_passkey.lock().unwrap() {
                passkeys.push(MemberPasskey { id: OTHER.into(), rp_id: "other.invalid".into(), created_at: 0 });
            }
            Ok(passkeys)
        }
        fn remove_passkey(&self, _: &Secret, id: &str) -> AuthResult<()> {
            self.log(format!("remove_passkey {id}"));
            Ok(())
        }
        fn strict_new_device(&self, _: &Secret) -> AuthResult<bool> {
            Ok(*self.strict.lock().unwrap())
        }
        fn set_strict_new_device(&self, _: &Secret, enabled: bool) -> AuthResult<()> {
            self.log(format!("policy {enabled}"));
            *self.strict.lock().unwrap() = enabled;
            Ok(())
        }
    }

    #[derive(Default)]
    struct FakeShare {
        disabled: Mutex<bool>,
        calls: Mutex<Vec<String>>,
        unavailable: bool,
        add_disabled: bool,
        no_sender: Mutex<bool>,
        revoked: Mutex<bool>,
        second_device: Mutex<bool>,
    }
    impl ShareManagement for FakeShare {
        fn senders(&self, _: Secret) -> Result<Vec<ShareSender>, ShareManagementError> {
            if self.unavailable {
                return Err(ShareManagementError::Unavailable);
            }
            if *self.no_sender.lock().unwrap() {
                return Ok(vec![]);
            }
            Ok(vec![ShareSender {
                sender_id: "snd_test".into(),
                display_name: "Ada".into(),
                linked: true,
                auth_user_id: Some(UID.into()),
                disabled_at: (*self.disabled.lock().unwrap()).then_some(1),
            }])
        }
        fn add_sender(&self, _: Secret, auth_user_id: &str, _: &str) -> Result<ShareAdd, ShareManagementError> {
            self.calls.lock().unwrap().push(format!("add {auth_user_id}"));
            if self.add_disabled { Ok(ShareAdd::Disabled("snd_test".into())) } else { Ok(ShareAdd::Created) }
        }
        fn disable_sender(&self, _: Secret, sender_id: &str) -> Result<(), ShareManagementError> {
            self.calls.lock().unwrap().push(format!("disable {sender_id}"));
            *self.disabled.lock().unwrap() = true;
            Ok(())
        }
        fn enable_sender(&self, _: Secret, sender_id: &str) -> Result<(), ShareManagementError> {
            self.calls.lock().unwrap().push(format!("enable {sender_id}"));
            *self.disabled.lock().unwrap() = false;
            Ok(())
        }
        fn enrolment_code(&self, _: Secret, _: &str) -> Result<ShareEnrolment, ShareManagementError> {
            self.calls.lock().unwrap().push("code".into());
            Ok(ShareEnrolment { code: "SYNTH-SHARE-CODE".into(), expires_at: 0 })
        }
        fn devices(&self, _: Secret, _: &str) -> Result<Vec<linchpin_app::people::ShareDevice>, ShareManagementError> {
            let revoked = *self.revoked.lock().unwrap();
            let mut devices = vec![linchpin_app::people::ShareDevice {
                device_id: "dev_live".into(),
                sender_id: "snd_test".into(),
                name: "Laptop".into(),
                created_at: 0,
                revoked_at: revoked.then_some(1),
            }];
            if *self.second_device.lock().unwrap() {
                devices.push(linchpin_app::people::ShareDevice {
                    device_id: "dev_second".into(),
                    sender_id: "snd_test".into(),
                    name: "Tablet".into(),
                    created_at: 0,
                    revoked_at: None,
                });
            }
            devices.push(linchpin_app::people::ShareDevice {
                device_id: "dev_revoked".into(),
                sender_id: "snd_test".into(),
                name: "Old phone".into(),
                created_at: 0,
                revoked_at: Some(1),
            });
            Ok(devices)
        }
        fn revoke_device(&self, _: Secret, device_id: &str) -> Result<(), ShareManagementError> {
            self.calls.lock().unwrap().push(format!("revoke {device_id}"));
            Ok(())
        }
    }

    fn state(admin: bool, fake: &Arc<Fake>) -> AppState {
        let mut s = if admin { make_state(true) } else { make_staff_state() };
        s.members = Some(fake.clone());
        s
    }

    fn state_with_share(admin: bool, fake: &Arc<Fake>, share: Arc<FakeShare>) -> AppState {
        let mut state = state(admin, fake);
        state.share_management = Some(share);
        state
    }

    /// Like a browser, a POST without another `origin` names this deployment.
    fn call(method: &str, uri: &str, body: &'static str, origin: Option<&str>) -> Request<Body> {
        let origin = origin.or((method == "POST").then_some(ORIGIN));
        let mut b = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::HOST, HOST)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::COOKIE, format!("__Host-auth-session={SESSION}"));
        if let Some(o) = origin {
            b = b.header(header::ORIGIN, o);
        }
        b.body(Body::from(body)).unwrap()
    }

    #[tokio::test]
    async fn staff_are_refused_every_people_route_without_reaching_auth() {
        let fake = Arc::new(Fake::default());
        for (m, p) in [
            ("GET", "/app/admin/people".to_string()),
            ("POST", "/app/admin/people/add".into()),
            ("POST", format!("/app/admin/people/{UID}/recovery")),
        ] {
            let (s, _) = send(state(false, &fake), call(m, &p, "email=a%40b.invalid&display_name=x&is_admin=0", None)).await;
            assert_eq!(s, StatusCode::FORBIDDEN, "{p}");
        }
        let (s, _) = send(state(false, &fake), call("POST", &format!("/app/admin/people/{UID}/share/sender"), "action=add", None)).await;
        assert_eq!(s, StatusCode::FORBIDDEN);
        assert!(fake.calls().is_empty());
    }

    #[tokio::test]
    async fn admin_list_escapes_names() {
        let fake = Arc::new(Fake::default());
        let (s, body) = send(state(true, &fake), call("GET", "/app/admin/people", "", None)).await;
        assert!(body.contains("tabindex=\"0\"><table class=\"list-table\" "), "the table must scroll inside the page on a phone");
        assert_eq!(s, StatusCode::OK);
        assert!(
            body.contains("<details class=\"reveal\"><summary class=\"quiet-button\">"),
            "the form to add a member stays closed until a person opens it"
        );
        assert!(body.contains("a@example.invalid") && body.contains("Ada &lt;b&gt;") && !body.contains("Ada <b>"));
    }

    #[tokio::test]
    async fn add_and_role_promotion_redirect_and_reach_auth() {
        let fake = Arc::new(Fake::default());
        let res = routes(state(true, &fake))
            .oneshot(call("POST", "/app/admin/people/add", "email=n%40example.invalid&display_name=New&is_admin=1", None))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        let res = routes(state(true, &fake)).oneshot(call("POST", &format!("/app/admin/people/{UID}/role"), "is_admin=1", None)).await.unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        assert_eq!(fake.calls(), ["add n@example.invalid New true", &format!("admin {UID} true")]);
    }

    /// Firm mail that a program takes (`true`) or refuses.
    fn mail(dir: &std::path::Path, takes: bool) -> Arc<linchpin_sendmail::FirmMail> {
        use std::os::unix::fs::PermissionsExt as _;
        let setting = dir.join(format!("mail-{takes}.json"));
        let program = if takes { concat!(env!("CARGO_MANIFEST_DIR"), "/tests/it/mail-program.sh") } else { "/nonexistent/mail-program" };
        std::fs::write(&setting, serde_json::json!({ "executable": program }).to_string()).unwrap();
        std::fs::set_permissions(&setting, std::fs::Permissions::from_mode(0o600)).unwrap();
        Arc::new(linchpin_sendmail::FirmMail::sign(linchpin_sendmail::MailSource::File(setting)))
    }

    #[tokio::test]
    async fn a_new_person_gets_an_invitation_and_the_state_follows_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(linchpin_app::firm_settings::FirmSettingsStore::open(&dir.path().join("firm")).unwrap());
        let fake = Arc::new(Fake::default());
        *fake.caller.lock().unwrap() = true;
        let app = |takes: Option<bool>| {
            let mail = takes.map(|takes| mail(dir.path(), takes));
            AppState { mail, firm_settings: Some(store.clone()), ..state(true, &fake) }
        };
        let to = async |app: AppState, path: &str, body: &'static str| {
            let response = routes(app).oneshot(call("POST", path, body, None)).await.unwrap();
            assert_eq!(response.status(), StatusCode::SEE_OTHER);
            response.headers()[header::LOCATION].to_str().unwrap().to_owned()
        };
        const ADD: &str = "/app/admin/people/add";
        const NEW: &str = "email=n%40example.invalid&display_name=New&is_admin=0&invite=1&from=onboarding";
        let (member, send_again) = (format!("/app/admin/people/{UID}"), format!("/app/admin/people/{UID}/invite"));

        // The box is on, and the mail server refuses the message: the person is added, and the page says what happened.
        assert_eq!(to(app(Some(false)), ADD, NEW).await, "/app/admin/onboarding?done=member_invite_failed");
        let (_, body) = send(app(Some(false)), call("GET", "/app/admin/onboarding?done=member_invite_failed", "", None)).await;
        assert!(body.contains("Member added, but the invitation was not sent.") && body.contains("id=\"step-people\" open"));
        let (_, body) = send(app(Some(false)), call("GET", "/app/admin/people?from=onboarding", "", None)).await;
        assert!(body.contains("Invite failed") && body.contains("name=\"invite\" value=\"1\" checked"));
        // Send again works.
        let (_, body) = send(app(Some(true)), call("GET", &member, "", None)).await;
        assert!(body.contains("Send again") && body.contains("Ada &lt;b&gt;") && !body.contains("Ada <b>"));
        assert_eq!(to(app(Some(true)), &send_again, "").await, format!("{member}?done=invite_sent"));
        let (_, body) = send(app(Some(true)), call("GET", "/app/admin/people", "", None)).await;
        assert!(body.contains("Invited") && !body.contains("Invite failed"));
        // The first visit of the person ends the invitation.
        store.record_visit(UID).unwrap();
        let (_, body) = send(app(Some(true)), call("GET", "/app/admin/people", "", None)).await;
        assert!(!body.contains("Invited"));
        // The box is off: no message and no state.
        assert_eq!(to(app(Some(true)), ADD, "email=n%40example.invalid&display_name=New&is_admin=0").await, "/app/admin/people?done=member_added");
        assert!(store.read().unwrap().member_invites.is_empty());
        // Email is off: no box, and the text to copy.
        let (_, body) = send(app(None), call("GET", "/app/admin/people", "", None)).await;
        assert!(body.contains("Email is not set up.") && !body.contains("name=\"invite\""));
        let (_, body) = send(app(None), call("GET", &member, "", None)).await;
        assert!(body.contains("id=\"invite-text\"") && body.contains(&format!("https://{HOST}/app/")) && !body.contains(&send_again));
    }

    #[tokio::test]
    async fn only_an_administrator_on_this_page_sends_an_invitation() {
        let fake = Arc::new(Fake::default());
        let path = format!("/app/admin/people/{UID}/invite");
        assert_eq!(send(state(false, &fake), call("POST", &path, "", None)).await.0, StatusCode::FORBIDDEN);
        assert_eq!(send(state(true, &fake), call("POST", &path, "", Some("https://evil.example"))).await.0, StatusCode::FORBIDDEN);
        assert_eq!(send(state(true, &fake), call("POST", "/app/admin/people/x/invite", "", None)).await.0, StatusCode::NOT_FOUND);
        assert!(fake.calls().is_empty());
    }

    #[tokio::test]
    async fn the_first_visit_ends_the_invitation_of_that_person_only() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(linchpin_app::firm_settings::FirmSettingsStore::open(&dir.path().join("firm")).unwrap());
        store.record_invite(ADMIN_ID, true).unwrap();
        store.record_invite(UID, true).unwrap();
        let app = AppState { firm_settings: Some(store.clone()), ..make_state(true) };
        assert_eq!(send(app, call("GET", "/app/", "", None)).await.0, StatusCode::OK);
        assert_eq!(store.read().unwrap().member_invites.iter().map(|i| i.user_id.as_str()).collect::<Vec<_>>(), [UID]);
    }

    /// The caller of these pages is the member itself, so a visit to Home is a visit of that member.
    #[tokio::test]
    async fn an_invitation_to_a_person_who_uses_linchpin_does_not_change_the_state() {
        struct Caller;
        impl Exchange for Caller {
            fn exchange(&self, _: Secret) -> AuthResult<()> {
                Ok(())
            }
            fn exchange_identity(&self, _: Secret) -> AuthResult<(String, bool)> {
                Ok((UID.to_owned(), true))
            }
        }
        let member = format!("/app/admin/people/{UID}");
        // With an invitation before the first visit, and without one.
        for invited_before in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(linchpin_app::firm_settings::FirmSettingsStore::open(&dir.path().join("firm")).unwrap());
            if invited_before {
                store.record_invite(UID, true).unwrap();
            }
            let fake = Arc::new(Fake::default());
            let app = |takes| AppState {
                bridge: Arc::new(Caller),
                mail: Some(mail(dir.path(), takes)),
                firm_settings: Some(store.clone()),
                ..state(true, &fake)
            };
            assert_eq!(send(app(true), call("GET", "/app/", "", None)).await.0, StatusCode::OK);
            for takes in [true, false] {
                assert_eq!(send(app(takes), call("POST", &format!("{member}/invite"), "", None)).await.0, StatusCode::SEE_OTHER);
                let (_, people) = send(app(takes), call("GET", "/app/admin/people", "", None)).await;
                assert!(people.contains("Active") && !people.contains("Invited") && !people.contains("Invite failed"), "{people}");
                let (_, record) = send(app(takes), call("GET", &member, "", None)).await;
                assert!(record.contains("Send invitation") && !record.contains("Send again"), "{record}");
            }
        }
    }

    #[tokio::test]
    async fn last_active_admin_refusal_is_shown_as_conflict() {
        let fake = Arc::new(Fake::default());
        let confirm = format!("/app/admin/people/{UID}/role/confirm?is_admin=0");
        let (status, body) = send(state(true, &fake), call("GET", &confirm, "", None)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("last active administrator") && body.contains("data-guard"));
        let token = confirm_token(&body);
        *fake.admin_result.lock().unwrap() = Some(AuthError::LastActiveAdmin);
        let (s, body) = send(state(true, &fake), post_owned(&format!("/app/admin/people/{UID}/role"), format!("is_admin=0&confirm={token}"))).await;
        assert_eq!(s, StatusCode::CONFLICT);
        assert!(body.contains("last active administrator"));
    }

    #[tokio::test]
    async fn recovery_code_is_shown_once_uncached() {
        let fake = Arc::new(Fake::default());
        let res = routes(state(true, &fake)).oneshot(call("POST", &format!("/app/admin/people/{UID}/recovery"), "", None)).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()[header::CACHE_CONTROL], "no-store");
        let body = String::from_utf8_lossy(&axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap()).into_owned();
        assert!(body.contains("SYNTH-RECOVERY-CODE"));
    }

    #[tokio::test]
    async fn cross_origin_posts_and_malformed_ids_never_reach_auth() {
        let fake = Arc::new(Fake::default());
        let (s, _) = send(state(true, &fake), call("POST", &format!("/app/admin/people/{UID}/recovery"), "", Some("https://evil.example"))).await;
        assert_eq!(s, StatusCode::FORBIDDEN);
        let mut no_origin = call("POST", "/app/admin/people/add", "email=n%40example.invalid&display_name=New&is_admin=1", None);
        no_origin.headers_mut().remove(header::ORIGIN);
        assert_eq!(send(state(true, &fake), no_origin).await.0, StatusCode::FORBIDDEN);
        let (s, _) = send(state(true, &fake), call("POST", "/app/admin/people/not-an-id/role", "is_admin=1", None)).await;
        assert_eq!(s, StatusCode::NOT_FOUND);
        let remove = format!("/app/admin/people/{UID}/passkeys/{PID}/remove");
        let (s, _) = send(state(true, &fake), post_owned(&remove, format!("confirm={}", "x".repeat(8192)))).await;
        assert_eq!(s, StatusCode::PAYLOAD_TOO_LARGE);
        assert!(fake.calls().is_empty());
    }

    #[tokio::test]
    async fn disabling_needs_confirmation_before_the_post() {
        let fake = Arc::new(Fake::default());
        let (s, body) = send(state(true, &fake), call("GET", &format!("/app/admin/people/{UID}/state/confirm?action=disable"), "", None)).await;
        assert_eq!(s, StatusCode::OK);
        assert!(body.contains("<form") && body.contains("data-guard") && body.contains("Active → Disabled"));
        assert!(body.contains("Ada &lt;b&gt;") && body.contains("a@example.invalid"));
        assert_eq!(fake.mutations(), Vec::<String>::new(), "confirm pages change nothing");
    }

    #[tokio::test]
    async fn role_and_link_confirm_pages_are_admin_only_and_render_confirm() {
        let fake = Arc::new(Fake::default());
        let role = format!("/app/admin/people/{UID}/role/confirm?is_admin=0");
        let link = format!("/app/admin/people/{UID}/links/confirm?caller_id={DID}");
        for p in [&role, &link] {
            let (s, _) = send(state(false, &fake), call("GET", p, "", None)).await;
            assert_eq!(s, StatusCode::FORBIDDEN, "{p}");
            let (s, body) = send(state(true, &fake), call("GET", p, "", None)).await;
            assert_eq!(s, StatusCode::OK, "{p}");
            assert!(body.contains("<form") && body.contains("type=\"submit\"") && body.contains("Cancel"), "{p}");
        }
        let (_, body) = send(state(true, &fake), call("GET", &role, "", None)).await;
        assert!(body.contains("loses access to administration") && body.contains("name=\"is_admin\" value=\"0\""));
        let (_, body) = send(state(true, &fake), call("GET", &link, "", None)).await;
        assert!(body.contains("can no longer act for Ada &lt;b&gt;"));
        assert!(fake.calls().iter().all(|c| c == "list"), "confirm pages change nothing");
    }

    #[tokio::test]
    async fn passkey_removal_and_policy_are_admin_only_and_confirm_first() {
        let fake = Arc::new(Fake::default());
        let confirm = format!("/app/admin/people/{UID}/passkeys/{PID}/confirm");
        let remove = format!("/app/admin/people/{UID}/passkeys/{PID}/remove");
        let policy_confirm = "/app/admin/people/policy/confirm?enabled=1";
        for (m, p, body) in [
            ("GET", &confirm, ""),
            ("POST", &remove, ""),
            ("GET", &policy_confirm.to_string(), ""),
            ("POST", &"/app/admin/people/policy".to_string(), "enabled=1"),
        ] {
            let (s, _) = send(state(false, &fake), call(m, p, body, None)).await;
            assert_eq!(s, StatusCode::FORBIDDEN, "{m} {p}");
        }
        assert!(fake.calls().is_empty());

        let (s, body) = send(state(true, &fake), call("GET", &confirm, "", None)).await;
        assert_eq!(s, StatusCode::OK);
        assert!(body.contains("<form") && body.contains("Cancel") && body.contains("data-guard"));
        assert!(fake.mutations().is_empty(), "confirm page changes nothing");
        let token = confirm_token(&body);

        let (s, _) = send(state(true, &fake), post_with_origin(&remove, format!("confirm={token}"), "https://evil.example")).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "cross-origin must be refused");
        let (s, _) = send(state(true, &fake), call("POST", &remove, "", None)).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "missing confirm token must be refused");
        let (s, _) = send(state(true, &fake), post_owned(&remove, format!("confirm={token}"))).await;
        assert_eq!(s, StatusCode::SEE_OTHER);
        assert!(fake.calls().contains(&format!("remove_passkey {PID}")));

        let (s, body) = send(state(true, &fake), call("GET", "/app/admin/people", "", None)).await;
        assert_eq!(s, StatusCode::OK);
        assert!(body.contains("Strict new-device policy: <strong>Off</strong>") && body.contains("policy/confirm?enabled=1"));
        let (s, _) = send(state(true, &fake), call("POST", "/app/admin/people/policy", "enabled=1", None)).await;
        assert_eq!(s, StatusCode::SEE_OTHER);
        let (_, body) = send(state(true, &fake), call("GET", "/app/admin/people", "", None)).await;
        assert!(body.contains("Strict new-device policy: <strong>On</strong>"));
        let (s, _) = send(state(true, &fake), call("POST", "/app/admin/people/policy", "enabled=2", None)).await;
        assert_eq!(s, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn confirm_pages_refuse_malformed_ids() {
        let fake = Arc::new(Fake::default());
        let bad = format!("/app/admin/people/{UID}/links/confirm?caller_id=nope");
        let (s, _) = send(state(true, &fake), call("GET", &bad, "", None)).await;
        assert_eq!(s, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn record_page_has_no_direct_destructive_form() {
        let fake = Arc::new(Fake::default());
        let (s, body) = send(state(true, &fake), call("GET", &format!("/app/admin/people/{UID}"), "", None)).await;
        assert_eq!(s, StatusCode::OK);
        assert!(!body.contains("action=\"/app/admin/people/0123456789abcdef0123456789abcdef/links/revoke\""));
        assert!(body.contains("/links/confirm?caller_id=") && body.contains("/role/confirm?is_admin=0"));
        assert!(!body.contains("action=\"/app/admin/people/0123456789abcdef0123456789abcdef/role\""), "admin member: no direct role form");
    }

    #[tokio::test]
    async fn without_a_members_client_people_is_unavailable() {
        let (s, _) = send(make_state(true), call("GET", "/app/admin/people", "", None)).await;
        assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE);
    }

    /// Extracts the hidden `confirm` token from a confirm page.
    fn confirm_token(body: &str) -> String {
        let start = body.find("name=\"confirm\" value=\"").expect("confirm field") + "name=\"confirm\" value=\"".len();
        let end = start + body[start..].find('"').expect("confirm end");
        body[start..end].to_owned()
    }

    fn post_owned(uri: &str, body: String) -> Request<Body> {
        Request::builder()
            .method("POST")
            .uri(uri)
            .header(header::ORIGIN, ORIGIN)
            .header(header::HOST, HOST)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
            .body(Body::from(body))
            .unwrap()
    }

    fn post_with_session(uri: &str, body: String, session: &str) -> Request<Body> {
        Request::builder()
            .method("POST")
            .uri(uri)
            .header(header::HOST, HOST)
            .header(header::ORIGIN, ORIGIN)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::COOKIE, format!("__Host-auth-session={session}"))
            .body(Body::from(body))
            .unwrap()
    }

    fn post_with_origin(uri: &str, body: String, origin: &str) -> Request<Body> {
        Request::builder()
            .method("POST")
            .uri(uri)
            .header(header::HOST, HOST)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::ORIGIN, origin)
            .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
            .body(Body::from(body))
            .unwrap()
    }

    #[tokio::test]
    async fn share_sender_disable_needs_confirmation_then_can_reenable() {
        let fake = Arc::new(Fake::default());
        let share = Arc::new(FakeShare::default());
        let confirm = format!("/app/admin/people/{UID}/share/sender/confirm?action=disable&sender_id=snd_test");
        let (status, body) = send(state_with_share(true, &fake, share.clone()), call("GET", &confirm, "", None)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("Confirm Share sender disable") && body.contains("Existing Share devices remain enrolled"));
        assert!(body.contains("Ada &lt;b&gt;") && body.contains("a@example.invalid"));
        assert!(body.contains("Enabled → Disabled") && body.contains("data-guard") && body.contains("snd_test"));
        assert!(fake.mutations().is_empty() && share.calls.lock().unwrap().is_empty());
        let token = confirm_token(&body);
        let (status, _) = send(
            state_with_share(true, &fake, share.clone()),
            post_owned(&format!("/app/admin/people/{UID}/share/sender"), format!("action=disable&sender_id=snd_test&confirm={token}")),
        )
        .await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert!(*share.disabled.lock().unwrap());
        let confirm = format!("/app/admin/people/{UID}/share/sender/confirm?action=enable&sender_id=snd_test");
        let (_, body) = send(state_with_share(true, &fake, share.clone()), call("GET", &confirm, "", None)).await;
        let token = confirm_token(&body);
        let (status, _) = send(
            state_with_share(true, &fake, share.clone()),
            post_owned(&format!("/app/admin/people/{UID}/share/sender"), format!("action=enable&sender_id=snd_test&confirm={token}")),
        )
        .await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert!(!*share.disabled.lock().unwrap());
    }

    #[tokio::test]
    async fn direct_share_posts_without_a_spent_token_are_refused() {
        let fake = Arc::new(Fake::default());
        let share = Arc::new(FakeShare { disabled: Mutex::new(true), ..Default::default() });
        let sender = format!("/app/admin/people/{UID}/share/sender");
        let (status, _) = send(state_with_share(true, &fake, share.clone()), call("POST", &sender, "action=enable&sender_id=snd_test", None)).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _) = send(state_with_share(true, &fake, share.clone()), call("POST", &sender, "action=add", None)).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _) = send(
            state_with_share(true, &fake, share.clone()),
            call("POST", &format!("/app/admin/people/{UID}/share/code"), "sender_id=snd_test", None),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _) = send(
            state_with_share(true, &fake, share.clone()),
            call("POST", &format!("/app/admin/people/{UID}/share/devices/dev_live/revoke"), "", None),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(*share.disabled.lock().unwrap() && share.calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn confirm_token_is_one_use_and_bound_to_its_action() {
        let fake = Arc::new(Fake::default());
        let share = Arc::new(FakeShare { disabled: Mutex::new(true), add_disabled: true, ..Default::default() });
        let confirm = format!("/app/admin/people/{UID}/share/sender/confirm?action=add");
        let (status, body) = send(state_with_share(true, &fake, share.clone()), call("GET", &confirm, "", None)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("retires all existing Share devices"));
        let token = confirm_token(&body);
        let sender = format!("/app/admin/people/{UID}/share/sender");
        // A token minted for add cannot drive an enable.
        let (status, _) =
            send(state_with_share(true, &fake, share.clone()), post_owned(&sender, format!("action=enable&sender_id=snd_test&confirm={token}")))
                .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(*share.disabled.lock().unwrap());
        // The mismatched attempt spent the token, so the correct POST is now refused too.
        let (status, _) = send(state_with_share(true, &fake, share.clone()), post_owned(&sender, format!("action=add&confirm={token}"))).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        // A fresh confirm then a POST with it succeeds once.
        let (_, body) = send(state_with_share(true, &fake, share.clone()), call("GET", &confirm, "", None)).await;
        let token = confirm_token(&body);
        let (status, _) = send(state_with_share(true, &fake, share.clone()), post_owned(&sender, format!("action=add&confirm={token}"))).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert!(!*share.disabled.lock().unwrap());
        let (status, _) = send(state_with_share(true, &fake, share.clone()), post_owned(&sender, format!("action=add&confirm={token}"))).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "a used token is refused");
    }

    #[tokio::test]
    async fn share_add_refuses_a_supplied_sender_id() {
        let fake = Arc::new(Fake::default());
        let share = Arc::new(FakeShare { disabled: Mutex::new(true), add_disabled: true, ..Default::default() });
        let base = format!("/app/admin/people/{UID}/share/sender/confirm?action=add");
        let (status, body) = send(state_with_share(true, &fake, share.clone()), call("GET", &format!("{base}&sender_id=snd_test"), "", None)).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(!body.contains("name=\"confirm\""));
        let (_, body) = send(state_with_share(true, &fake, share.clone()), call("GET", &base, "", None)).await;
        let token = confirm_token(&body);
        let sender = format!("/app/admin/people/{UID}/share/sender");
        let (status, _) =
            send(state_with_share(true, &fake, share.clone()), post_owned(&sender, format!("action=add&sender_id=snd_test&confirm={token}"))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "invalid add target refused");
        assert!(share.calls.lock().unwrap().is_empty() && fake.mutations().is_empty());
        // Refused before spending: the untampered POST still works.
        let (status, _) = send(state_with_share(true, &fake, share.clone()), post_owned(&sender, format!("action=add&confirm={token}"))).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
    }

    #[tokio::test]
    async fn inactive_administrator_cannot_be_demoted() {
        let fake = Arc::new(Fake::default());
        let confirm = format!("/app/admin/people/{UID}/role/confirm?is_admin=0");
        let (_, body) = send(state(true, &fake), call("GET", &confirm, "", None)).await;
        let token = confirm_token(&body);
        *fake.inactive.lock().unwrap() = true;
        let (status, body) = send(state(true, &fake), call("GET", &confirm, "", None)).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(!body.contains("name=\"confirm\""));
        let (status, _) = send(state(true, &fake), post_owned(&format!("/app/admin/people/{UID}/role"), format!("is_admin=0&confirm={token}"))).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(fake.mutations().is_empty());
    }

    #[tokio::test]
    async fn adding_a_previously_disabled_sender_reenables_it() {
        let fake = Arc::new(Fake::default());
        let share = Arc::new(FakeShare { disabled: Mutex::new(true), add_disabled: true, ..Default::default() });
        let (status, body) = send(
            state_with_share(true, &fake, share.clone()),
            call("GET", &format!("/app/admin/people/{UID}/share/sender/confirm?action=add"), "", None),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("retires all existing Share devices"));
        let token = confirm_token(&body);
        let (status, _) = send(
            state_with_share(true, &fake, share.clone()),
            post_owned(&format!("/app/admin/people/{UID}/share/sender"), format!("action=add&confirm={token}")),
        )
        .await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert!(!*share.disabled.lock().unwrap());
    }

    #[tokio::test]
    async fn share_add_confirm_binds_absent_or_disabled_starting_state() {
        let fake = Arc::new(Fake::default());
        let confirm = format!("/app/admin/people/{UID}/share/sender/confirm?action=add");
        let post = format!("/app/admin/people/{UID}/share/sender");

        let absent = Arc::new(FakeShare { no_sender: Mutex::new(true), ..Default::default() });
        let (_, body) = send(state_with_share(true, &fake, absent.clone()), call("GET", &confirm, "", None)).await;
        assert!(body.contains("Not a Share sender → Enabled"));
        let token = confirm_token(&body);
        *absent.no_sender.lock().unwrap() = false;
        *absent.disabled.lock().unwrap() = true;
        let (status, _) = send(state_with_share(true, &fake, absent.clone()), post_owned(&post, format!("action=add&confirm={token}"))).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "an absent sender becoming disabled must require a new confirmation");
        assert!(absent.calls.lock().unwrap().is_empty());

        let disabled = Arc::new(FakeShare { disabled: Mutex::new(true), add_disabled: true, ..Default::default() });
        let (_, body) = send(state_with_share(true, &fake, disabled.clone()), call("GET", &confirm, "", None)).await;
        assert!(body.contains("Disabled → Enabled"));
        let token = confirm_token(&body);
        *disabled.no_sender.lock().unwrap() = true;
        let (status, _) = send(state_with_share(true, &fake, disabled.clone()), post_owned(&post, format!("action=add&confirm={token}"))).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "a disabled sender becoming absent must require a new confirmation");
        assert!(disabled.calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn share_actions_need_admin_same_origin_confirmation_and_owner() {
        let fake = Arc::new(Fake::default());
        let share = Arc::new(FakeShare::default());
        let code_confirm = format!("/app/admin/people/{UID}/share/code/confirm?sender_id=snd_test");
        let (status, body) = send(state_with_share(true, &fake, share.clone()), call("GET", &code_confirm, "", None)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("Confirm Share enrolment code") && !body.contains("SYNTH-SHARE-CODE"));
        let token = confirm_token(&body);

        let (status, _) = send(state_with_share(false, &fake, share.clone()), call("GET", &code_confirm, "", None)).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _) = send(
            state_with_share(true, &fake, share.clone()),
            call("POST", &format!("/app/admin/people/{UID}/share/code"), "sender_id=snd_test", Some("https://evil.example")),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _) = send(
            state_with_share(true, &fake, share.clone()),
            call("POST", &format!("/app/admin/people/{DID}/share/code"), "sender_id=snd_test", None),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(share.calls.lock().unwrap().is_empty());

        let response = routes(state_with_share(true, &fake, share.clone()))
            .oneshot(post_owned(&format!("/app/admin/people/{UID}/share/code"), format!("sender_id=snd_test&confirm={token}")))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let body = String::from_utf8_lossy(&axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap()).into_owned();
        assert!(body.contains("SYNTH-SHARE-CODE"));
    }

    /// The list row with this name.
    fn row<'a>(body: &'a str, name: &str) -> &'a str {
        body.split("<tr ").find(|row| row.contains(&format!(">{name}</th>"))).unwrap_or_else(|| panic!("no row for {name}"))
    }

    #[tokio::test]
    async fn share_devices_show_revoked_and_revoke_only_member_device() {
        let fake = Arc::new(Fake::default());
        let share = Arc::new(FakeShare::default());
        let (status, body) = send(state_with_share(true, &fake, share.clone()), call("GET", &format!("/app/admin/people/{UID}"), "", None)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            body.contains("aria-label=\"Revoke active Share device Laptop\"")
                && row(&body, "Laptop").contains(">Active</span>")
                && row(&body, "Old phone").contains(">Revoked</span>")
        );
        assert!(!row(&body, "Old phone").contains("<a "), "a revoked device has no action");
        assert!(!body.contains("devices/dev_revoked/confirm"));

        let (status, _) = send(
            state_with_share(true, &fake, share.clone()),
            call("POST", &format!("/app/admin/people/{UID}/share/devices/dev_other/revoke"), "", None),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(share.calls.lock().unwrap().is_empty());
        let confirm = format!("/app/admin/people/{UID}/share/devices/dev_live/confirm");
        let (status, body) = send(state_with_share(true, &fake, share.clone()), call("GET", &confirm, "", None)).await;
        assert_eq!(status, StatusCode::OK);
        let token = confirm_token(&body);
        let (status, _) = send(
            state_with_share(true, &fake, share.clone()),
            post_owned(&format!("/app/admin/people/{UID}/share/devices/dev_live/revoke"), format!("confirm={token}")),
        )
        .await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(*share.calls.lock().unwrap(), ["revoke dev_live"]);
    }

    #[tokio::test]
    async fn share_outage_does_not_hide_member_record() {
        let fake = Arc::new(Fake::default());
        let share = Arc::new(FakeShare { unavailable: true, ..Default::default() });
        let (status, body) = send(state_with_share(true, &fake, share), call("GET", &format!("/app/admin/people/{UID}"), "", None)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("a@example.invalid"));
        assert!(body.contains("Share sender management is unavailable"));
    }

    #[tokio::test]
    async fn state_disable_confirm_binds_member_transition_and_action() {
        let fake = Arc::new(Fake::default());
        let confirm = format!("/app/admin/people/{UID}/state/confirm?action=disable");
        let (status, _) = send(state(false, &fake), call("GET", &confirm, "", None)).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, body) = send(state(true, &fake), call("GET", &confirm, "", None)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("Member: <strong>Ada &lt;b&gt;</strong> (a@example.invalid)"), "{body}");
        assert!(body.contains("State: <strong>Active → Disabled</strong>"));
        assert!(body.contains("data-guard") && body.contains("Disable member") && body.contains("name=\"confirm\""));
        assert!(fake.mutations().is_empty());
        let token = confirm_token(&body);
        let post = format!("/app/admin/people/{UID}/state");

        let (status, _) = send(state(true, &fake), post_with_origin(&post, format!("action=disable&confirm={token}"), "https://evil.example")).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "cross-origin must be refused");
        let (status, _) = send(state(true, &fake), post_owned(&post, "action=disable".into())).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "missing token must be refused");
        let (status, _) = send(state(true, &fake), post_owned(&post, "action=disable&confirm=not-a-token".into())).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "malformed token must be refused");
        assert!(fake.mutations().is_empty());

        let (status, _) = send(state(true, &fake), post_owned(&post, format!("action=disable&confirm={token}"))).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(fake.mutations(), [format!("active {UID} false")]);
        let (status, _) = send(state(true, &fake), post_owned(&post, format!("action=disable&confirm={token}"))).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "replayed token must be refused");
        assert_eq!(fake.mutations(), [format!("active {UID} false")]);
    }

    #[tokio::test]
    async fn state_confirm_mints_only_for_the_current_transition() {
        let fake = Arc::new(Fake::default());
        *fake.inactive.lock().unwrap() = true;
        let confirm = format!("/app/admin/people/{UID}/state/confirm?action=enable");
        let (status, body) = send(state(true, &fake), call("GET", &confirm, "", None)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("State: <strong>Disabled → Active</strong>"));
        assert!(body.contains("Re-enable member") && body.contains("data-guard"));
        let token = confirm_token(&body);
        let post = format!("/app/admin/people/{UID}/state");
        let (status, _) = send(state(true, &fake), post_owned(&post, format!("action=enable&confirm={token}"))).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(fake.mutations(), [format!("active {UID} true")]);

        let stale = Arc::new(Fake::default());
        let (_, body) = send(state(true, &stale), call("GET", &format!("/app/admin/people/{UID}/state/confirm?action=disable"), "", None)).await;
        let token = confirm_token(&body);
        *stale.inactive.lock().unwrap() = true;
        let (status, _) = send(state(true, &stale), post_owned(&post, format!("action=disable&confirm={token}"))).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "stale transition must be refused");
        assert!(stale.mutations().is_empty());

        let wrong = Arc::new(Fake::default());
        let confirm = format!("/app/admin/people/{UID}/state/confirm?action=disable");
        let (_, body) = send(state(true, &wrong), call("GET", &confirm, "", None)).await;
        let token = confirm_token(&body);
        let (status, _) = send(state(true, &wrong), post_owned(&post, format!("action=enable&confirm={token}"))).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "wrong action must be refused");
        let (status, _) = send(state(true, &wrong), post_owned(&post, format!("action=disable&confirm={token}"))).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "wrong action spends the token");
        assert!(wrong.mutations().is_empty());

        let wrong_member = Arc::new(Fake { extra_member: Mutex::new(true), ..Default::default() });
        let (_, body) = send(state(true, &wrong_member), call("GET", &confirm, "", None)).await;
        let token = confirm_token(&body);
        let (status, _) =
            send(state(true, &wrong_member), post_owned(&format!("/app/admin/people/{OTHER}/state"), format!("action=disable&confirm={token}")))
                .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "token is bound to the member");
        assert!(wrong_member.mutations().is_empty());

        let wrong_session = Arc::new(Fake::default());
        let (_, body) = send(state(true, &wrong_session), call("GET", &confirm, "", None)).await;
        let token = confirm_token(&body);
        let (status, _) = send(state(true, &wrong_session), post_with_session(&post, format!("action=disable&confirm={token}"), OTHER_SESSION)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "token is bound to the admin session");
        let (status, _) = send(state(true, &wrong_session), post_owned(&post, format!("action=disable&confirm={token}"))).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "session mismatch spends the token");
        assert!(wrong_session.mutations().is_empty());
    }

    #[tokio::test]
    async fn role_demotion_confirm_warns_and_requires_bound_token() {
        let fake = Arc::new(Fake::default());
        let confirm = format!("/app/admin/people/{UID}/role/confirm?is_admin=0");
        let (status, body) = send(state(true, &fake), call("GET", &confirm, "", None)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("Member: <strong>Ada &lt;b&gt;</strong> (a@example.invalid)"));
        assert!(body.contains("Role: <strong>Administrator → Staff</strong>"));
        assert!(body.contains("loses access to administration"));
        assert!(body.contains("<p>You cannot remove or disable the last active administrator.") && !body.contains("role=\"alert\""));
        assert!(body.contains("data-guard") && body.contains("name=\"is_admin\" value=\"0\""));
        assert!(fake.mutations().is_empty());
        let token = confirm_token(&body);
        let post = format!("/app/admin/people/{UID}/role");
        let (status, _) = send(state(true, &fake), post_owned(&post, "is_admin=0".into())).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "direct demotion must be refused");
        assert!(fake.mutations().is_empty());

        let (status, _) = send(state(true, &fake), post_owned(&post, format!("is_admin=0&confirm={token}"))).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(fake.mutations(), [format!("admin {UID} false")]);
        let (status, _) = send(state(true, &fake), post_owned(&post, format!("is_admin=0&confirm={token}"))).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "replayed token must be refused");
        assert_eq!(fake.mutations(), [format!("admin {UID} false")]);

        let stale = Arc::new(Fake::default());
        let (_, body) = send(state(true, &stale), call("GET", &confirm, "", None)).await;
        let token = confirm_token(&body);
        *stale.staff.lock().unwrap() = true;
        let (status, _) = send(state(true, &stale), post_owned(&post, format!("is_admin=0&confirm={token}"))).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "already demoted member refuses stale token");
        assert!(stale.mutations().is_empty());

        let wrong_member = Arc::new(Fake { extra_member: Mutex::new(true), ..Default::default() });
        let (_, body) = send(state(true, &wrong_member), call("GET", &confirm, "", None)).await;
        let token = confirm_token(&body);
        let (status, _) =
            send(state(true, &wrong_member), post_owned(&format!("/app/admin/people/{OTHER}/role"), format!("is_admin=0&confirm={token}"))).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "token is bound to the member");
        assert!(wrong_member.mutations().is_empty());
    }

    #[tokio::test]
    async fn passkey_confirm_shows_target_and_rejects_wrong_or_stale_token() {
        let fake = Arc::new(Fake { extra_passkey: Mutex::new(true), ..Default::default() });
        let confirm = format!("/app/admin/people/{UID}/passkeys/{PID}/confirm");
        let (status, body) = send(state(true, &fake), call("GET", &confirm, "", None)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("Member: <strong>Ada &lt;b&gt;</strong> (a@example.invalid)"));
        assert!(body.contains("Passkey: <strong>example.invalid</strong>") && body.contains(&format!("<code>{PID}</code>")));
        assert!(body.contains("Registered → Removed") && body.contains("This is permanent"));
        assert!(body.contains("data-guard") && body.contains("Remove passkey"));
        assert!(fake.mutations().is_empty());
        let token = confirm_token(&body);
        let post = format!("/app/admin/people/{UID}/passkeys/{PID}/remove");
        let (status, _) = send(state(true, &fake), post_owned(&post, String::new())).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "direct POST must be refused");
        assert!(fake.mutations().is_empty());

        let wrong_target = format!("/app/admin/people/{UID}/passkeys/{OTHER}/remove");
        let (status, _) = send(state(true, &fake), post_owned(&wrong_target, format!("confirm={token}"))).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "token is bound to the passkey");
        assert!(fake.mutations().is_empty());

        let stale = Arc::new(Fake::default());
        let (_, body) = send(state(true, &stale), call("GET", &confirm, "", None)).await;
        let token = confirm_token(&body);
        *stale.no_passkeys.lock().unwrap() = true;
        let (status, _) = send(state(true, &stale), post_owned(&post, format!("confirm={token}"))).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "removed passkey refuses stale token");
        assert!(stale.mutations().is_empty());

        let success = Arc::new(Fake::default());
        let (_, body) = send(state(true, &success), call("GET", &confirm, "", None)).await;
        let token = confirm_token(&body);
        let (status, _) = send(state(true, &success), post_owned(&post, format!("confirm={token}"))).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(success.mutations(), [format!("remove_passkey {PID}")]);
        let (status, _) = send(state(true, &success), post_owned(&post, format!("confirm={token}"))).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(success.mutations(), [format!("remove_passkey {PID}")]);
    }

    #[tokio::test]
    async fn sign_link_revoke_fails_truthfully_and_requires_bound_token() {
        let fake = Arc::new(Fake { extra_link: Mutex::new(true), ..Default::default() });
        let confirm = format!("/app/admin/people/{UID}/links/confirm?caller_id={DID}");
        let (status, body) = send(state(true, &fake), call("GET", &confirm, "", None)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("Owner: <strong>Ada &lt;b&gt;</strong> (a@example.invalid)"));
        assert!(body.contains("Caller: <strong>Bo</strong> (bo@example.invalid)"));
        assert!(body.contains("Active → Revoked") && body.contains("can no longer act for Ada &lt;b&gt;"));
        assert!(body.contains("data-guard") && body.contains("Revoke sign link"));
        assert!(fake.mutations().is_empty());
        let token = confirm_token(&body);
        let post = format!("/app/admin/people/{UID}/links/revoke");
        let (status, _) = send(state(true, &fake), post_owned(&post, format!("caller_id={DID}"))).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "direct POST must be refused");
        assert!(fake.mutations().is_empty());

        let wrong_target = format!("caller_id={OTHER}&confirm={token}");
        let (status, _) = send(state(true, &fake), post_owned(&post, wrong_target)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "token is bound to the caller");
        assert!(fake.mutations().is_empty());

        let outage = Arc::new(Fake { list_fails: Mutex::new(true), ..Default::default() });
        let (status, body) = send(state(true, &outage), call("GET", &confirm, "", None)).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(body.contains("Auth is not reachable") && !body.contains("this member"), "no ambiguous owner fallback: {body}");

        let missing_link = Arc::new(Fake { no_links: Mutex::new(true), ..Default::default() });
        let (status, _) = send(state(true, &missing_link), call("GET", &confirm, "", None)).await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        let stale = Arc::new(Fake::default());
        let (_, body) = send(state(true, &stale), call("GET", &confirm, "", None)).await;
        let token = confirm_token(&body);
        *stale.no_links.lock().unwrap() = true;
        let (status, _) = send(state(true, &stale), post_owned(&post, format!("caller_id={DID}&confirm={token}"))).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "removed link refuses stale token");
        assert!(stale.mutations().is_empty());

        let success = Arc::new(Fake::default());
        let (_, body) = send(state(true, &success), call("GET", &confirm, "", None)).await;
        let token = confirm_token(&body);
        let (status, _) = send(state(true, &success), post_owned(&post, format!("caller_id={DID}&confirm={token}"))).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(success.mutations(), [format!("unlink {DID} {UID}")]);
        let (status, _) = send(state(true, &success), post_owned(&post, format!("caller_id={DID}&confirm={token}"))).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(success.mutations(), [format!("unlink {DID} {UID}")]);
    }

    /// The plugin service's inventory, with Draft in the given install state.
    struct DraftInventory(&'static str);
    impl linchpin_app::plugins::PluginForward for DraftInventory {
        fn forward(&self, request: linchpin_app::plugins::Upstream) -> Result<linchpin_app::share::Reply, linchpin_app::share::ForwardError> {
            if self.0 == "unreachable" {
                return Err(linchpin_app::share::ForwardError::NotSent);
            }
            assert_eq!(request.path, "/management/v1/packages");
            let digest = "a".repeat(64);
            let body = serde_json::json!({
                "activation": "not_activated",
                "packages": [{"package": "linchpin.draft", "digest": digest, "state": self.0}, {"package": "firm.other", "digest": digest, "state": "ready"}],
                "apps": [{"package": "linchpin.draft", "activation": "active"}],
            });
            Ok(linchpin_app::share::Reply { status: 200, body: body.to_string().into_bytes() })
        }
    }

    fn state_with_draft(fake: &Arc<Fake>, install: &'static str) -> AppState {
        let mut state = state(true, fake);
        state.plugins = Some(Arc::new(linchpin_app::router::PluginState {
            catalogue: None,
            not_activated: Default::default(),
            exchange: Arc::new(plugins::Exchange),
            staff: None,
            forward: Arc::new(DraftInventory(install)),
        }));
        state
    }

    fn two_members() -> Arc<Fake> {
        Arc::new(Fake { extra_member: Mutex::new(true), ..Default::default() })
    }

    async fn draft_grant_token(fake: &Arc<Fake>, owner: &str, caller: &str) -> String {
        let confirm = format!("/app/admin/people/{owner}/draft-links/grant/confirm?caller_id={caller}");
        let (status, body) = send(state(true, fake), call("GET", &confirm, "", None)).await;
        assert_eq!(status, StatusCode::OK);
        confirm_token(&body)
    }

    #[tokio::test]
    async fn draft_grant_warns_then_grants_once_after_confirmation() {
        let fake = two_members();
        let confirm = format!("/app/admin/people/{UID}/draft-links/grant/confirm?caller_id={OTHER}");
        let (status, body) = send(state(true, &fake), call("GET", &confirm, "", None)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("Owner: <strong>Ada &lt;b&gt;</strong> (a@example.invalid)"));
        assert!(body.contains("Caller: <strong>Other</strong> (other@example.invalid)"));
        assert!(body.contains("Other can open, change and delete all of Ada &lt;b&gt;’s client files in Draft"));
        assert!(body.contains("now") && body.contains("later") && body.contains("one matter"));
        assert!(body.contains("data-guard") && body.contains("Cancel"));
        assert!(fake.mutations().is_empty(), "the warning page grants nothing");

        let post = format!("/app/admin/people/{UID}/draft-links/grant");
        let form = format!("caller_id={OTHER}&confirm={}", confirm_token(&body));
        let response = routes(state(true, &fake)).oneshot(post_owned(&post, form.clone())).await.unwrap();
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(response.headers()[header::LOCATION], format!("/app/admin/people/{UID}?done=draft_link_granted"));
        assert_eq!(fake.mutations(), [format!("draft_grant {OTHER} {UID}")]);
        let (status, _) = send(state(true, &fake), post_owned(&post, form)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "a used token must be refused");
        assert_eq!(fake.mutations().len(), 1);

        let swapped = format!("/app/admin/people/{OTHER}/draft-links/grant/confirm?caller_id={UID}");
        let (_, body) = send(state(true, &fake), call("GET", &swapped, "", None)).await;
        assert!(body.contains("Caller: <strong>Ada &lt;b&gt;</strong>") && !body.contains("Ada <b>"), "the caller name is escaped too");
    }

    #[tokio::test]
    async fn draft_grant_refuses_every_other_confirm_token() {
        let fake = two_members();
        *fake.draft_link.lock().unwrap() = true;
        *fake.extra_link.lock().unwrap() = true;
        let post = format!("/app/admin/people/{UID}/draft-links/grant");
        let page_token = async |path: &str| {
            let (status, body) = send(state(true, &fake), call("GET", path, "", None)).await;
            assert_eq!(status, StatusCode::OK, "{path}");
            confirm_token(&body)
        };
        let (status, _) = send(state(true, &fake), post_owned(&post, format!("caller_id={OTHER}"))).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "missing token");
        for (what, token) in [
            ("Sign link", page_token(&format!("/app/admin/people/{UID}/links/confirm?caller_id={OTHER}")).await),
            ("Draft revoke", page_token(&format!("/app/admin/people/{UID}/draft-links/confirm?caller_id={OTHER}")).await),
            ("other caller and owner", draft_grant_token(&fake, OTHER, UID).await),
        ] {
            let (status, _) = send(state(true, &fake), post_owned(&post, format!("caller_id={OTHER}&confirm={token}"))).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{what} token");
        }
        let token = draft_grant_token(&fake, UID, OTHER).await;
        let (status, _) = send(state(true, &fake), post_owned(&post, format!("caller_id={DID}&confirm={token}"))).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "the token is bound to the caller");
        let token = draft_grant_token(&fake, UID, OTHER).await;
        let (status, _) = send(state(true, &fake), post_with_session(&post, format!("caller_id={OTHER}&confirm={token}"), OTHER_SESSION)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "the token is bound to the session");
        // A Draft grant token does not revoke, for Draft or for Sign.
        for revoke in ["draft-links/revoke", "links/revoke"] {
            let token = draft_grant_token(&fake, UID, OTHER).await;
            let (status, _) =
                send(state(true, &fake), post_owned(&format!("/app/admin/people/{UID}/{revoke}"), format!("caller_id={OTHER}&confirm={token}")))
                    .await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{revoke}");
        }
        assert!(fake.mutations().is_empty(), "{:?}", fake.mutations());
    }

    #[tokio::test]
    async fn draft_access_is_admin_only_same_origin_and_bounded() {
        let fake = two_members();
        *fake.draft_link.lock().unwrap() = true;
        let base = format!("/app/admin/people/{UID}/draft-links");
        for page in ["confirm", "grant/confirm"] {
            let (status, _) = send(state(false, &fake), call("GET", &format!("{base}/{page}?caller_id={OTHER}"), "", None)).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{page}");
            let (status, _) = send(state(true, &fake), call("GET", &format!("{base}/{page}?caller_id=nope"), "", None)).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{page}");
        }
        for (action, page) in [("grant", "grant/confirm"), ("revoke", "confirm")] {
            let (_, body) = send(state(true, &fake), call("GET", &format!("{base}/{page}?caller_id={OTHER}"), "", None)).await;
            let form = format!("caller_id={OTHER}&confirm={}", confirm_token(&body));
            let post = format!("{base}/{action}");
            let (status, _) = send(state(false, &fake), post_owned(&post, form.clone())).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "staff {action}");
            let (status, _) = send(state(true, &fake), post_with_origin(&post, form.clone(), "https://evil.example")).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "cross-origin {action}");
            let (status, _) = send(state(true, &fake), post_owned(&post, format!("{form}&pad={}", "x".repeat(4096)))).await;
            assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{action}");
        }
        assert!(fake.mutations().is_empty());
    }

    #[tokio::test]
    async fn draft_grant_explains_refusals() {
        let fake = two_members();
        *fake.draft_limit.lock().unwrap() = true;
        let token = draft_grant_token(&fake, UID, OTHER).await;
        let post = format!("/app/admin/people/{UID}/draft-links/grant");
        let (status, body) = send(state(true, &fake), post_owned(&post, format!("caller_id={OTHER}&confirm={token}"))).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(body.contains("already has 32 live Draft links"));

        *fake.inactive.lock().unwrap() = true;
        for (caller, reason) in [(UID, "themselves"), (OTHER, "must be active")] {
            let confirm = format!("/app/admin/people/{UID}/draft-links/grant/confirm?caller_id={caller}");
            let (status, body) = send(state(true, &fake), call("GET", &confirm, "", None)).await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert!(body.contains(reason) && !body.contains("name=\"confirm\""), "{body}");
        }
        let (status, _) =
            send(state(true, &fake), call("GET", &format!("/app/admin/people/{UID}/draft-links/grant/confirm?caller_id={DID}"), "", None)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "unknown caller");
    }

    #[tokio::test]
    async fn draft_revoke_confirms_and_leaves_sign_links() {
        let fake = Arc::new(Fake { draft_link: Mutex::new(true), extra_link: Mutex::new(true), ..Default::default() });
        let confirm = format!("/app/admin/people/{UID}/draft-links/confirm?caller_id={OTHER}");
        let (status, body) = send(state(true, &fake), call("GET", &confirm, "", None)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("Caller: <strong>Dee &lt;i&gt;</strong>") && body.contains("Active → Revoked"));
        assert!(body.contains("can no longer open Ada &lt;b&gt;’s client files in Draft"));
        let post = format!("/app/admin/people/{UID}/draft-links/revoke");
        let (_, sign) = send(state(true, &fake), call("GET", &format!("/app/admin/people/{UID}/links/confirm?caller_id={OTHER}"), "", None)).await;
        for form in [format!("caller_id={OTHER}"), format!("caller_id={OTHER}&confirm={}", confirm_token(&sign))] {
            let (status, _) = send(state(true, &fake), post_owned(&post, form)).await;
            assert_eq!(status, StatusCode::FORBIDDEN);
        }
        assert!(fake.mutations().is_empty());
        let response =
            routes(state(true, &fake)).oneshot(post_owned(&post, format!("caller_id={OTHER}&confirm={}", confirm_token(&body)))).await.unwrap();
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(response.headers()[header::LOCATION], format!("/app/admin/people/{UID}?done=draft_link_revoked"));
        assert_eq!(fake.mutations(), [format!("draft_unlink {OTHER} {UID}")]);
    }

    #[tokio::test]
    async fn draft_section_follows_the_plugin_state_and_live_links() {
        let path = format!("/app/admin/people/{UID}");
        let page = async |state: AppState| {
            let (status, body) = send(state, call("GET", &path, "", None)).await;
            assert_eq!(status, StatusCode::OK);
            assert!(body.contains("Sign links") && body.contains("Recovery"));
            body
        };
        let (section, grant) = ("id=\"h-draft-links\"", "/draft-links/grant/confirm\"");
        let none = Arc::new(Fake::default());
        assert!(!page(state(true, &none)).await.contains(section), "plugins not configured");
        for install in ["approved", "disabled", "removed"] {
            assert!(!page(state_with_draft(&none, install)).await.contains(section), "{install}");
        }
        let body = page(state_with_draft(&none, "ready")).await;
        assert!(body.contains(section) && body.contains(grant) && body.contains("No Draft access."));

        let unknown = page(state_with_draft(&none, "unreachable")).await;
        assert!(unknown.contains("its status cannot be read") && !unknown.contains(grant));

        // Member pages share one inventory reply, good or bad: a second read would use another session token.
        let later = |first: AppState, install| {
            let mut plugins = Arc::try_unwrap(first.plugins.unwrap()).ok().unwrap();
            plugins.forward = Arc::new(DraftInventory(install));
            let mut state = state(true, &none);
            state.plugins = Some(Arc::new(plugins));
            state
        };
        let first = state_with_draft(&none, "ready");
        page(first.clone()).await;
        let second = later(first, "unreachable");
        assert!(page(second.clone()).await.contains(grant));
        let failed = state_with_draft(&none, "unreachable");
        page(failed.clone()).await;
        assert!(!page(later(failed, "ready")).await.contains(grant));

        // A change to a package ends the memory, also when its reply is lost.
        send(second.clone(), call("POST", "/app/admin/plugins/packages/linchpin.draft/disable", "", Some("https://firm.example.ts.net"))).await;
        assert!(!page(second).await.contains(grant));

        let linked = Arc::new(Fake { draft_link: Mutex::new(true), ..Default::default() });
        for state in [state(true, &linked), state_with_draft(&linked, "disabled")] {
            let body = page(state).await;
            assert!(body.contains(section) && body.contains(&format!("/draft-links/confirm?caller_id={OTHER}")), "live links can be revoked");
            assert!(body.contains("Dee &lt;i&gt;") && !body.contains("Dee <i>"));
            assert!(!body.contains(grant), "no new access while Draft is not enabled");
        }
    }

    /// Holds the first inventory read until the test releases it. Every other read gets `rest`.
    struct HeldInventory {
        first: Mutex<Option<(std::sync::mpsc::SyncSender<()>, std::sync::mpsc::Receiver<()>, &'static str)>>,
        rest: &'static str,
    }
    impl linchpin_app::plugins::PluginForward for HeldInventory {
        fn forward(&self, request: linchpin_app::plugins::Upstream) -> Result<linchpin_app::share::Reply, linchpin_app::share::ForwardError> {
            if request.path != "/management/v1/packages" {
                return Err(linchpin_app::share::ForwardError::Unknown);
            }
            let first = self.first.lock().unwrap().take();
            let Some((held, released, install)) = first else { return DraftInventory(self.rest).forward(request) };
            held.send(()).unwrap();
            released.recv().unwrap();
            DraftInventory(install).forward(request)
        }
    }

    #[tokio::test]
    async fn a_late_inventory_reply_does_not_replace_a_newer_draft_state() {
        let path = format!("/app/admin/people/{UID}");
        let grant = "/draft-links/grant/confirm\"";
        for (late, rest, disable, granted) in [("ready", "disabled", true, false), ("unreachable", "ready", false, true)] {
            let ((held, is_held), (release, released)) = (std::sync::mpsc::sync_channel(1), std::sync::mpsc::channel());
            let mut state = state_with_draft(&Arc::new(Fake::default()), rest);
            let mut plugins = Arc::try_unwrap(state.plugins.unwrap()).ok().unwrap();
            plugins.forward = Arc::new(HeldInventory { first: Mutex::new(Some((held, released, late))), rest });
            state.plugins = Some(Arc::new(plugins));
            let slow = tokio::spawn(send(state.clone(), call("GET", &path, "", None)));
            tokio::task::spawn_blocking(move || is_held.recv().unwrap()).await.unwrap();
            if disable {
                let url = "/app/admin/plugins/packages/linchpin.draft/disable";
                send(state.clone(), call("POST", url, "", Some("https://firm.example.ts.net"))).await;
            } else {
                assert!(send(state.clone(), call("GET", &path, "", None)).await.1.contains(grant));
            }
            release.send(()).unwrap();
            slow.await.unwrap();
            assert_eq!(send(state, call("GET", &path, "", None)).await.1.contains(grant), granted, "late {late}");
        }
    }

    #[tokio::test]
    async fn failed_draft_links_read_keeps_the_member_page() {
        let fake = Arc::new(Fake { draft_links_fail: Mutex::new(true), ..Default::default() });
        let (status, body) = send(state(true, &fake), call("GET", &format!("/app/admin/people/{UID}"), "", None)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("Draft access cannot be read") && !body.contains("No Draft access."));
        assert!(body.contains("Sign links") && body.contains("bo@example.invalid") && body.contains("Recovery"));
    }

    #[tokio::test]
    async fn solo_setup_requires_an_explicit_current_admin_choice() {
        const SOLO: &str = "/app/admin/people/solo";
        const YES: &str = "choice=solo&from=onboarding";
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(linchpin_app::firm_settings::FirmSettingsStore::open(&dir.path().join("firm")).unwrap());
        let fake = Arc::new(Fake { caller: Mutex::new(true), inactive: Mutex::new(true), ..Default::default() });
        let app = || AppState { firm_settings: Some(store.clone()), ..state(true, &fake) };
        let get = async |path: &str| send(app(), call("GET", path, "", None)).await.1;
        let post = async |body: &'static str| routes(app()).oneshot(call("POST", SOLO, body, None)).await.unwrap();
        let people = get("/app/admin/people?from=onboarding").await;
        assert!(people.contains("I work alone") && !people.contains("<details class=\"reveal\" open>"));
        assert!(get("/app/").await.contains("Setup: 0 of 4"));
        assert_eq!(send(state(false, &fake), call("POST", SOLO, YES, None)).await.0, StatusCode::FORBIDDEN);
        assert_eq!(send(app(), call("POST", SOLO, YES, Some("https://bad.invalid"))).await.0, StatusCode::FORBIDDEN);
        assert_eq!(post("choice=other").await.status(), StatusCode::BAD_REQUEST);
        *fake.inactive.lock().unwrap() = false;
        assert_eq!(post(YES).await.status(), StatusCode::CONFLICT);
        assert!(!get("/app/admin/people").await.contains(SOLO));
        *fake.inactive.lock().unwrap() = true;
        *fake.list_fails.lock().unwrap() = true;
        assert_eq!(post(YES).await.status(), StatusCode::SERVICE_UNAVAILABLE);
        *fake.list_fails.lock().unwrap() = false;
        assert!(store.read().unwrap().solo_setup.is_none());
        assert_eq!(post(YES).await.headers()[header::LOCATION], "/app/admin/onboarding?done=solo");
        assert!(get("/app/admin/onboarding?done=solo").await.contains("Solo setup confirmed."));
        assert!(get("/app/admin/onboarding").await.contains("1 of 4 steps done"));
        assert!(get("/app/").await.contains("Setup: 1 of 4"));
        assert!(get("/app/admin/people").await.contains("Set up a team"));
        assert_eq!(post("choice=team&from=evil").await.headers()[header::LOCATION], "/app/admin/people?done=team");
        assert!(get("/app/admin/onboarding").await.contains("0 of 4 steps done"));
        let file = dir.path().join("firm/firm-settings.bin");
        std::fs::write(&file, b"broken").unwrap();
        assert_eq!(post(YES).await.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(std::fs::read(file).unwrap(), b"broken");
    }

    #[tokio::test]
    async fn setup_links_return_to_the_selected_step_and_ignore_external_origins() {
        let fake = Arc::new(Fake::default());
        let share = Arc::new(FakeShare { no_sender: Mutex::new(true), ..Default::default() });
        let app = || state_with_share(true, &fake, share.clone());
        for step in ["firm", "people", "email"] {
            let (_, body) = send(app(), call("GET", &format!("/app/admin/{step}?from=onboarding"), "", None)).await;
            let back = format!("/app/admin/onboarding?step={step}");
            assert!(body.contains(&format!("{back}#step-{step}")));
            let (_, start) = send(app(), call("GET", &back, "", None)).await;
            assert!(start.contains(&format!("id=\"step-{step}\" open")));
            let (_, ordinary) = send(app(), call("GET", &format!("/app/admin/{step}?from=https://bad.invalid"), "", None)).await;
            assert!(!ordinary.contains("Back to setup") && !ordinary.contains("bad.invalid"));
        }
        let (_, body) = send(app(), call("GET", &format!("/app/admin/people/{UID}/share/sender/confirm?action=add&from=onboarding"), "", None)).await;
        assert!(body.contains("/app/admin/onboarding?step=sharing#step-sharing") && body.contains("value=\"onboarding\""));
        let post =
            post_owned(&format!("/app/admin/people/{UID}/share/sender"), format!("action=add&from=onboarding&confirm={}", confirm_token(&body)));
        let response = routes(app()).oneshot(post).await.unwrap();
        assert_eq!(response.headers()[header::LOCATION], "/app/admin/onboarding?done=share_sender_saved");
    }

    #[tokio::test]
    async fn share_sender_add_confirm_handles_absent_sender_and_identity() {
        let fake = Arc::new(Fake::default());
        let share = Arc::new(FakeShare { no_sender: Mutex::new(true), ..Default::default() });
        let confirm = format!("/app/admin/people/{UID}/share/sender/confirm?action=add");
        let (status, body) = send(state_with_share(true, &fake, share.clone()), call("GET", &confirm, "", None)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("Member: <strong>Ada &lt;b&gt;</strong> (a@example.invalid)"));
        assert!(body.contains("Not a Share sender → Enabled"));
        assert!(body.contains("data-guard") && body.contains("Add Share sender"));
        assert!(fake.mutations().is_empty() && share.calls.lock().unwrap().is_empty());
        let token = confirm_token(&body);
        let (status, _) = send(
            state_with_share(true, &fake, share.clone()),
            post_owned(&format!("/app/admin/people/{UID}/share/sender"), format!("action=add&confirm={token}")),
        )
        .await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(*share.calls.lock().unwrap(), [format!("add {UID}")]);
    }

    #[tokio::test]
    async fn share_sender_confirm_rejects_stale_and_unknown_state() {
        let fake = Arc::new(Fake::default());
        let share = Arc::new(FakeShare { disabled: Mutex::new(true), ..Default::default() });
        let enable_confirm = format!("/app/admin/people/{UID}/share/sender/confirm?action=enable&sender_id=snd_test");
        let (status, body) = send(state_with_share(true, &fake, share.clone()), call("GET", &enable_confirm, "", None)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("Disabled → Enabled") && body.contains("retires all existing Share devices"));
        let token = confirm_token(&body);
        *share.disabled.lock().unwrap() = false;
        let (status, _) = send(
            state_with_share(true, &fake, share.clone()),
            post_owned(&format!("/app/admin/people/{UID}/share/sender"), format!("action=enable&sender_id=snd_test&confirm={token}")),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "stale sender state must be refused");
        assert!(share.calls.lock().unwrap().is_empty());
        *share.disabled.lock().unwrap() = true;
        let (status, _) = send(
            state_with_share(true, &fake, share.clone()),
            post_owned(&format!("/app/admin/people/{UID}/share/sender"), format!("action=enable&sender_id=snd_test&confirm={token}")),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "the refused attempt must spend the token before the original state returns");
        assert!(share.calls.lock().unwrap().is_empty());

        let disabled = Arc::new(FakeShare { disabled: Mutex::new(true), ..Default::default() });
        let (_, body) = send(
            state_with_share(true, &fake, disabled.clone()),
            call("GET", &format!("/app/admin/people/{UID}/share/sender/confirm?action=disable&sender_id=snd_test"), "", None),
        )
        .await;
        assert!(!body.contains("data-guard"), "disabled sender must not offer a disable confirmation");
        assert!(disabled.calls.lock().unwrap().is_empty());

        let outage = Arc::new(Fake { list_fails: Mutex::new(true), ..Default::default() });
        let (status, body) = send(
            state_with_share(true, &outage, Arc::new(FakeShare::default())),
            call("GET", &format!("/app/admin/people/{UID}/share/sender/confirm?action=disable&sender_id=snd_test"), "", None),
        )
        .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(body.contains("Auth is not reachable"));
    }

    #[tokio::test]
    async fn share_device_revoke_confirm_shows_target_and_rejects_bad_tokens() {
        let fake = Arc::new(Fake::default());
        let share = Arc::new(FakeShare { second_device: Mutex::new(true), ..Default::default() });
        let confirm = format!("/app/admin/people/{UID}/share/devices/dev_live/confirm");
        let (status, body) = send(state_with_share(true, &fake, share.clone()), call("GET", &confirm, "", None)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("Member: <strong>Ada &lt;b&gt;</strong> (a@example.invalid)"));
        assert!(body.contains("Share device: <strong>Laptop</strong>") && body.contains("<code>dev_live</code>"));
        assert!(body.contains("Active → Revoked") && body.contains("can no longer access Share until enrolled again"));
        assert!(body.contains("data-guard") && body.contains("Revoke Share device"));
        let token = confirm_token(&body);
        let post = format!("/app/admin/people/{UID}/share/devices/dev_live/revoke");
        let (status, _) = send(state_with_share(true, &fake, share.clone()), post_owned(&post, String::new())).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "direct POST must be refused");
        assert!(share.calls.lock().unwrap().is_empty());

        let wrong_target = format!("/app/admin/people/{UID}/share/devices/dev_second/revoke");
        let (status, _) = send(state_with_share(true, &fake, share.clone()), post_owned(&wrong_target, format!("confirm={token}"))).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "token is bound to the device");
        assert!(share.calls.lock().unwrap().is_empty());

        let stale = Arc::new(FakeShare::default());
        let (_, body) = send(state_with_share(true, &fake, stale.clone()), call("GET", &confirm, "", None)).await;
        let token = confirm_token(&body);
        *stale.revoked.lock().unwrap() = true;
        let (status, _) = send(
            state_with_share(true, &fake, stale.clone()),
            post_owned(&format!("/app/admin/people/{UID}/share/devices/dev_live/revoke"), format!("confirm={token}")),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "revoked device refuses stale token");
        assert!(stale.calls.lock().unwrap().is_empty());

        let outage = Arc::new(Fake { list_fails: Mutex::new(true), ..Default::default() });
        let (status, body) = send(state_with_share(true, &outage, Arc::new(FakeShare::default())), call("GET", &confirm, "", None)).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(body.contains("Auth is not reachable"));
    }

    /// An administrator session, with this worker state, last failure and last success.
    struct Mail(bool, Option<i64>, Option<i64>);
    impl Exchange for Mail {
        fn exchange(&self, _: Secret) -> AuthResult<()> {
            Ok(())
        }
        fn exchange_identity(&self, _: Secret) -> AuthResult<(String, bool)> {
            Ok((ADMIN_ID.to_owned(), true))
        }
        fn mail_status(&self) -> AuthResult<MailStatus> {
            let Self(worker_running, last_failure_at, last_success_at) = *self;
            Ok(MailStatus { worker_running, failed: 0, last_failure_at, last_success_at, last_failure_kind: None })
        }
    }

    #[tokio::test]
    async fn home_names_the_next_setup_step_for_administrators_only() {
        let fake = Arc::new(Fake::default());
        let share = Arc::new(FakeShare::default());
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
        let store = Arc::new(linchpin_app::firm_settings::FirmSettingsStore::open(dir.path()).unwrap());
        let mut app = state_with_share(true, &fake, share.clone());
        app.firm_settings = Some(store.clone());
        let home = |app: AppState| async move { send(app, call("GET", "/app/", "", None)).await.1 };
        let next = |done: u8, href: &str, label: &str| format!("Setup: {done} of 4 done. Next: <a href=\"{href}\">{label}</a>");

        let body = home(app.clone()).await;
        assert!(body.contains(&next(1, "/app/admin/firm", "Firm details")), "{body}");
        // The name alone does not complete the step.
        set_firm_name(&store, "Synthetic Law");
        assert!(home(app.clone()).await.contains(&next(1, "/app/admin/firm", "Firm details")));
        store.update(|settings| linchpin_app::firm_settings::FirmSettings { firm_address: Some("1 Main St".into()), ..settings }).unwrap();
        let body = home(app.clone()).await;
        assert!(body.contains(&next(2, "/app/admin/email", "Email")), "{body}");

        let mail = dir.path().join("mail.json");
        std::fs::write(&mail, r#"{"executable":"/usr/sbin/sendmail"}"#).unwrap();
        std::fs::set_permissions(&mail, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
        app.mail = Some(Arc::new(linchpin_sendmail::FirmMail::sign(linchpin_sendmail::MailSource::File(mail))));
        assert!(home(app.clone()).await.contains(&next(2, "/app/admin/email", "Email")));
        app.bridge = Arc::new(Mail(true, None, Some(1)));
        let body = home(app.clone()).await;
        assert!(body.contains(&next(3, "/app/admin/people", "People")), "{body}");
        // Unknown membership also makes sender readiness unknown.
        *fake.list_fails.lock().unwrap() = true;
        assert!(home(app.clone()).await.contains(&next(2, "/app/admin/people", "People")));
        *fake.list_fails.lock().unwrap() = false;
        *fake.extra_member.lock().unwrap() = true;
        assert!(!home(app.clone()).await.contains("Setup:"), "a complete setup shows no step");
        for unavailable in [false, true] {
            app.share_management = Some(Arc::new(FakeShare { unavailable, disabled: Mutex::new(true), ..Default::default() }));
            assert!(home(app.clone()).await.contains(&next(3, "/app/admin/sharing", "Sharing")));
            let (_, start) = send(app.clone(), call("GET", "/app/admin/onboarding", "", None)).await;
            assert!(start.contains("3 of 4 steps done"));
            assert!(start.split_once("id=\"step-sharing\"").unwrap().1.split_once("</summary>").unwrap().0.contains(if unavailable {
                "Unavailable"
            } else {
                "Not set up"
            }));
        }

        let calls = fake.calls().len();
        let staff = state_with_share(false, &fake, share);
        assert!(!home(staff).await.contains("Setup:"));
        assert_eq!(fake.calls().len(), calls, "a staff member's Home reads no list of people");
    }

    #[tokio::test]
    async fn home_and_get_started_agree_about_email() {
        let fake = Arc::new(Fake { extra_member: Mutex::new(true), ..Default::default() });
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(linchpin_app::firm_settings::FirmSettingsStore::open(&dir.path().join("firm")).unwrap());
        set_firm_name(&store, "Synthetic Law");
        store.update(|settings| linchpin_app::firm_settings::FirmSettings { firm_address: Some("1 Main St".into()), ..settings }).unwrap();
        for (status, done) in [
            (Mail(true, None, None), true),
            (Mail(true, Some(1), Some(2)), true),
            (Mail(true, Some(2), Some(1)), false),
            (Mail(true, Some(1), None), false),
            (Mail(false, None, Some(1)), false),
        ] {
            let app = AppState {
                bridge: Arc::new(status),
                firm_settings: Some(store.clone()),
                mail: Some(mail(dir.path(), true)),
                ..state_with_share(true, &fake, Arc::new(FakeShare::default()))
            };
            let (_, home) = send(app.clone(), call("GET", "/app/", "", None)).await;
            let (_, start) = send(app, call("GET", "/app/admin/onboarding", "", None)).await;
            if done {
                assert!(start.contains("4 of 4 steps done") && !home.contains("Setup:"), "{home}");
            } else {
                assert!(start.contains("3 of 4 steps done"), "{start}");
                assert!(home.contains("Setup: 3 of 4 done. Next: <a href=\"/app/admin/email\">Email</a>"), "{home}");
            }
        }
    }

    #[tokio::test]
    async fn share_device_revoke_succeeds_once_and_refuses_replay() {
        let fake = Arc::new(Fake::default());
        let share = Arc::new(FakeShare::default());
        let confirm = format!("/app/admin/people/{UID}/share/devices/dev_live/confirm");
        let (_, body) = send(state_with_share(true, &fake, share.clone()), call("GET", &confirm, "", None)).await;
        let token = confirm_token(&body);
        let post = format!("/app/admin/people/{UID}/share/devices/dev_live/revoke");
        let (status, _) = send(state_with_share(true, &fake, share.clone()), post_owned(&post, format!("confirm={token}"))).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(*share.calls.lock().unwrap(), ["revoke dev_live"]);
        let (status, _) = send(state_with_share(true, &fake, share.clone()), post_owned(&post, format!("confirm={token}"))).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(*share.calls.lock().unwrap(), ["revoke dev_live"]);
    }
}

/// The plan page of hosted Sign: its app state, and the Sign section of `body`.
fn hosted_plan_state(lic: Arc<dyn LicenceAuthority>, plan: Arc<dyn PlanExchange>) -> AppState {
    let (mut app, _, _) = sign_relay::state(Err(linchpin_app::firm_sign::FirmError::NotSent));
    app.plan = Some(plan);
    app.licence = Some(Arc::new(LicenceState { authority: lic, fingerprint: "aabbccdd11223344".into(), installer: None }));
    app
}

fn sign_section(body: &str) -> &str {
    let rest = &body[body.find("<h2 id=\"h-sign\">").expect("Sign section")..];
    &rest[..rest.find("</section>").unwrap()]
}

/// The Sign plan service does not answer. Share works.
struct SignPlanDown;
impl PlanExchange for SignPlanDown {
    fn read(&self, product: PlanProduct, session: Secret) -> Result<PlanSnapshot, PlanBridgeError> {
        match product {
            PlanProduct::Sign => Err(PlanBridgeError::Unavailable),
            PlanProduct::Share => StubPlan.read(product, session),
        }
    }
    fn activate(&self, product: PlanProduct, session: Secret, _receipt: &str) -> Result<PlanSnapshot, PlanBridgeError> {
        self.read(product, session)
    }
    fn admit_activation(&self, _product: PlanProduct, _session: Secret) -> Result<(), PlanBridgeError> {
        Ok(())
    }
}

#[tokio::test]
async fn plan_page_shows_a_sign_error_only_where_sign_is_set_up() {
    let get = || {
        let cookie = format!("__Host-auth-session={SESSION}");
        Request::builder().uri("/app/admin/plan").header(header::HOST, HOST).header(header::COOKIE, cookie).body(Body::empty()).unwrap()
    };
    let without = lic_state(StubLicence::ok(), Arc::new(SignPlanDown));
    let (_, body) = send(without.clone(), get()).await;
    let sign = sign_section(&body);
    assert!(sign.contains("Sign is not set up on this server."), "{sign}");
    assert!(!sign.contains("data-tone=\"bad\"") && !sign.contains("<form"), "{sign}");
    assert!(body.contains("<details><summary>Advanced</summary><form method=\"post\" action=\"/app/admin/share/activate\""), "Share keeps its form");
    assert!(body.contains("2 used this month, no limit"), "{body}");

    let mut unlicensed = without.clone();
    unlicensed.licence = None;
    let (_, body) = send(unlicensed, get()).await;
    assert!(body.contains("Linchpin has not connected your licence yet. Contact support."), "{body}");

    let mut with = hosted_plan_state(StubLicence::ok(), Arc::new(SignPlanDown));
    with.licence = None;
    let (_, body) = send(with, get()).await;
    let sign = sign_section(&body);
    assert!(message(sign, "bad", "Sign plan service is unavailable."), "{sign}");
    assert!(sign.contains("action=\"/app/admin/sign/activate\""), "{sign}");

    // A licence that Share accepts is a success, although there is no Sign to accept it.
    let (status, body) = send(without, form_post("/app/admin/licence/check", "")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("Licence applied to Share. Sign is not set up on this server."), "{body}");
}

#[tokio::test]
async fn hosted_sign_plan_page_points_to_the_licence_check() {
    let cookie = format!("__Host-auth-session={SESSION}");
    let get = Request::builder().uri("/app/admin/plan").header(header::HOST, HOST).header(header::COOKIE, &cookie).body(Body::empty()).unwrap();
    let (_, body) = send(hosted_plan_state(StubLicence::ok(), StubPlanLicence::new(false)), get).await;
    let sign = sign_section(&body);
    assert!(sign.contains("Select Check for licence to see it"), "{sign}");
    assert!(!sign.contains("Plan:") && !sign.contains("used this month"), "{sign}");
    assert!(!body.contains("action=\"/app/admin/sign/activate\""));
}

#[tokio::test]
async fn hosted_sign_plan_page_shows_only_what_the_receipt_says() {
    for (receipt, expires_at, plan_name, applied) in [
        ("LP2.lp2-test.payload.sig", i64::from(u32::MAX), "Paid</p>", "Licence applied to Sign and Share"),
        ("LP2.lp2-test.payload.sig", 1, "Free (paid plan expired)</p>", "It does not give Sign a paid plan"),
        ("LP1.other.payload.sig", i64::from(u32::MAX), "Free</p>", "It does not give Sign a paid plan"),
    ] {
        let lic = Arc::new(StubLicence { result: Mutex::new(Some(Ok(Receipt { receipt: receipt.into(), revision: 1, expires_at }))) });
        let plan = StubPlanLicence::new(false);
        let (status, body) = send(hosted_plan_state(lic, plan.clone()), form_post("/app/admin/licence/check", "")).await;
        assert_eq!(status, StatusCode::OK, "{receipt}");
        assert!(body.contains(applied), "{receipt}");
        let sign = sign_section(&body);
        assert!(sign.contains(plan_name), "{sign}");
        assert!(!sign.contains("used this month") && !sign.contains("Resets"), "{sign}");
        let names: Vec<_> = plan.applied.lock().unwrap().iter().map(|(name, _)| *name).collect();
        assert_eq!(names, ["share"], "{receipt}");
    }
}
