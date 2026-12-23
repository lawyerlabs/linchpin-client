use super::*;
use linchpin_app::firm_settings::FirmSettingsStore;

fn store() -> (Arc<FirmSettingsStore>, std::path::PathBuf) {
    let mut raw = [0u8; 8];
    getrandom::fill(&mut raw).unwrap();
    let suffix: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    let root = std::env::temp_dir().join(format!("linchpin-app-fd-{}", std::process::id()));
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
    }
}

fn post(path: &str, body: &str, origin: Option<&str>) -> Request<Body> {
    let mut b = Request::builder()
        .method("POST")
        .uri(path)
        .header(header::HOST, HOST)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::COOKIE, format!("__Host-auth-session={SESSION}"));
    if let Some(o) = origin {
        b = b.header(header::ORIGIN, o);
    }
    b.body(Body::from(body.to_owned())).unwrap()
}
fn get(path: &str) -> Request<Body> {
    Request::builder()
        .uri(path)
        .header(header::HOST, HOST)
        .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
        .body(Body::empty())
        .unwrap()
}
async fn send_on(app: axum::Router, r: Request<Body>) -> (StatusCode, String) {
    let res = app.oneshot(r).await.unwrap();
    let s = res.status();
    let b = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
    (s, String::from_utf8_lossy(&b).into_owned())
}
fn token(body: &str) -> String {
    let start = body.find("name=\"review\" value=\"").expect("review field") + "name=\"review\" value=\"".len();
    body[start..].split('"').next().unwrap().to_owned()
}
const ORIGIN: &str = "https://firm.example.ts.net";
const LAWYER: &str = "name=Ada+Lovelace&lso_number=12345A&phone=416-555-0100&email=ada%40example.com";

