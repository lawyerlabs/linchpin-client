//! The Drafts and Filed records pages. All fixtures are synthetic.
use super::{HOST, SESSION, routes, sign_drafts::Dir, sign_relay};
use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use linchpin_app::{
    firm_sign::FirmError,
    router::AppState,
    sign_drafts::DraftStore,
    sign_records::{RecordMeta, RecordStore},
};
use linchpin_auth_client::admission::{AdmissionError, Phase, SignOperation};
use std::{collections::HashMap, sync::Arc};
use tower::ServiceExt;

const USER: &str = "0123456789abcdef0123456789abcdef";
const OTHER: &str = "fedcba9876543210fedcba9876543210";
const RECORD: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f90";
const OTHER_RECORD: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f91";
const ORIGIN: &str = "https://firm.example.ts.net";

struct Site {
    app: AppState,
    auth: Arc<sign_relay::Auth>,
    drafts: Arc<DraftStore>,
    records: Arc<RecordStore>,
    _dir: Dir,
}

fn site() -> Site {
    let dir = Dir::new();
    let (mut app, auth, _) = sign_relay::mount(Err(FirmError::Unknown), &dir);
    let sign = Arc::get_mut(app.sign.as_mut().unwrap()).unwrap();
    let drafts = sign.drafts.clone().unwrap();
    let records = Arc::new(RecordStore::new(drafts.records_dir(), drafts.clone()));
    sign.records = Some(records.clone());
    Site { app, auth, drafts, records, _dir: dir }
}

impl Site {
    fn draft(&self, owner: &str, title: &str) -> String {
        self.drafts.create(owner, owner, b"%PDF-1.4".to_vec(), serde_json::json!({"title": title})).unwrap().id
    }

    fn record(&self, id: &str, owner: &str, title: &str, filed_at: &str) {
        let meta = RecordMeta {
            id: id.into(),
            owner_id: owner.into(),
            sender_id: owner.into(),
            title: title.into(),
            signing_order: "parallel".into(),
            completed_at: None,
            filed_at: filed_at.into(),
            signers: Vec::new(),
            artifact_sha256: HashMap::new(),
        };
        self.records.write_meta(id, &meta).unwrap();
    }

    async fn call(&self, method: &str, path: &str, origin: Option<&str>, form: &str) -> (StatusCode, String) {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, HOST)
            .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
        if let Some(origin) = origin {
            request = request.header(header::ORIGIN, origin);
        }
        let res = routes(self.app.clone()).oneshot(request.body(Body::from(form.to_owned())).unwrap()).await.unwrap();
        let status = res.status();
        if status == StatusCode::OK {
            assert_eq!(res.headers()[header::CACHE_CONTROL], "no-store", "{path}");
        }
        let body = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
        (status, String::from_utf8(body.to_vec()).unwrap())
    }

    async fn get(&self, path: &str) -> (StatusCode, String) {
        self.call("GET", path, None, "").await
    }
}

#[tokio::test]
async fn drafts_show_only_the_persons_own_titles() {
    let site = site();
    let mine = site.draft(USER, "Lease <b>A</b> & Co");
    let blank = site.draft(USER, "   ");
    let theirs = site.draft(OTHER, "Lease <b>A</b> & Co");
    let (status, body) = site.get("/app/sign/drafts").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains(&format!("<a href=\"/app/sign?draft={mine}\">Lease &lt;b&gt;A&lt;/b&gt; &amp; Co</a>")));
    assert!(body.contains(&format!("<a href=\"/app/sign?draft={blank}\">Untitled request</a>")));
    assert!(!body.contains(&theirs), "another person's draft must not be listed");
    assert!(body.contains("Number of drafts: 2."));
    // A status is an icon and words, and a narrow window has the date under the title.
    assert_eq!(body.matches("</svg>Draft</span></td>").count(), 2);
    assert_eq!(body.matches("</a><div class=\"narrow\"><time ").count(), 2);
    assert!(body.contains("<a href=\"/app/sign/drafts\" aria-current=\"page\">Drafts</a>") && body.contains(">Filed records</a>"));
}

