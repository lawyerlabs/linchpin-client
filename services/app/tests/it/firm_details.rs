use super::*;
use linchpin_app::firm_settings::{FirmSettingsStore, LawyerDraft};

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
const ORIGIN: &str = "https://firm.example.ts.net";

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&")
}
fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            b' ' => "+".into(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}
fn attr(tag: &str, name: &str) -> Option<String> {
    let pat = format!("{name}=\"");
    let i = tag.find(&pat)? + pat.len();
    Some(unescape(&tag[i..tag[i..].find('"')? + i]))
}

/// Extracts the form with `action` from rendered HTML (optionally the one whose
/// hidden `id` equals `id`), applies `overrides` by field name, returns (action, body).
fn form(html: &str, action: &str, id: Option<&str>, overrides: &[(&str, &str)]) -> (String, String) {
    let mut search = html;
    loop {
        let Some(fi) = search.find("<form") else { panic!("no form for {action}") };
        let tag_end = search[fi..].find('>').unwrap() + fi;
        let tag = &search[fi..=tag_end];
        let end = search[tag_end..].find("</form>").unwrap() + tag_end;
        let chunk = &search[fi..end];
        if attr(tag, "action").as_deref() == Some(action) && id.is_none_or(|want| chunk.contains(&format!("name=\"id\" value=\"{want}\""))) {
            let mut fields: Vec<(String, String)> = Vec::new();
            let mut rest = chunk;
            while let Some(ii) = rest.find("<input") {
                let te = rest[ii..].find('>').unwrap() + ii;
                let itag = &rest[ii..=te];
                if let (Some(n), Some(v)) = (attr(itag, "name"), attr(itag, "value")) {
                    fields.push((n, v));
                }
                rest = &rest[te + 1..];
            }
            while let Some(ti) = rest.find("<textarea") {
                let te = rest[ti..].find('>').unwrap() + ti;
                let ttag = &rest[ti..=te];
                let close = rest[te..].find("</textarea>").unwrap() + te;
                if let Some(n) = attr(ttag, "name") {
                    fields.push((n, unescape(&rest[te + 1..close])));
                }
                rest = &rest[close..];
            }
            for (k, v) in overrides {
                if let Some(f) = fields.iter_mut().find(|(n, _)| n == k) {
                    f.1 = (*v).to_owned();
                } else {
                    fields.push(((*k).to_owned(), (*v).to_owned()));
                }
            }
            let body = fields.iter().map(|(k, v)| format!("{}={}", enc(k), enc(v))).collect::<Vec<_>>().join("&");
            return (action.to_owned(), body);
        }
        search = &search[end..];
    }
}

/// GET the firm page, post the named form with overrides, then post its confirm form.
async fn through_two_steps(app: &axum::Router, action: &str, id: Option<&str>, overrides: &[(&str, &str)]) -> (StatusCode, String) {
    let (_, page) = send_on(app.clone(), get("/app/admin/firm")).await;
    let (a, body) = form(&page, action, id, overrides);
    let (st, confirm) = send_on(app.clone(), post(&a, &body, Some(ORIGIN))).await;
    assert_eq!(st, StatusCode::OK, "step 1 for {a}: {confirm}");
    let (ca, cbody) = form(&confirm, &format!("{action}/confirm"), id, &[]);
    send_on(app.clone(), post(&ca, &cbody, Some(ORIGIN))).await
}

fn draft(name: &str, lso: &str, phone: &str, email: &str) -> LawyerDraft {
    LawyerDraft { name: name.into(), lso_number: lso.into(), phone: phone.into(), email: email.into() }
}
fn seed(store: &FirmSettingsStore, name: &str, lso: &str, phone: &str, email: &str) -> String {
    store.add_lawyer(&draft(name, lso, phone, email), ADMIN_ID).unwrap().1
}