#[tokio::test]
async fn address_and_lawyer_save_reopen_and_escape() {
    let (store, dir) = store();
    let app = routes(state(Arc::new(Stub(true)), Some(store.clone())));
    let (_, body) = send_on(app.clone(), post("/app/admin/firm/address", "address=1+Main+St%0AToronto", Some(ORIGIN))).await;
    let (_, saved) =
        send_on(app.clone(), post("/app/admin/firm/address/confirm", &format!("address=1+Main+St%0AToronto&review={}", token(&body)), Some(ORIGIN)))
            .await;
    assert!(saved.contains("role=\"status\""));
    let (_, body) = send_on(app.clone(), post("/app/admin/firm/lawyer/add", LAWYER, Some(ORIGIN))).await;
    let (status, _) =
        send_on(app.clone(), post("/app/admin/firm/lawyer/add/confirm", &format!("{LAWYER}&review={}", token(&body)), Some(ORIGIN))).await;
    assert_eq!(status, StatusCode::OK);
    let d = FirmSettingsStore::open(&dir).unwrap().read().unwrap();
    assert_eq!(d.firm_address.as_deref(), Some("1 Main St\nToronto"));
    assert_eq!(d.lawyers.len(), 1);
    assert_eq!(d.details_history.len(), 2);
    let (_, page) = send_on(app, get("/app/admin/firm")).await;
    assert!(page.contains("Ada Lovelace") && page.contains("ada@example.com"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn invalid_lawyer_refused_without_write() {
    let (store, dir) = store();
    let app = routes(state(Arc::new(Stub(true)), Some(store.clone())));
    for body in ["name=Ada&lso_number=bad&phone=416-555-0100&email=ada%40example.com", "name=Ada&lso_number=12345A&phone=416-555-0100&email=nope"] {
        let (status, text) = send_on(app.clone(), post("/app/admin/firm/lawyer/add", body, Some(ORIGIN))).await;
        // Step 1 only checks emptiness; confirm must refuse format errors.
        if status == StatusCode::OK {
            let (status, _) =
                send_on(app.clone(), post("/app/admin/firm/lawyer/add/confirm", &format!("{body}&review={}", token(&text)), Some(ORIGIN))).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        } else {
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        }
    }
    assert!(store.read().unwrap().lawyers.is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn staff_and_cross_origin_refused() {
    let (store, dir) = store();
    assert_eq!(
        send(state(Arc::new(StaffStub), Some(store.clone())), post("/app/admin/firm/address", "address=X", Some(ORIGIN))).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(state(Arc::new(Stub(true)), Some(store.clone())), post("/app/admin/firm/address", "address=X", Some("https://evil.example"))).await.0,
        StatusCode::FORBIDDEN
    );
    assert!(store.read().unwrap().firm_address.is_none());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn replayed_confirmation_refused() {
    let (store, dir) = store();
    let app = routes(state(Arc::new(Stub(true)), Some(store.clone())));
    let (_, body) = send_on(app.clone(), post("/app/admin/firm/address", "address=1+Main+St", Some(ORIGIN))).await;
    let confirm = format!("address=1+Main+St&review={}", token(&body));
    assert_eq!(send_on(app.clone(), post("/app/admin/firm/address/confirm", &confirm, Some(ORIGIN))).await.0, StatusCode::OK);
    assert_eq!(send_on(app, post("/app/admin/firm/address/confirm", &confirm, Some(ORIGIN))).await.0, StatusCode::CONFLICT);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn stale_edit_refused_and_remove_keeps_others() {
    let (store, dir) = store();
    let (_, id1) = store.add_lawyer("Ada", "12345A", "416-555-0100", "ada@example.com", ADMIN_ID).unwrap();
    let (_, id2) = store.add_lawyer("Grace", "P67890", "416-555-0101", "grace@example.com", ADMIN_ID).unwrap();
    let app = routes(state(Arc::new(Stub(true)), Some(store.clone())));
    // Edit with wrong expected values -> confirm step returns 409.
    let body = format!(
        "id={id1}&name=Ada+New&lso_number=12345A&phone=416-555-0100&email=ada%40example.com&expected_name=Wrong&expected_lso_number=12345A&expected_phone=416-555-0100&expected_email=ada%40example.com"
    );
    let (_, review) = send_on(app.clone(), post("/app/admin/firm/lawyer/edit", &body, Some(ORIGIN))).await;
    let (status, _) =
        send_on(app.clone(), post("/app/admin/firm/lawyer/edit/confirm", &format!("{body}&review={}", token(&review)), Some(ORIGIN))).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(store.read().unwrap().lawyers[0].name, "Ada");
    // Correct remove of second lawyer keeps first.
    let d = store.read().unwrap();
    let g = &d.lawyers[1];
    let body =
        format!("id={id2}&expected_name={}&expected_lso_number={}&expected_phone={}&expected_email={}", g.name, g.lso_number, g.phone, g.email);
    let (_, review) = send_on(app.clone(), post("/app/admin/firm/lawyer/remove", &body, Some(ORIGIN))).await;
    let (status, _) = send_on(app, post("/app/admin/firm/lawyer/remove/confirm", &format!("{body}&review={}", token(&review)), Some(ORIGIN))).await;
    assert_eq!(status, StatusCode::OK);
    let d = store.read().unwrap();
    assert_eq!(d.lawyers.len(), 1);
    assert_eq!(d.lawyers[0].id, id1);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn corrupt_store_shown_unavailable_not_empty() {
    let (store, dir) = store();
    store.set_firm_address("1 Main St", ADMIN_ID).unwrap();
    let mut record = std::fs::read(dir.join("firm-settings.bin")).unwrap();
    let last = record.len() - 1;
    record[last] ^= 0xff;
    std::fs::write(dir.join("firm-settings.bin"), record).unwrap();
    let app = routes(state(Arc::new(Stub(true)), Some(store)));
    let (status, page) = send_on(app, get("/app/admin/firm")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("unavailable"), "corrupt store must show unavailable");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn html_in_lawyer_name_is_escaped() {
    let (store, dir) = store();
    store.add_lawyer("<b>Ada</b>", "12345A", "416-555-0100", "ada@example.com", ADMIN_ID).unwrap();
    let (_, page) = send(state(Arc::new(Stub(true)), Some(store)), get("/app/admin/firm")).await;
    assert!(page.contains("&lt;b&gt;Ada&lt;/b&gt;"));
    assert!(!page.contains("<b>Ada</b>"));
    std::fs::remove_dir_all(&dir).unwrap();
}