#[tokio::test]
async fn filter_and_sort_run_on_the_server_and_need_this_origin() {
    let site = site();
    for title in ["Zebra lease", "alpha LEASE", "Other matter"] {
        site.draft(USER, title);
    }
    let (status, body) = site.call("POST", "/app/sign/drafts", Some(ORIGIN), "q=+Lease+&sort=title").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("2 of 3 drafts match.") && !body.contains("Other matter"));
    assert!(body.find("alpha LEASE").unwrap() < body.find("Zebra lease").unwrap());
    assert!(body.contains("value=\"Lease\"") && body.contains("<option value=\"title\" selected>"));

    let (_, body) = site.call("POST", "/app/sign/drafts", Some(ORIGIN), "q=%22%3E%3Cscript%3E").await;
    assert!(body.contains("0 of 3 drafts match.") && body.contains("value=\"&quot;&gt;&lt;script&gt;\""));

    for origin in [None, Some("https://other.example")] {
        assert_eq!(site.call("POST", "/app/sign/drafts", origin, "q=a").await.0, StatusCode::FORBIDDEN);
        assert_eq!(site.call("POST", "/app/sign/records", origin, "q=a").await.0, StatusCode::FORBIDDEN);
    }
}

#[tokio::test]
async fn a_refused_check_shows_no_titles() {
    for (path, op) in [("/app/sign/drafts", SignOperation::DraftList), ("/app/sign/records", SignOperation::RecordList)] {
        for phase in [Phase::Admission, Phase::Disclosure] {
            let site = site();
            site.draft(USER, "Private lease");
            site.record(RECORD, USER, "Private lease", "2026-12-20T15:05:05Z");
            *site.auth.refusal.lock().unwrap() = Some((op, phase, AdmissionError::Denied));
            let (status, body) = site.get(path).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
            assert!(body.contains("role=\"alert\"") && !body.contains("Private lease"), "{path}");
        }
    }
}

#[tokio::test]
async fn records_list_newest_first_and_delete_after_confirmation() {
    let site = site();
    site.record(RECORD, USER, "Old lease", "2026-12-01T15:05:05Z");
    let newer = "a1b2c3d4e5f60718293a4b5c6d7e8f92";
    site.record(newer, USER, "New lease", "2026-12-20T15:05:05Z");
    site.record(OTHER_RECORD, OTHER, "Old lease", "2026-12-02T15:05:05Z");
    let (status, body) = site.get("/app/sign/records").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.find("New lease").unwrap() < body.find("Old lease").unwrap());
    assert!(body.contains(&format!("href=\"/app/sign/api/records/{RECORD}/signed\" download")) && !body.contains(OTHER_RECORD));

    let path = format!("/app/sign/records/{RECORD}/delete");
    let (status, body) = site.get(&path).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("Delete <strong>Old lease</strong>?") && body.contains(&format!("action=\"{path}\"")));
    assert!(site.records.exists(RECORD), "the question must not delete");

    for origin in [None, Some("https://other.example")] {
        assert_eq!(site.call("POST", &path, origin, "").await.0, StatusCode::FORBIDDEN);
    }
    *site.auth.refusal.lock().unwrap() = Some((SignOperation::RecordDelete, Phase::Effect, AdmissionError::Denied));
    assert_eq!(site.call("POST", &path, Some(ORIGIN), "").await.0, StatusCode::FORBIDDEN);
    assert!(site.records.exists(RECORD), "a refused delete must keep the record");

    assert_eq!(site.call("POST", &path, Some(ORIGIN), "").await.0, StatusCode::SEE_OTHER);
    assert!(!site.records.exists(RECORD) && site.records.exists(newer));
    assert_eq!(site.get(&path).await.0, StatusCode::NOT_FOUND);
    assert_eq!(site.get("/app/sign/records/short/delete").await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn lists_need_a_session_and_a_configured_store() {
    let mut site = site();
    for path in ["/app/sign/drafts", "/app/sign/records"] {
        let request = Request::builder().uri(path).header(header::HOST, HOST).body(Body::empty()).unwrap();
        assert_eq!(routes(site.app.clone()).oneshot(request).await.unwrap().status(), StatusCode::UNAUTHORIZED);
        assert!(site.get(path).await.1.contains("<p class=\"empty\">No "), "{path} names its empty state");
    }
    Arc::get_mut(site.app.sign.as_mut().unwrap()).unwrap().records = None;
    let (status, body) = site.get("/app/sign/records").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(!body.contains("href=\"/app/sign/records\""), "the rail names only pages that exist");
}

#[tokio::test]
async fn search_finds_only_the_persons_own_work_and_pages() {
    let site = site();
    let mine = site.draft(USER, "Smith <lease>");
    let theirs = site.draft(OTHER, "Smith <lease>");
    site.record(RECORD, USER, "SMITH agreement", "2026-12-17T10:00:00Z");
    site.record(OTHER_RECORD, OTHER, "SMITH agreement", "2026-12-17T10:00:00Z");

    let (status, empty) = site.get("/app/search").await;
    assert_eq!(status, StatusCode::OK);
    assert!(empty.contains("<a href=\"/app/search\" aria-current=\"page\">") && empty.contains("the titles of your filed records"));
    assert!(!empty.contains("Smith"), "nothing is listed before a search");
    let (home, search, sign) = (empty.find(">Home</span>").unwrap(), empty.find(">Search</span>").unwrap(), empty.find(">Sign</span>").unwrap());
    assert!(home < search && search < sign, "Search is directly below Home");

    let (status, body) = site.call("POST", "/app/search", Some(ORIGIN), "q=+smith+").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains(&format!("<a href=\"/app/sign?draft={mine}\">Smith &lt;lease&gt;</a>")) && body.contains(RECORD));
    assert!(!body.contains(&theirs) && !body.contains(OTHER_RECORD), "another person's work must not be found");
    assert!(body.contains("Results: 2.") && body.contains("value=\"smith\""));

    // Every word counts, in any order.
    let (_, swapped) = site.call("POST", "/app/search", Some(ORIGIN), "q=agreement+smith").await;
    assert!(swapped.contains(RECORD) && !swapped.contains(&mine) && swapped.contains("Results: 1."));

    let (_, pages) = site.call("POST", "/app/search", Some(ORIGIN), "q=drafts").await;
    assert!(pages.contains("<li><a href=\"/app/sign/drafts\">Sign: Drafts</a></li>") && pages.contains("Results: 1."));
    let (_, nothing) = site.call("POST", "/app/search", Some(ORIGIN), "q=%3Cb%3Ezzz").await;
    assert!(nothing.contains("Nothing matches.") && nothing.contains("value=\"&lt;b&gt;zzz\"") && !nothing.contains("<b>zzz"));
    let (_, blank) = site.call("POST", "/app/search", Some(ORIGIN), "q=++").await;
    assert!(blank.contains("Type the words") && !blank.contains("Smith"));
}

