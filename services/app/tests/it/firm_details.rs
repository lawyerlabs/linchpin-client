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
            let body = fields.iter().map(|(k, v)| format!("{}={}", enc(k), enc(&v.replace('\n', "\r\n")))).collect::<Vec<_>>().join("&");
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
        let s = send_on(routes(state(Arc::new(Stub(true)), Some(store.clone()))), post(p, BODY, None)).await.0;
        assert_eq!(s, StatusCode::FORBIDDEN, "no origin {p}");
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
    let (_, confirm2) = send_on(app.clone(), post(&a2, &body2, Some(ORIGIN))).await;
    let (ca2, cb2) = form(&confirm2, "/app/admin/firm/address/confirm", None, &[]);
    assert_eq!(send_on(app.clone(), post(&ca2, &cb2, Some(ORIGIN))).await.0, StatusCode::OK);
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
    let (_, confirm2) = send_on(app.clone(), post(&a2, &body2, Some(ORIGIN))).await;
    let (ca2, cb2) = form(&confirm2, "/app/admin/firm/lawyer/edit/confirm", Some(&id1), &[]);
    assert_eq!(send_on(app.clone(), post(&ca2, &cb2, Some(ORIGIN))).await.0, StatusCode::OK);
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

#[tokio::test]
async fn two_line_address_change_through_both_steps_and_from_409() {
    let (store, dir) = store();
    let app = routes(state(Arc::new(Stub(true)), Some(store.clone())));
    let (st, _) = through_two_steps(&app, "/app/admin/firm/address", None, &[("address", "1 Main St\nToronto")]).await;
    assert_eq!(st, StatusCode::OK);
    // Change the saved two-line address (hidden expected arrives as CRLF).
    let (st, _) = through_two_steps(&app, "/app/admin/firm/address", None, &[("address", "2 New St\nOttawa")]).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(store.read().unwrap().firm_address.as_deref(), Some("2 New St\nOttawa"));
    // Same change, but from a 409 page, through both steps.
    let (_, page) = send_on(app.clone(), get("/app/admin/firm")).await;
    let (a, body) = form(&page, "/app/admin/firm/address", None, &[("address", "3 Third St\nHalifax")]);
    let (_, confirm) = send_on(app.clone(), post(&a, &body, Some(ORIGIN))).await;
    store.set_firm_address("9 Other St\nNowhere", &Some("2 New St\nOttawa".into()), "second-admin").unwrap();
    let (ca, cbody) = form(&confirm, "/app/admin/firm/address/confirm", None, &[]);
    let (st, page409) = send_on(app.clone(), post(&ca, &cbody, Some(ORIGIN))).await;
    assert_eq!(st, StatusCode::CONFLICT);
    let (a2, body2) = form(&page409, "/app/admin/firm/address", None, &[]);
    let (_, confirm2) = send_on(app.clone(), post(&a2, &body2, Some(ORIGIN))).await;
    let (ca2, cb2) = form(&confirm2, "/app/admin/firm/address/confirm", None, &[]);
    assert_eq!(send_on(app, post(&ca2, &cb2, Some(ORIGIN))).await.0, StatusCode::OK);
    assert_eq!(store.read().unwrap().firm_address.as_deref(), Some("3 Third St\nHalifax"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn edit_of_removed_lawyer_offers_add_form_and_completes() {
    let (store, dir) = store();
    let id1 = seed(&store, "Ada", "12345A", "416-555-0100", "ada@example.com");
    let app = routes(state(Arc::new(Stub(true)), Some(store.clone())));
    let (_, page) = send_on(app.clone(), get("/app/admin/firm")).await;
    let (a, body) = form(&page, "/app/admin/firm/lawyer/edit", Some(&id1), &[("name", "Ada Typed")]);
    let (_, confirm) = send_on(app.clone(), post(&a, &body, Some(ORIGIN))).await;
    let cur = store.read().unwrap().lawyers.iter().find(|l| l.id == id1).unwrap().clone();
    store.remove_lawyer(&id1, &LawyerDraft::from_lawyer(&cur), "second-admin").unwrap();
    let (ca, cbody) = form(&confirm, "/app/admin/firm/lawyer/edit/confirm", Some(&id1), &[]);
    let (st, page409) = send_on(app.clone(), post(&ca, &cbody, Some(ORIGIN))).await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert!(page409.contains("was removed"), "must say the lawyer was removed");
    assert!(page409.contains("value=\"Ada Typed\""), "typed values in Add form");
    let (a2, body2) = form(&page409, "/app/admin/firm/lawyer/add", None, &[]);
    let (_, confirm2) = send_on(app.clone(), post(&a2, &body2, Some(ORIGIN))).await;
    let (ca2, cb2) = form(&confirm2, "/app/admin/firm/lawyer/add/confirm", None, &[]);
    assert_eq!(send_on(app, post(&ca2, &cb2, Some(ORIGIN))).await.0, StatusCode::OK);
    assert_eq!(store.read().unwrap().lawyers.len(), 1);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn refused_first_step_for_removed_lawyer_keeps_typed_values() {
    let (store, dir) = store();
    let id = seed(&store, "Ada", "12345A", "416-555-0100", "ada@example.com");
    let app = routes(state(Arc::new(Stub(true)), Some(store.clone())));
    let (_, page) = send_on(app.clone(), get("/app/admin/firm")).await;
    let (a, body) = form(&page, "/app/admin/firm/lawyer/edit", Some(&id), &[("name", "Ada Typed"), ("lso_number", "bad")]);
    let cur = store.read().unwrap().lawyers[0].clone();
    store.remove_lawyer(&id, &LawyerDraft::from_lawyer(&cur), "second-admin").unwrap();
    let (st, page) = send_on(app, post(&a, &body, Some(ORIGIN))).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(page.contains("was removed") && page.contains("id=\"err-lawyer-add-lso_number\""));
    let (_, body) = form(&page, "/app/admin/firm/lawyer/add", None, &[]);
    assert!(body.contains("Ada+Typed"), "{body}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn submitted_lawyer_id_is_escaped_when_settings_are_unreadable() {
    let (store, dir) = store();
    std::fs::write(dir.join("firm-settings.bin"), b"junk").unwrap();
    let app = routes(state(Arc::new(Stub(true)), Some(store)));
    let body = "id=%22%3E%3Cb%3Ex&name=&lso_number=12345A&phone=416-555-0100&email=a%40example.com&expected_name=&expected_lso_number=&expected_phone=&expected_email=";
    let (st, page) = send_on(app, post("/app/admin/firm/lawyer/edit", body, Some(ORIGIN))).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(page.contains("&lt;b&gt;x") && !page.contains("<b>x"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn error_targets_one_form_with_two_lawyers() {
    let (store, dir) = store();
    let id1 = seed(&store, "Ada", "12345A", "416-555-0100", "ada@example.com");
    seed(&store, "Grace", "P67890", "416-555-0101", "grace@example.com");
    let app = routes(state(Arc::new(Stub(true)), Some(store.clone())));
    let (_, page) = send_on(app.clone(), get("/app/admin/firm")).await;
    let (a, body) = form(&page, "/app/admin/firm/lawyer/edit", Some(&id1), &[("lso_number", "bad")]);
    let (st, text) = send_on(app, post(&a, &body, Some(ORIGIN))).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(text.matches("aria-invalid=\"true\"").count(), 1, "exactly one invalid field");
    assert_eq!(text.matches("role=\"alert\"").count(), 1, "exactly one alert");
    let mut ids: Vec<&str> = text.split("id=\"").skip(1).filter_map(|t| t.split('"').next()).collect();
    ids.sort_unstable();
    assert!(ids.windows(2).all(|w| w[0] != w[1]), "duplicate ids: {ids:?}");
    assert!(text.contains(&format!("err-lawyer-{id1}-lso_number")), "error on the edited lawyer");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn corrupt_store_get_shows_banner_only_and_post_keeps_typed() {
    let (store, dir) = store();
    store.set_firm_address("1 Main St", &None, ADMIN_ID).unwrap();
    let mut record = std::fs::read(dir.join("firm-settings.bin")).unwrap();
    let last = record.len() - 1;
    record[last] ^= 0xff;
    std::fs::write(dir.join("firm-settings.bin"), record).unwrap();
    let app = routes(state(Arc::new(Stub(true)), Some(store)));
    let (_, page) = send_on(app.clone(), get("/app/admin/firm")).await;
    assert!(page.contains("unavailable"));
    assert!(!page.contains("No lawyers yet."));
    assert!(
        !page.contains("action=\"/app/admin/firm/address\"") && !page.contains("action=\"/app/admin/firm/lawyer/add\""),
        "no firm-details forms on a plain unavailable GET"
    );
    // POST through both steps with typed values: banner plus only the submitted form.
    let (_, confirm) = send_on(app.clone(), post("/app/admin/firm/address", "address=Typed+St&expected_address=&expected_set=0", Some(ORIGIN))).await;
    let (ca, cbody) = form(&confirm, "/app/admin/firm/address/confirm", None, &[]);
    let (st, text) = send_on(app, post(&ca, &cbody, Some(ORIGIN))).await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE);
    assert!(text.contains("unavailable") && text.contains("Typed St"), "typed values kept on unavailable");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn duplicate_lso_refused_on_add_and_edit_over_http() {
    let (store, dir) = store();
    let id1 = seed(&store, "Ada", "12345A", "416-555-0100", "ada@example.com");
    let app = routes(state(Arc::new(Stub(true)), Some(store.clone())));
    let (st, _) = through_two_steps(
        &app,
        "/app/admin/firm/lawyer/add",
        None,
        &[("name", "Bob"), ("lso_number", "12345A"), ("phone", "416-555-0102"), ("email", "bob@example.com")],
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    seed(&store, "Grace", "P67890", "416-555-0101", "grace@example.com");
    let (st, _) = through_two_steps(&app, "/app/admin/firm/lawyer/edit", Some(&id1), &[("lso_number", "P67890")]).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(store.read().unwrap().lawyers.len(), 2);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn quotes_and_html_escaped_on_list_buttons_and_confirm() {
    let (store, dir) = store();
    seed(&store, "<b>\"Ada\"</b>", "12345A", "416-555-0100", "ada@example.com");
    let app = routes(state(Arc::new(Stub(true)), Some(store)));
    let (_, page) = send_on(app.clone(), get("/app/admin/firm")).await;
    assert!(page.contains("&lt;b&gt;&quot;Ada&quot;&lt;/b&gt;"), "escaped on list/buttons");
    assert!(!page.contains("<b>\"Ada\"</b>"));
    let (a, body) = form(&page, "/app/admin/firm/lawyer/remove", None, &[]);
    let (_, confirm) = send_on(app, post(&a, &body, Some(ORIGIN))).await;
    assert!(confirm.contains("&lt;b&gt;&quot;Ada&quot;&lt;/b&gt;"));
    assert!(!confirm.contains("<b>\"Ada\"</b>"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn remove_of_already_removed_lawyer_shows_note_only() {
    let (store, dir) = store();
    let id1 = seed(&store, "Ada", "12345A", "416-555-0100", "ada@example.com");
    let app = routes(state(Arc::new(Stub(true)), Some(store.clone())));
    let (_, page) = send_on(app.clone(), get("/app/admin/firm")).await;
    let (a, body) = form(&page, "/app/admin/firm/lawyer/remove", Some(&id1), &[]);
    let (_, confirm) = send_on(app.clone(), post(&a, &body, Some(ORIGIN))).await;
    let cur = store.read().unwrap().lawyers.iter().find(|l| l.id == id1).unwrap().clone();
    store.remove_lawyer(&id1, &LawyerDraft::from_lawyer(&cur), "second-admin").unwrap();
    let (ca, cbody) = form(&confirm, "/app/admin/firm/lawyer/remove/confirm", Some(&id1), &[]);
    let (st, text) = send_on(app, post(&ca, &cbody, Some(ORIGIN))).await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert!(text.contains("already been removed"));
    assert!(!text.contains("value=\"Ada\""), "Add form must not be filled");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn message_boundaries_match_contract_rules() {
    let (store, dir) = store();
    let app = routes(state(Arc::new(Stub(true)), Some(store)));
    // Step 1 only: 200 with a confirm form means accepted, 422 means refused.
    async fn step1(app: &axum::Router, overrides: &[(&str, &str)]) -> StatusCode {
        let (_, page) = send_on(app.clone(), get("/app/admin/firm")).await;
        let (a, body) = form(&page, "/app/admin/firm/lawyer/add", None, overrides);
        send_on(app.clone(), post(&a, &body, Some(ORIGIN))).await.0
    }
    let base = [("name", "Ada"), ("phone", "416-555-0100"), ("email", "ada@example.com")];
    let with_lso = |lso: &'static str| [("name", "Ada"), ("lso_number", lso), ("phone", "416-555-0100"), ("email", "ada@example.com")];
    assert_eq!(step1(&app, &with_lso("12345")).await, StatusCode::UNPROCESSABLE_ENTITY, "bare digits refused");
    assert_eq!(step1(&app, &with_lso("P12345")).await, StatusCode::OK);
    assert_eq!(step1(&app, &with_lso("12345A")).await, StatusCode::OK);
    assert_eq!(step1(&app, &with_lso("123A")).await, StatusCode::UNPROCESSABLE_ENTITY, "3 digits refused");
    assert_eq!(step1(&app, &with_lso("12345678A")).await, StatusCode::OK, "8 digits + letter allowed");
    assert_eq!(step1(&app, &with_lso("123456789A")).await, StatusCode::UNPROCESSABLE_ENTITY, "9 digits refused");
    let with_phone = |p: &'static str| [("name", "Ada"), ("lso_number", "12345A"), ("phone", p), ("email", "ada@example.com")];
    assert_eq!(step1(&app, &with_phone("416.555.0100")).await, StatusCode::OK, "dots allowed");
    assert_eq!(step1(&app, &with_phone("416-555-0100 x42")).await, StatusCode::OK, "extension allowed");
    assert_eq!(step1(&app, &with_phone("123")).await, StatusCode::UNPROCESSABLE_ENTITY, "under 7 digits");
    let _ = base;
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn full_record_and_failed_write_give_true_messages() {
    let (store, dir) = store();
    // History fills the record. A long actor whose characters JSON must escape needs fewer saves.
    let actor = "\"".repeat(128);
    let long = |i: usize| format!("{i} {}", "x".repeat(380));
    let mut current = None;
    for i in 0.. {
        let next = long(i);
        if store.set_firm_address(&next, &current, &actor).is_err() {
            break;
        }
        current = Some(next);
    }
    let app = routes(state(Arc::new(Stub(true)), Some(store.clone())));
    let (st, page) = through_two_steps(&app, "/app/admin/firm/address", None, &[("address", &long(9999))]).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(page.contains("The firm settings record is full. Your change was not saved."));
    assert_eq!(store.read().unwrap().firm_address, current);
    std::fs::remove_dir_all(&dir).unwrap();

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let (store, dir) = self::store();
        store.set_firm_address("1 Main St", &None, "admin").unwrap();
        let app = routes(state(Arc::new(Stub(true)), Some(store.clone())));
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        // Root ignores folder permissions, so the write cannot be made to fail.
        let enforced = std::fs::write(dir.join("probe"), b"").is_err();
        let (st, page) = through_two_steps(&app, "/app/admin/firm/address", None, &[("address", "2 Main St")]).await;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        if enforced {
            assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE);
            assert!(page.contains("Could not save. Try again.") && page.contains("2 Main St"));
            assert_eq!(store.read().unwrap().firm_address.as_deref(), Some("1 Main St"));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
