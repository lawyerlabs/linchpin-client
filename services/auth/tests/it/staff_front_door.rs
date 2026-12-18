//! In-process checks for the staff-facing Auth route boundary.
use super::*;
use axum::{
    body::Body,
    extract::ConnectInfo,
    http::{Request, StatusCode, header},
};
use linchpin_auth_server::{mail::FakeSink, router};
use std::net::SocketAddr;
use tower::ServiceExt;

fn request(method: &str, path: &str) -> Request<Body> {
    let mut request = Request::builder().method(method).uri(path).header(header::CONTENT_TYPE, "application/json").body(Body::from("{}")).unwrap();
    request.extensions_mut().insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 12345))));
    request
}

#[tokio::test]
async fn staff_surface_allows_only_exact_browser_and_native_routes() {
    let h = harness();
    let browser = router::Browser::new(h.store, "https://auth.example.invalid".into(), "example.invalid".into(), Arc::new(FakeSink::new()))
        .unwrap()
        .with_admission(true);
    let staff = router::staff_routes(browser.clone());
    let private = router::routes(browser);
    for (method, path) in [
        ("GET", "/auth.js"),
        ("HEAD", "/auth.css"),
        ("GET", "/login?next=/app/share"),
        ("GET", "/passkeys"),
        ("GET", "/admin"),
        ("GET", "/native/authorize"),
        ("GET", "/native/session"),
        ("GET", "/native/admin/users"),
        ("POST", "/login"),
        ("POST", "/login/resend"),
        ("POST", "/login/verify"),
        ("POST", "/sign-out"),
        ("POST", "/passkeys/login/start"),
        ("POST", "/passkeys/login/finish"),
        ("POST", "/passkeys/register/start"),
        ("POST", "/passkeys/register/finish"),
        ("POST", "/passkeys/remove"),
        ("POST", "/admin/users"),
        ("POST", "/admin/users/disable"),
        ("POST", "/admin/users/enable"),
        ("POST", "/admin/recovery"),
        ("POST", "/admin/policy"),
        ("POST", "/devices/revoke"),
        ("POST", "/native/authorize"),
        ("POST", "/native/exchange"),
        ("POST", "/native/refresh"),
        ("POST", "/native/revoke"),
        ("POST", "/native/delegate"),
    ] {
        let a = staff.clone().oneshot(request(method, path)).await.unwrap();
        let b = private.clone().oneshot(request(method, path)).await.unwrap();
        assert_eq!(a.status(), b.status(), "{method} {path}");
        assert_eq!(a.headers().get(header::CONTENT_SECURITY_POLICY), b.headers().get(header::CONTENT_SECURITY_POLICY));
    }
    for path in ["/internal/v1/admission/check", "/internal/v1/session/delegate", "/internal/v1/tls/mode"] {
        let a = staff.clone().oneshot(request("POST", path)).await.unwrap();
        let b = private.clone().oneshot(request("POST", path)).await.unwrap();
        assert_eq!(a.status(), StatusCode::NOT_FOUND, "{path}");
        assert_eq!(b.status(), StatusCode::UNAUTHORIZED, "{path} reached its handler");
        assert!(a.headers().contains_key(header::CONTENT_SECURITY_POLICY));
    }
    for (method, path) in [
        ("POST", "/login/extra"),
        ("GET", "/native/delegate"),
        ("PUT", "/login"),
        ("POST", "/internal/v1/admission/check/"),
        ("POST", "/native%2Fdelegate"),
    ] {
        let response = staff.clone().oneshot(request(method, path)).await.unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{method} {path}");
    }
}