#[tokio::test]
async fn search_needs_this_origin_and_names_a_source_that_fails() {
    let site = site();
    site.draft(USER, "Drafts lease");
    for origin in [None, Some("https://other.example")] {
        assert_eq!(site.call("POST", "/app/search", origin, "q=lease").await.0, StatusCode::FORBIDDEN);
    }
    *site.auth.refusal.lock().unwrap() = Some((SignOperation::DraftList, Phase::Disclosure, AdmissionError::Unavailable));
    site.record(RECORD, USER, "Lease record", "2026-12-17T10:00:00Z");
    let (status, body) = site.call("POST", "/app/search", Some(ORIGIN), "q=lease").await;
    assert_eq!(status, StatusCode::OK);
    assert!(crate::message(&body, "warn", "Sign: Drafts could not be searched. Try again later."));
    assert!(!body.contains("Drafts lease") && body.contains("Lease record"), "the other results stay");
}

#[tokio::test]
async fn search_respects_sign_denials_and_never_queries_share() {
    for (op, phase) in [SignOperation::DraftList, SignOperation::RecordList]
        .into_iter()
        .flat_map(|op| [Phase::Admission, Phase::Disclosure].map(|phase| (op, phase)))
    {
        let mut site = site();
        assert!(site.app.plan.is_none() && site.app.licence.is_none());
        site.draft(USER, "Synthetic confidential draft");
        site.record(RECORD, USER, "Synthetic confidential record", "2026-12-17T10:00:00Z");
        let (share, upstream) = super::share_state(None, Err(linchpin_app::share::ForwardError::Unknown), true);
        site.app.share = share.share;
        *site.auth.refusal.lock().unwrap() = Some((op, phase, AdmissionError::Denied));

        let (status, body) = site.call("POST", "/app/search", Some(ORIGIN), "q=confidential").await;
        assert_eq!(status, StatusCode::OK);
        let (hidden, visible) = match op {
            SignOperation::DraftList => ("Synthetic confidential draft", "Synthetic confidential record"),
            _ => ("Synthetic confidential record", "Synthetic confidential draft"),
        };
        assert!(!body.contains(hidden) && body.contains(visible));
        assert!(body.contains("was not searched. You do not have access to it."));
        assert!(body.contains("It cannot search Share: file names and messages are encrypted."));
        assert!(upstream.calls.lock().unwrap().is_empty(), "Search must not query Share contents");
    }
}
