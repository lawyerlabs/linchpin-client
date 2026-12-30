//! Finance and Time: the staff app sends each request on. A pretend service on a loopback port records what arrives.

use super::plugins::ADA;
use super::*;
use axum::{
    body::{Bytes, to_bytes},
    extract::State,
    http::{HeaderMap, Method, StatusCode, header},
    response::IntoResponse,
};
use linchpin_app::{
    app_service::{AppService, FINANCE, TIME},
    draft::DraftExchange,
};
use std::sync::Mutex;

struct Seen {
    method: Method,
    address: String,
    headers: HeaderMap,
    body: Bytes,
}

struct World {
    person: Result<(), fn() -> AuthError>,
    status: StatusCode,
    tokens: usize,
    seen: Vec<Seen>,
}

#[derive(Clone)]
struct Fake(Arc<Mutex<World>>);

impl DraftExchange for Fake {
    fn delegate(&self, session: Secret) -> AuthResult<(Secret, String)> {
        assert_eq!(session.expose(), SESSION);
        let mut world = self.0.lock().unwrap();
        world.person.map_err(|error| error())?;
        world.tokens += 1;
        Ok((Secret::from_string("short-lived".into()), ADA.to_owned()))
    }
}

async fn finance(State(fake): State<Fake>, method: Method, uri: axum::http::Uri, headers: HeaderMap, body: Bytes) -> axum::response::Response {
    let mut world = fake.0.lock().unwrap();
    world.seen.push(Seen { method, address: uri.to_string(), headers, body });
    let headers = [
        ("content-type", "text/html; charset=utf-8"),
        ("content-security-policy", "default-src 'none'"),
        ("content-disposition", "attachment; filename=\"ledger.csv\""),
        ("cache-control", "no-store"),
        ("location", "/app/finance/c/1"),
        ("referrer-policy", "same-origin"),
        ("x-content-type-options", "nosniff"),
        ("set-cookie", "stolen=1"),
        ("x-other", "1"),
    ];
    (world.status, headers, "The books").into_response()
}

async fn desk() -> (axum::Router, Fake) {
    let fake = Fake(Arc::new(Mutex::new(World { person: Ok(()), status: StatusCode::OK, tokens: 0, seen: vec![] })));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let service = axum::Router::new().fallback(finance).layer(axum::extract::DefaultBodyLimit::disable()).with_state(fake.clone());
    tokio::spawn(async move { axum::serve(listener, service).await.unwrap() });
    (app(&fake, &origin), fake)
}

fn app(fake: &Fake, origin: &str) -> axum::Router {
    routes(AppState { finance: Some(Arc::new(AppService::new(&FINANCE, Arc::new(fake.clone()), origin))), ..make_staff_state() })
}

fn ask(method: &str, path: &str) -> axum::http::request::Builder {
    Request::builder().method(method).uri(path).header(header::HOST, HOST).header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
}

async fn send(app: &axum::Router, request: Request<Body>) -> (StatusCode, HeaderMap, String) {
    let reply = app.clone().oneshot(request).await.unwrap();
    let (parts, body) = reply.into_parts();
    (parts.status, parts.headers, String::from_utf8(to_bytes(body, usize::MAX).await.unwrap().to_vec()).unwrap())
}

const MENU: &str = "href=\"/app/finance\"";

