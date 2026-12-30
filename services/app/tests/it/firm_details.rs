use super::*;
use linchpin_app::firm_settings::{FirmDetails, FirmSettingsStore, LawyerDraft};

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
        convert: None,
        finance: None,
        time: None,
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

/// The fields of the form that a browser sends to `action`, with the `typed` ones changed.
fn form(html: &str, action: &str, typed: &[(&str, &str)]) -> String {
    let (_, rest) = html.split_once(&format!("action=\"{action}\"")).unwrap_or_else(|| panic!("no form for {action}: {html}"));
    let (form, _) = rest.split_once("</form>").unwrap();
    let mut fields: Vec<(String, String)> = Vec::new();
    for tag in form.split("<input").skip(1).map(|t| t.split('>').next().unwrap()) {
        fields.extend(attr(tag, "name").zip(attr(tag, "value")));
    }
    for area in form.split("<textarea").skip(1) {
        let (tag, rest) = area.split_once('>').unwrap();
        // A browser removes the first line break of a text area.
        let text = rest.split("</textarea>").next().unwrap();
        fields.push((attr(tag, "name").unwrap(), unescape(text.strip_prefix('\n').unwrap_or(text))));
    }
    for (name, value) in typed {
        let field = fields.iter_mut().find(|(n, _)| n == name).unwrap_or_else(|| panic!("no control {name}"));
        field.1 = (*value).to_owned();
    }
    fields.iter().map(|(k, v)| format!("{}={}", enc(k), enc(&v.replace('\n', "\r\n")))).collect::<Vec<_>>().join("&")
}

const PAGE: &str = "/app/admin/firm";
const SAVE: &str = "/app/admin/firm/save";
const REMOVE: &str = "/app/admin/firm/lawyer/remove";

/// Opens the page, types, and saves.
async fn save(app: &axum::Router, typed: &[(&str, &str)]) -> (StatusCode, String) {
    let (_, page) = send_on(app.clone(), get(PAGE)).await;
    send_on(app.clone(), post(SAVE, &form(&page, SAVE, typed), Some(ORIGIN))).await
}

fn admin(store: &Arc<FirmSettingsStore>) -> axum::Router {
    routes(state(Arc::new(Stub(true)), Some(store.clone())))
}

fn draft(name: &str, lso: &str) -> LawyerDraft {
    let email = format!("{}@example.com", lso.to_lowercase());
    LawyerDraft { name: name.into(), lso_number: lso.into(), phone: "416-555-0100".into(), email }
}
/// Saves the details as `change` makes them, as another administrator.
fn change(store: &FirmSettingsStore, add: Option<&LawyerDraft>, change: impl FnOnce(&mut FirmDetails)) {
    let settings = store.read().unwrap();
    let was = FirmDetails { name: settings.firm_name, address: settings.firm_address, lawyers: settings.lawyers };
    let mut new = was.clone();
    change(&mut new);
    store.save_details(&was, new, add, "second-admin").unwrap();
}
/// A firm with a name, an address and these lawyers. Returns the lawyer IDs.
fn seed(store: &FirmSettingsStore, lawyers: &[(&str, &str)]) -> Vec<String> {
    change(store, None, |d| (d.name, d.address) = (Some("Law LLP".into()), Some("1 Main St\nToronto".into())));
    for (name, lso) in lawyers {
        change(store, Some(&draft(name, lso)), |_| ());
    }
    store.read().unwrap().lawyers.into_iter().map(|l| l.id).collect()
}
fn control(id: &str, part: &str) -> String {
    format!("lawyer.{id}.{part}")
}