#[tokio::test]
async fn address_and_lawyer_save_reopen_and_escape() {
    let (store, dir) = store();
    let app = routes(state(Arc::new(Stub(true)), Some(store.clone())));
    let (st, body) = through_two_steps(&app, "/app/admin/firm/address", None, &[("address", "1 Main St\nToronto")]).await;
    assert_eq!(st, StatusCode::OK);
    assert!(body.contains("role=\"status\""));
    let (st, _) = through_two_steps(
        &app,
        "/app/admin/firm/lawyer/add",
        None,
        &[("name", "Ada Lovelace"), ("lso_number", "12345A"), ("phone", "416-555-0100"), ("email", "ada@example.com")],
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let d = FirmSettingsStore::open(&dir).unwrap().read().unwrap();
    assert_eq!(d.firm_address.as_deref(), Some("1 Main St\nToronto"));
    assert_eq!(d.lawyers.len(), 1);
    assert_eq!(d.details_history.len(), 2);
    let (_, page) = send_on(app, get("/app/admin/firm")).await;
    assert!(page.contains("Ada Lovelace") && page.contains("ada@example.com"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn step1_rejects_bad_values_exactly_and_keeps_typed_input() {
    let (store, dir) = store();
    let app = routes(state(Arc::new(Stub(true)), Some(store.clone())));
    let (_, page) = send_on(app.clone(), get("/app/admin/firm")).await;
    let (a, body) = form(
        &page,
        "/app/admin/firm/lawyer/add",
        None,
        &[("name", "Ada"), ("lso_number", "bad"), ("phone", "416-555-0100"), ("email", "ada@example.com")],
    );
    let (st, text) = send_on(app.clone(), post(&a, &body, Some(ORIGIN))).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(text.contains("LSO number must be 4 to 8 digits"), "{text}");
    assert!(!text.contains("/lawyer/add/confirm"), "bad value must not reach confirm");
    assert!(text.contains("value=\"bad\""), "typed input kept");
    assert!(text.contains("name=\"lso_number\""), "field present");
    assert!(store.read().unwrap().lawyers.is_empty());
    let (_, page) = send_on(app.clone(), get("/app/admin/firm")).await;
    let (a, body) = form(&page, "/app/admin/firm/address", None, &[("address", "a\nb\nc\nd\ne\nf")]);
    let (st, text) = send_on(app, post(&a, &body, Some(ORIGIN))).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(text.contains("Address must be 5 lines or fewer."), "{text}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn staff_and_cross_origin_refused_on_all_eight_routes() {
    let (store, dir) = store();
    let paths = [
        "/app/admin/firm/address",
        "/app/admin/firm/address/confirm",
        "/app/admin/firm/lawyer/add",
        "/app/admin/firm/lawyer/add/confirm",
        "/app/admin/firm/lawyer/edit",
        "/app/admin/firm/lawyer/edit/confirm",
        "/app/admin/firm/lawyer/remove",
        "/app/admin/firm/lawyer/remove/confirm",
    ];
    const BODY: &str = "address=X&expected_address=&expected_set=0&name=Ada&lso_number=12345A&phone=416-555-0100&email=ada%40example.com&id=x&expected_name=Ada&expected_lso_number=12345A&expected_phone=416-555-0100&expected_email=ada%40example.com&review=r";
    for p in paths {
        let s = send_on(routes(state(Arc::new(StaffStub), Some(store.clone()))), post(p, BODY, Some(ORIGIN))).await.0;
        assert_eq!(s, StatusCode::FORBIDDEN, "staff {p}");
        let s = send_on(routes(state(Arc::new(Stub(true)), Some(store.clone()))), post(p, BODY, Some("https://evil.example"))).await.0;
        assert_eq!(s, StatusCode::FORBIDDEN, "cross-origin {p}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn replayed_confirmation_refused() {
    let (store, dir) = store();
    let app = routes(state(Arc::new(Stub(true)), Some(store.clone())));
    let (_, page) = send_on(app.clone(), get("/app/admin/firm")).await;
    let (a, body) = form(&page, "/app/admin/firm/address", None, &[("address", "1 Main St")]);
    let (_, confirm) = send_on(app.clone(), post(&a, &body, Some(ORIGIN))).await;
    let (ca, cbody) = form(&confirm, "/app/admin/firm/address/confirm", None, &[]);
    assert_eq!(send_on(app.clone(), post(&ca, &cbody, Some(ORIGIN))).await.0, StatusCode::OK);
    assert_eq!(send_on(app, post(&ca, &cbody, Some(ORIGIN))).await.0, StatusCode::CONFLICT);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn stale_address_edit_remove_after_second_admin_change_then_409_form_works() {
    let (store, dir) = store();
    store.set_firm_address("1 Main St", &None, ADMIN_ID).unwrap();
    let id1 = seed(&store, "Ada", "12345A", "416-555-0100", "ada@example.com");
    let id2 = seed(&store, "Grace", "P67890", "416-555-0101", "grace@example.com");
    let app = routes(state(Arc::new(Stub(true)), Some(store.clone())));
    // Address: review, second admin changes it, confirm -> 409; resubmit 409 form -> OK.
    let (_, page) = send_on(app.clone(), get("/app/admin/firm")).await;
    let (a, body) = form(&page, "/app/admin/firm/address", None, &[("address", "2 New St")]);
    let (_, confirm) = send_on(app.clone(), post(&a, &body, Some(ORIGIN))).await;
    store.set_firm_address("9 Other St", &Some("1 Main St".into()), "second-admin").unwrap();
    let (ca, cbody) = form(&confirm, "/app/admin/firm/address/confirm", None, &[]);
    let (st, page409) = send_on(app.clone(), post(&ca, &cbody, Some(ORIGIN))).await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert!(page409.contains("2 New St"), "typed input kept on 409");
    let (a2, body2) = form(&page409, "/app/admin/firm/address", None, &[]);
    assert_eq!(send_on(app.clone(), post(&a2, &body2, Some(ORIGIN))).await.0, StatusCode::OK);
    let (st, _) = through_two_steps(&app, "/app/admin/firm/address", None, &[("address", "2 New St")]).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(store.read().unwrap().firm_address.as_deref(), Some("2 New St"));
    // Edit: review, second admin edits same lawyer, confirm -> 409; resubmit 409 edit form -> OK.
    let (_, page) = send_on(app.clone(), get("/app/admin/firm")).await;
    let (a, body) = form(&page, "/app/admin/firm/lawyer/edit", Some(&id1), &[("name", "Ada Typed")]);
    let (_, confirm) = send_on(app.clone(), post(&a, &body, Some(ORIGIN))).await;
    let cur = store.read().unwrap().lawyers.iter().find(|l| l.id == id1).unwrap().clone();
    store
        .update_lawyer(&id1, &LawyerDraft::from_lawyer(&cur), &draft("Ada Other", "12345A", "416-555-0100", "ada@example.com"), "second-admin")
        .unwrap();
    let (ca, cbody) = form(&confirm, "/app/admin/firm/lawyer/edit/confirm", Some(&id1), &[]);
    let (st, page409) = send_on(app.clone(), post(&ca, &cbody, Some(ORIGIN))).await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert!(page409.contains("Ada Typed"), "typed edit kept on 409");
    let (a2, body2) = form(&page409, "/app/admin/firm/lawyer/edit", Some(&id1), &[]);
    assert_eq!(send_on(app.clone(), post(&a2, &body2, Some(ORIGIN))).await.0, StatusCode::OK);
    let (st, _) = through_two_steps(&app, "/app/admin/firm/lawyer/edit", Some(&id1), &[("name", "Ada Typed")]).await;
    assert_eq!(st, StatusCode::OK);
    // Remove: review, second admin edits lawyer, confirm -> 409; lawyer still present.
    let (_, page) = send_on(app.clone(), get("/app/admin/firm")).await;
    let (a, body) = form(&page, "/app/admin/firm/lawyer/remove", Some(&id2), &[]);
    let (_, confirm) = send_on(app.clone(), post(&a, &body, Some(ORIGIN))).await;
    let cur = store.read().unwrap().lawyers.iter().find(|l| l.id == id2).unwrap().clone();
    store
        .update_lawyer(&id2, &LawyerDraft::from_lawyer(&cur), &draft("Grace Changed", "P67890", "416-555-0101", "grace@example.com"), "second-admin")
        .unwrap();
    let (ca, cbody) = form(&confirm, "/app/admin/firm/lawyer/remove/confirm", Some(&id2), &[]);
    let (st, _) = send_on(app.clone(), post(&ca, &cbody, Some(ORIGIN))).await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(store.read().unwrap().lawyers.len(), 2);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn edit_and_remove_one_lawyer_leave_others_unchanged() {
    let (store, dir) = store();
    let id1 = seed(&store, "Ada", "12345A", "416-555-0100", "ada@example.com");
    let id2 = seed(&store, "Grace", "P67890", "416-555-0101", "grace@example.com");
    let app = routes(state(Arc::new(Stub(true)), Some(store.clone())));
    let (st, _) = through_two_steps(&app, "/app/admin/firm/lawyer/edit", Some(&id1), &[("name", "Ada L.")]).await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = through_two_steps(&app, "/app/admin/firm/lawyer/remove", Some(&id2), &[]).await;
    assert_eq!(st, StatusCode::OK);
    let d = store.read().unwrap();
    assert_eq!(d.lawyers.len(), 1);
    assert_eq!(d.lawyers[0].name, "Ada L.");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn corrupt_store_shown_unavailable_not_empty() {
    let (store, dir) = store();
    store.set_firm_address("1 Main St", &None, ADMIN_ID).unwrap();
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
    seed(&store, "<b>Ada</b>", "12345A", "416-555-0100", "ada@example.com");
    let (_, page) = send_on(routes(state(Arc::new(Stub(true)), Some(store))), get("/app/admin/firm")).await;
    assert!(page.contains("&lt;b&gt;Ada&lt;/b&gt;"));
    assert!(!page.contains("<b>Ada</b>"));
    std::fs::remove_dir_all(&dir).unwrap();
}