#[tokio::test(flavor = "multi_thread")]
async fn a_page_goes_to_finance_with_a_token_and_without_the_session() {
    let (app, fake) = desk().await;
    let request =
        ask("GET", "/app/finance/c/1/ledger?from=2026-01-01&q=a%20b").header("authorization", "Bearer browser").header("x-forwarded-for", "1");
    let (status, headers, body) = send(&app, request.body(Body::empty()).unwrap()).await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, "The books"));
    for (name, value) in [
        ("content-security-policy", "default-src 'none'"),
        ("content-disposition", "attachment; filename=\"ledger.csv\""),
        ("cache-control", "no-store"),
        ("location", "/app/finance/c/1"),
        ("referrer-policy", "same-origin"),
        ("x-content-type-options", "nosniff"),
    ] {
        assert_eq!(headers[name], value);
    }
    assert!(!headers.contains_key("set-cookie") && !headers.contains_key("x-other"));
    let world = fake.0.lock().unwrap();
    let seen = &world.seen[0];
    assert_eq!((&seen.method, seen.address.as_str()), (&Method::GET, "/app/finance/c/1/ledger?from=2026-01-01&q=a%20b"));
    assert_eq!(seen.headers.get_all("authorization").iter().collect::<Vec<_>>(), ["Bearer short-lived"]);
    assert!(!seen.headers.contains_key("cookie") && !seen.headers.contains_key("x-forwarded-for"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_needs_this_site_and_keeps_its_content() {
    let (app, fake) = desk().await;
    let origin = format!("https://{HOST}");
    let post = |origin: Option<&str>, size: usize| {
        let request = ask("POST", "/app/finance/c/1/import").header("content-type", "multipart/form-data; boundary=x");
        origin.into_iter().fold(request, |request, origin| request.header("origin", origin)).body(Body::from(vec![7u8; size])).unwrap()
    };
    // More than the usual limit of a form.
    assert_eq!(send(&app, post(Some(&origin), 21 * 1024 * 1024)).await.0, StatusCode::OK);
    {
        let world = fake.0.lock().unwrap();
        assert_eq!((world.seen[0].headers["origin"].to_str().unwrap(), world.seen[0].body.len()), (origin.as_str(), 21 * 1024 * 1024));
        assert_eq!(world.seen[0].headers["content-type"], "multipart/form-data; boundary=x");
    }
    assert_eq!(send(&app, post(None, 1)).await.0, StatusCode::FORBIDDEN);
    assert_eq!(send(&app, post(Some("https://other.example"), 1)).await.0, StatusCode::FORBIDDEN);
    assert_eq!(send(&app, post(Some(&origin), 23 * 1024 * 1024)).await.0, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(send(&app, ask("DELETE", "/app/finance").body(Body::empty()).unwrap()).await.0, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(fake.0.lock().unwrap().seen.len(), 1, "nothing else arrived");
}

#[tokio::test(flavor = "multi_thread")]
async fn refusals_have_a_page_that_says_what_to_do() {
    let (app, fake) = desk().await;
    let get = || ask("GET", "/app/finance").body(Body::empty()).unwrap();
    let no_cookie = Request::get("/app/finance").header(header::HOST, HOST).body(Body::empty()).unwrap();
    assert_eq!(send(&app, no_cookie).await.0, StatusCode::UNAUTHORIZED);
    let other_host = Request::get("/app/finance").header(header::HOST, "other.example").body(Body::empty()).unwrap();
    assert_eq!(send(&app, other_host).await.0, StatusCode::MISDIRECTED_REQUEST);
    fake.0.lock().unwrap().person = Err(|| AuthError::Expired);
    assert_eq!(send(&app, get()).await.0, StatusCode::UNAUTHORIZED);
    fake.0.lock().unwrap().person = Err(|| AuthError::Unavailable);
    assert_eq!(send(&app, get()).await.0, StatusCode::SERVICE_UNAVAILABLE);
    assert!(fake.0.lock().unwrap().seen.is_empty());
    // Finance does not accept the token: the person signs in again.
    fake.0.lock().unwrap().person = Ok(());
    fake.0.lock().unwrap().status = StatusCode::UNAUTHORIZED;
    let (status, _, body) = send(&app, get()).await;
    assert!(status == StatusCode::UNAUTHORIZED && body.contains("href=\"/login?next=/app/\""), "{body}");
    // The page of Finance that explains a refusal stays.
    fake.0.lock().unwrap().status = StatusCode::FORBIDDEN;
    let (status, _, body) = send(&app, get()).await;
    assert_eq!((status, body.as_str()), (StatusCode::FORBIDDEN, "The books"));

    // Finance is not running.
    let stopped = super::finance::app(&fake, "http://127.0.0.1:1");
    let (status, _, body) = send(&stopped, get()).await;
    assert!(status == StatusCode::SERVICE_UNAVAILABLE && body.contains("Finance cannot answer now. Nothing was changed."), "{body}");
    // Finance is not set up on this server.
    assert_eq!(send(&routes(make_staff_state()), get()).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_style_and_the_script_need_no_token() {
    let (app, fake) = desk().await;
    for path in ["/app/finance/finance.css", "/app/finance/finance.js"] {
        assert_eq!(send(&app, ask("GET", path).body(Body::empty()).unwrap()).await.0, StatusCode::OK);
    }
    {
        let world = fake.0.lock().unwrap();
        assert!(world.tokens == 0 && world.seen.iter().all(|seen| !seen.headers.contains_key("authorization")));
    }
    // Only these two. A page with a similar name needs the token.
    send(&app, ask("GET", "/app/finance/c/1/finance.css").body(Body::empty()).unwrap()).await;
    assert_eq!(fake.0.lock().unwrap().tokens, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_browser_follows_a_redirect_and_not_this_app() {
    let (app, fake) = desk().await;
    fake.0.lock().unwrap().status = StatusCode::SEE_OTHER;
    let request = ask("POST", "/app/finance/c/1/bills").header("origin", format!("https://{HOST}")).body(Body::from("a=1")).unwrap();
    let (status, headers, _) = send(&app, request).await;
    assert_eq!((status, headers["location"].to_str().unwrap()), (StatusCode::SEE_OTHER, "/app/finance/c/1"));
    assert_eq!(fake.0.lock().unwrap().seen.len(), 1);
}

/// The change arrived and the answer was lost, so the page must not say that nothing was changed.
#[tokio::test(flavor = "multi_thread")]
async fn a_lost_answer_to_a_change_says_that_the_result_is_not_known() {
    let (_, fake) = desk().await;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        // Reads the request and closes the connection.
        let (mut stream, _) = listener.accept().unwrap();
        let _ = std::io::Read::read(&mut stream, &mut [0; 1024]);
    });
    let request = ask("POST", "/app/finance/c/1/bills").header("origin", format!("https://{HOST}")).body(Body::from("a=1")).unwrap();
    let (status, _, body) = send(&super::finance::app(&fake, &origin), request).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert!(body.contains("Linchpin cannot confirm the result.") && !body.contains("Nothing was changed"), "{body}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_menu_shows_finance_only_to_people_who_can_open_it() {
    let home = || ask("GET", "/app/").body(Body::empty()).unwrap();
    for (status, shown) in [(StatusCode::OK, true), (StatusCode::FORBIDDEN, false), (StatusCode::SERVICE_UNAVAILABLE, false)] {
        let (app, fake) = desk().await;
        fake.0.lock().unwrap().status = status;
        for _ in 0..3 {
            let (page, _, body) = send(&app, home()).await;
            assert_eq!((page, body.contains(MENU)), (StatusCode::OK, shown), "{status}");
        }
        assert_eq!(fake.0.lock().unwrap().seen.len(), 1, "the answer is kept for a short time");
    }
    let (_, _, body) = send(&routes(make_staff_state()), home()).await;
    assert!(!body.contains(MENU));
    // A request for another address never uses the session.
    let (app, fake) = desk().await;
    let request = Request::get("/app/").header(header::HOST, "other.example").header(header::COOKIE, format!("__Host-auth-session={SESSION}"));
    assert_eq!(send(&app, request.body(Body::empty()).unwrap()).await.0, StatusCode::MISDIRECTED_REQUEST);
    assert_eq!(fake.0.lock().unwrap().tokens, 0);
}

/// The rail of a page of Time shows the other apps. The tool of Time is on the pages of the other apps.
#[tokio::test(flavor = "multi_thread")]
async fn time_gets_the_rail_and_gives_a_tool_to_the_other_pages() {
    let (_, fake) = desk().await;
    let (_, other) = desk().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let service = axum::Router::new().fallback(finance).with_state(fake.clone());
    tokio::spawn(async move { axum::serve(listener, service).await.unwrap() });
    let served = |app, fake: &Fake| Some(Arc::new(AppService::new(app, Arc::new(fake.clone()), &origin)));
    let app = routes(AppState { finance: served(&FINANCE, &other), time: served(&TIME, &fake), ..make_staff_state() });
    let request = ask("GET", "/app/time/tool").header("x-linchpin-shell", "firm=Invented&app=draft").body(Body::empty()).unwrap();
    assert_eq!(send(&app, request).await.0, StatusCode::OK);
    {
        let world = fake.0.lock().unwrap();
        let seen = world.seen.iter().find(|seen| seen.address == "/app/time/tool").unwrap();
        let shell: Vec<_> = seen.headers.get_all("x-linchpin-shell").iter().map(|line| line.to_str().unwrap()).collect();
        assert!(shell.len() == 1 && shell[0].contains("app=finance&app=time") && !shell[0].contains("Invented"), "{shell:?}");
        assert!(!shell[0].contains("app=draft"), "{shell:?}");
    }
    let home = || ask("GET", "/app/").body(Body::empty()).unwrap();
    let (_, _, body) = send(&app, home()).await;
    assert!(body.contains("href=\"/app/time\"") && body.contains("data-tool-source=\"/app/time/tool\""), "{body}");
    let (_, _, body) = send(&app, ask("GET", "/app/draft").body(Body::empty()).unwrap()).await;
    assert!(body.contains("href=\"/app/time\""), "the Draft pages have the place too: {body}");
    // Nobody without access sees the place or the tool.
    fake.0.lock().unwrap().status = StatusCode::FORBIDDEN;
    let app = routes(AppState { time: served(&TIME, &fake), ..make_staff_state() });
    let (_, _, body) = send(&app, home()).await;
    assert!(!body.contains("/app/time"), "{body}");
}