#[tokio::test]
async fn one_save_writes_the_name_the_address_and_a_new_lawyer() {
    let (store, dir) = store();
    let app = admin(&store);
    let ada = [("new.name", "Ada Lovelace"), ("new.lso_number", "12345A"), ("new.phone", "416-555-0100"), ("new.email", "ada@example.com")];
    let (_, page) = send_on(app.clone(), get(PAGE)).await;
    let typed = [&[("name", "Law LLP"), ("address", "1 Main St\nToronto")][..], &ada].concat();
    let response = app.clone().oneshot(post(SAVE, &form(&page, SAVE, &typed), Some(ORIGIN))).await.unwrap();
    assert_eq!((response.status(), &response.headers()[header::LOCATION]), (StatusCode::SEE_OTHER, &"/app/admin/firm?done=saved".parse().unwrap()));
    let d = FirmSettingsStore::open(&dir).unwrap().read().unwrap();
    assert_eq!((d.firm_name.as_deref(), d.firm_name_actor.as_deref()), (Some("Law LLP"), Some(ADMIN_ID)));
    assert_eq!(d.firm_address.as_deref(), Some("1 Main St\nToronto"));
    assert_eq!((d.lawyers.len(), d.details_history.len(), d.firm_name_history.len()), (1, 2, 1));
    let (_, page) = send_on(app.clone(), get("/app/admin/firm?done=saved")).await;
    assert!(page.contains("Firm details saved.") && page.contains("class=\"cell-name\">Ada Lovelace<") && page.contains("ada@example.com</td>"));
    assert_eq!(page.matches("type=\"submit\"").count(), 1, "one Save for the page");
    // A save with no change adds no history.
    assert_eq!(save(&app, &[]).await.0, StatusCode::SEE_OTHER);
    assert_eq!(store.read().unwrap().details_history.len(), 2);
    // Get started links to the only editor, and the save returns there.
    let (_, page) = send_on(app.clone(), get("/app/admin/onboarding")).await;
    assert!(!page.contains(SAVE) && page.contains("/app/admin/firm?from=onboarding"));
    let (_, page) = send_on(app.clone(), get("/app/admin/firm?from=onboarding")).await;
    let response = app.oneshot(post(SAVE, &form(&page, SAVE, &[("name", "New LLP")]), Some(ORIGIN))).await.unwrap();
    assert_eq!(response.headers()[header::LOCATION], "/app/admin/onboarding?done=firm");
    assert_eq!(store.read().unwrap().firm_name.as_deref(), Some("New LLP"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn each_bad_field_is_marked_and_nothing_is_saved() {
    let (store, dir) = store();
    let ids = seed(&store, &[("Ada", "12345A"), ("Grace", "P67890")]);
    let before = std::fs::read(dir.join("firm-settings.bin")).unwrap();
    let (ada_lso, new_lso) = (control(&ids[0], "lso_number"), "new.lso_number");
    let typed = [("name", ""), ("address", "a\nb\nc\nd\ne\nf"), (&ada_lso, "bad"), ("new.name", "Bob"), (new_lso, "P67890")];
    let typed = [&typed[..], &[("new.phone", "416-555-0102"), ("new.email", "bob@example.com")]].concat();
    for from in [PAGE, "/app/admin/firm?from=onboarding"] {
        let app = admin(&store);
        let (_, page) = send_on(app.clone(), get(from)).await;
        let (st, text) = send_on(app, post(SAVE, &form(&page, SAVE, &typed), Some(ORIGIN))).await;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
        for control in ["name", "address", &ada_lso, new_lso] {
            assert!(
                text.contains(&format!("aria-describedby=\"err-firm-{control}\"")) && text.contains(&format!("id=\"err-firm-{control}\"")),
                "{control}"
            );
        }
        assert_eq!(text.matches("aria-invalid=\"true\"").count(), 4);
        for message in [
            "Enter the firm name.",
            "Address must be 5 lines or fewer.",
            "LSO number must be 4 to 8 digits",
            "Another lawyer already has this LSO number.",
        ] {
            assert!(text.contains(message), "{message}");
        }
        assert!(text.contains("value=\"bad\"") && text.contains("value=\"Bob\"") && text.contains("a\nb\nc\nd\ne\nf"), "the typed values stay");
        // The typed values and the error are not in a closed section.
        assert_eq!(text.matches("<details class=\"row-edit\" open>").count(), 1);
        assert_eq!(text.matches("<details class=\"reveal\" open>").count(), 1);
        assert_eq!(text.contains("Back to setup"), from != PAGE);
        let mut names: Vec<&str> = text.split(" id=\"").skip(1).filter_map(|t| t.split('"').next()).collect();
        names.sort_unstable();
        assert!(names.windows(2).all(|w| w[0] != w[1]), "duplicate ids: {names:?}");
        assert_eq!(std::fs::read(dir.join("firm-settings.bin")).unwrap(), before);
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn the_fields_follow_the_contract_rules() {
    let (store, dir) = store();
    let mut lso = 0;
    let ok = [
        ("new.lso_number", "P12345"),
        ("new.lso_number", "12345A"),
        ("new.lso_number", "12345678A"),
        ("new.phone", "416.555.0100"),
        ("new.phone", "416-555-0100 x42"),
    ];
    let bad = [
        ("new.lso_number", "12345"),
        ("new.lso_number", "123A"),
        ("new.lso_number", "123456789A"),
        ("new.phone", "123"),
        ("new.email", ""),
        ("name", "A\nB"),
    ];
    for (typed, status) in ok.map(|t| (t, StatusCode::SEE_OTHER)).into_iter().chain(bad.map(|t| (t, StatusCode::UNPROCESSABLE_ENTITY))) {
        lso += 1;
        let number = format!("9000{lso}B");
        let mut fields = vec![
            ("name", "Law LLP"),
            ("new.name", "Ada"),
            ("new.lso_number", &number),
            ("new.phone", "416-555-0100"),
            ("new.email", "a@example.com"),
        ];
        fields.push(typed);
        assert_eq!(save(&admin(&store), &fields).await.0, status, "{typed:?}");
    }
    // The address is optional until it is set.
    assert_eq!(store.read().unwrap().firm_address, None);
    assert_eq!(save(&admin(&store), &[("address", "1 Main St")]).await.0, StatusCode::SEE_OTHER);
    assert_eq!(save(&admin(&store), &[("address", "")]).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn staff_and_other_origins_are_refused() {
    let (store, dir) = store();
    let id = seed(&store, &[("Ada", "12345A")]).remove(0);
    let before = std::fs::read(dir.join("firm-settings.bin")).unwrap();
    let app = admin(&store);
    let staff = routes(state(Arc::new(StaffStub), Some(store.clone())));
    let (_, page) = send_on(app.clone(), get(PAGE)).await;
    let confirm = format!("{REMOVE}?id={id}");
    let (_, removal) = send_on(app.clone(), get(&confirm)).await;
    for (path, body) in [(SAVE, form(&page, SAVE, &[("name", "X")])), (REMOVE, form(&removal, REMOVE, &[]))] {
        assert_eq!(send_on(staff.clone(), post(path, &body, Some(ORIGIN))).await.0, StatusCode::FORBIDDEN, "staff {path}");
        for origin in [Some("https://evil.example"), None] {
            assert_eq!(send_on(app.clone(), post(path, &body, origin)).await.0, StatusCode::FORBIDDEN, "{origin:?} {path}");
        }
    }
    for path in [PAGE, &confirm] {
        assert_eq!(send_on(staff.clone(), get(path)).await.0, StatusCode::FORBIDDEN);
    }
    assert_eq!(std::fs::read(dir.join("firm-settings.bin")).unwrap(), before);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A save from an old page keeps the changes of both administrators.
#[tokio::test]
async fn a_stale_save_shows_the_current_details_with_the_typed_changes() {
    let (store, dir) = store();
    let ids = seed(&store, &[("Ada", "12345A"), ("Grace", "P67890")]);
    let app = admin(&store);
    let (_, page) = send_on(app.clone(), get(PAGE)).await;
    let body = form(&page, SAVE, &[("address", "2 New St\nOttawa"), (&control(&ids[0], "name"), "Ada Typed")]);
    change(&store, Some(&draft("Bob", "55555C")), |d| {
        d.name = Some("Other LLP".into());
        d.lawyers[0].phone = "647-555-0199".into();
    });
    let (st, page) = send_on(app.clone(), post(SAVE, &body, Some(ORIGIN))).await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert!(page.contains("Another administrator changed the firm details"));
    let d = store.read().unwrap();
    assert_eq!((d.firm_address.as_deref(), d.lawyers[0].name.as_str()), (Some("1 Main St\nToronto"), "Ada"), "nothing is saved");
    // The page has both changes. A second save writes them.
    assert_eq!(send_on(app, post(SAVE, &form(&page, SAVE, &[]), Some(ORIGIN))).await.0, StatusCode::SEE_OTHER);
    let d = store.read().unwrap();
    assert_eq!((d.firm_name.as_deref(), d.firm_address.as_deref()), (Some("Other LLP"), Some("2 New St\nOttawa")));
    assert_eq!((d.lawyers[0].name.as_str(), d.lawyers[0].phone.as_str(), d.lawyers.len()), ("Ada Typed", "647-555-0199", 3));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn a_changed_lawyer_that_was_removed_becomes_a_new_one() {
    let (store, dir) = store();
    let id = seed(&store, &[("Ada", "12345A")]).remove(0);
    let app = admin(&store);
    let (_, page) = send_on(app.clone(), get(PAGE)).await;
    let body = form(&page, SAVE, &[(&control(&id, "name"), "Ada Typed")]);
    store.remove_lawyer(&id, &draft("Ada", "12345A"), "second-admin").unwrap();
    let (st, page) = send_on(app.clone(), post(SAVE, &body, Some(ORIGIN))).await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert!(page.contains("name=\"new.name\"") && page.contains("value=\"Ada Typed\""));
    assert_eq!(send_on(app, post(SAVE, &form(&page, SAVE, &[]), Some(ORIGIN))).await.0, StatusCode::SEE_OTHER);
    let d = store.read().unwrap();
    assert!(d.lawyers.len() == 1 && d.lawyers[0].name == "Ada Typed" && d.lawyers[0].id != id);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn removal_needs_a_confirmation_that_works_one_time() {
    let (store, dir) = store();
    let ids = seed(&store, &[("Ada", "12345A"), ("Grace", "P67890")]);
    let app = admin(&store);
    let confirm = |id: &str| get(&format!("{REMOVE}?id={id}"));
    let (_, page) = send_on(app.clone(), get(PAGE)).await;
    assert!(page.contains(&format!("href=\"{REMOVE}?id={}\"", ids[0])));
    let (st, page) = send_on(app.clone(), confirm(&ids[0])).await;
    assert!(st == StatusCode::OK && page.contains("Remove this lawyer?") && page.contains("12345A"));
    let ada = form(&page, REMOVE, &[]);
    // The confirmation of one lawyer does not remove another.
    let other = ada.replace(&ids[0], &ids[1]);
    assert_eq!(send_on(app.clone(), post(REMOVE, &other, Some(ORIGIN))).await.0, StatusCode::CONFLICT);
    // A change after the confirmation page makes it stale.
    let (_, page) = send_on(app.clone(), confirm(&ids[1])).await;
    change(&store, None, |d| d.lawyers[1].name = "Grace Changed".into());
    assert_eq!(send_on(app.clone(), post(REMOVE, &form(&page, REMOVE, &[]), Some(ORIGIN))).await.0, StatusCode::CONFLICT);
    assert_eq!(store.read().unwrap().lawyers.len(), 2);
    let (_, page) = send_on(app.clone(), confirm(&ids[0])).await;
    let ada = form(&page, REMOVE, &[]);
    assert_eq!(send_on(app.clone(), post(REMOVE, &ada, Some(ORIGIN))).await.0, StatusCode::SEE_OTHER);
    let (st, page) = send_on(app.clone(), post(REMOVE, &ada, Some(ORIGIN))).await;
    assert!(st == StatusCode::CONFLICT && page.contains("already been removed"));
    assert_eq!(send_on(app, confirm(&ids[0])).await.0, StatusCode::NOT_FOUND);
    assert_eq!(store.read().unwrap().lawyers.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["Grace Changed"]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn html_in_values_and_field_names_is_escaped() {
    let (store, dir) = store();
    let id = seed(&store, &[("<b>\"Ada\"</b>", "12345A")]).remove(0);
    let app = admin(&store);
    let (_, bad) = save(&app, &[("name", ""), ("address", "</textarea><b>x")]).await;
    let forged = "lawyers=%22%3E%3Cb%3Ex&name=%22%3E%3Cb%3Ex&was.name=%22%3E%3Cb%3Ex";
    let (_, forged) = send_on(app.clone(), post(SAVE, forged, Some(ORIGIN))).await;
    for page in [send_on(app.clone(), get(PAGE)).await.1, send_on(app, get(&format!("{REMOVE}?id={id}"))).await.1, bad, forged] {
        assert!(page.contains("&lt;b&gt;") && !page.contains("<b>"), "{page}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn an_unreadable_record_shows_no_empty_form_and_a_save_keeps_the_typed_values() {
    let (store, dir) = store();
    seed(&store, &[]);
    let app = admin(&store);
    let (_, page) = send_on(app.clone(), get(PAGE)).await;
    let body = form(&page, SAVE, &[("address", "Typed St")]);
    std::fs::write(dir.join("firm-settings.bin"), b"junk").unwrap();
    for path in [PAGE, "/app/admin/onboarding"] {
        let (st, page) = send_on(app.clone(), get(path)).await;
        assert!(st == StatusCode::OK && page.contains("cannot read the firm details") && !page.contains(SAVE), "{path}");
    }
    let (st, page) = send_on(app, post(SAVE, &body, Some(ORIGIN))).await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE);
    assert!(page.contains("could not save the firm details") && page.contains("Typed St"));
    assert_eq!(std::fs::read(dir.join("firm-settings.bin")).unwrap(), b"junk");
    let (st, page) = send_on(routes(state(Arc::new(Stub(true)), None)), post(SAVE, &body, Some(ORIGIN))).await;
    assert!(st == StatusCode::SERVICE_UNAVAILABLE && page.contains("not configured on this server"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn full_record_and_failed_write_give_true_messages() {
    let (store, dir) = store();
    seed(&store, &[]);
    // History fills the record. A long actor whose characters JSON must escape needs fewer saves.
    let actors = ["\"".repeat(128), ADMIN_ID.to_owned()];
    let long = |i: usize| format!("{i} {}", "x".repeat(380));
    let mut was = FirmDetails { name: Some("Law LLP".into()), address: Some("1 Main St\nToronto".into()), lawyers: vec![] };
    let mut i = 1000;
    for actor in actors {
        loop {
            i += 1;
            let next = FirmDetails { address: Some(long(i)), ..was.clone() };
            if store.save_details(&was, next.clone(), None, &actor).is_err() {
                break;
            }
            was = next;
        }
    }
    let (st, page) = save(&admin(&store), &[("address", &long(9999))]).await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE);
    assert!(page.contains("The firm settings record is full. Your change was not saved."));
    assert_eq!(store.read().unwrap().firm_address, was.address);
    std::fs::remove_dir_all(&dir).unwrap();

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let (store, dir) = self::store();
        seed(&store, &[]);
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        // Root ignores folder permissions, so the write cannot be made to fail.
        let enforced = std::fs::write(dir.join("probe"), b"").is_err();
        let (st, page) = save(&admin(&store), &[("address", "2 Main St")]).await;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        if enforced {
            assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE);
            assert!(page.contains("could not save the firm details") && page.contains("2 Main St"));
            assert_eq!(store.read().unwrap().firm_address.as_deref(), Some("1 Main St\nToronto"));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
