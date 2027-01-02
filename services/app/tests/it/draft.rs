//! Draft pages (ADR 0026) in front of the real Draft service. No network; synthetic data only.
//!
//! Auth and the plugin service are fakes. Apply starts a child program of the Draft service, so a
//! fixed reply takes its place here. The Draft service has its own tests for Apply, and
//! `scripts/test-draft-browser.py` uses the real program.

use super::plugins::{ADA, encode, hidden, logs};
use super::*;
use axum::body::{Bytes, to_bytes};
use linchpin_app::draft::{DraftExchange, DraftState, EditorFiles};
use linchpin_app::plugins::PluginForward;
use linchpin_app::router::PluginState;
use linchpin_app::share::{ForwardError, Method, Reply, ShareForward, Upstream};
use linchpin_auth_client::admission::{AdmissionError, DraftGrant, DraftOperation, LinkedOwner, OwnedGrant, Phase};
use linchpin_draft_service::access::{Auth, PluginAccess, Plugins};
use linchpin_draft_service::http::Service;
use linchpin_draft_service::{ApplyRunner, Id, Store};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const BO: &str = "22222222222222222222222222222222";
/// The session of Bo in the browser test. Each other test has one session.
const BO_SESSION: &str = "2222222222222222222222222222222222222222222222222222222222222222";
const TITLE: &str = "Synthetic Plaintiff One Inc.";
/// The first of the documents. It is for each type of case.
const KIND: &str = "on-court-affidavit";
const FORM: &str = "application/x-www-form-urlencoded";
const JSON: &str = "application/json";

struct World {
    /// The person who is signed in to the browser.
    person: Result<&'static str, fn() -> AuthError>,
    /// Bo permits Ada to use Bo's documents.
    linked: bool,
    plugin: Option<PluginAccess>,
    /// Calls whose path ends with this get no answer.
    lost: Option<(&'static str, fn() -> ForwardError)>,
    calls: Vec<(String, Value)>,
    /// What Apply reports, if the test has no Apply program.
    disconnected: Value,
    firm_edited: bool,
    firm_conversion: bool,
}

#[derive(Clone)]
struct Fake(Arc<Mutex<World>>);

impl DraftExchange for Fake {
    fn delegate(&self, session: Secret) -> AuthResult<(Secret, String)> {
        let mut person = self.0.lock().unwrap().person.map_err(|error| error())?;
        if session.expose() == BO_SESSION {
            person = BO;
        } else {
            assert_eq!(session.expose(), SESSION);
        }
        Ok((Secret::from_string(person.repeat(2)), person.to_owned()))
    }
}

/// The browser test stops Auth for every page, not only for Draft.
impl Exchange for Fake {
    fn exchange(&self, session: Secret) -> AuthResult<()> {
        self.delegate(session).map(|_| ())
    }
    fn exchange_identity(&self, session: Secret) -> AuthResult<(String, bool)> {
        self.delegate(session).map(|(_, person)| (person, false))
    }
}

impl Auth for Fake {
    fn check(&self, token: &Secret, _: DraftOperation, _: Phase, _: &str, owner: Option<&str>) -> Result<DraftGrant, AdmissionError> {
        let user = token.expose()[..32].to_owned();
        let other = owner.filter(|owner| *owner != user).map(str::to_owned);
        if other.as_deref().is_some_and(|owner| !(self.0.lock().unwrap().linked && user == ADA && owner == BO)) {
            return Err(AdmissionError::Denied);
        }
        Ok(OwnedGrant::new(Instant::now() + Duration::from_secs(20), user, "device".to_owned(), other, owner.map(str::to_owned)))
    }
    fn linked_owners(&self, token: &Secret) -> Result<Vec<LinkedOwner>, AdmissionError> {
        let linked = self.0.lock().unwrap().linked && token.expose().starts_with(ADA);
        Ok(if linked { vec![LinkedOwner { user_id: BO.to_owned(), display_name: "Bo <b>".to_owned() }] } else { vec![] })
    }
}

impl Plugins for Fake {
    fn access(&self, _: &Id) -> Option<PluginAccess> {
        self.0.lock().unwrap().plugin
    }
}

struct Wire {
    world: Arc<Mutex<World>>,
    real_apply: bool,
    service: axum::Router,
}

impl ShareForward for Wire {
    fn forward(&self, request: Upstream) -> Result<Reply, ForwardError> {
        let body = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
        let lost = {
            let mut world = self.world.lock().unwrap();
            world.calls.push((request.path.clone(), body.clone()));
            world.lost.filter(|(end, _)| request.path.ends_with(end)).map(|(_, error)| error())
        };
        let conversion = self.world.lock().unwrap().firm_conversion;
        if conversion {
            let (status, reply) = if request.path.ends_with("/templates/list") {
                let publisher = self.world.lock().unwrap().plugin.is_some_and(|p| p.templates);
                (200, json!({"publisher": publisher, "templates": [], "damaged": 0, "unavailable": 0}))
            } else if request.path.ends_with("/templates/conversions/upload") && body["name"] == "Synthetic" && body.get("confirmed_finds").is_none()
            {
                (
                    422,
                    json!({"error": {"code": "upload_screening", "confirm": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef", "hits": [{"kind": "email", "place": "header", "sentence": "<synthetic>"}]}}),
                )
            } else if request.path.contains("/templates/conversions/") && (body["name"] == "Not readable" || body["text"] == "not readable") {
                (200, json!({"id": "another", "state": "ready"}))
            } else if request.path.ends_with("/templates/conversions/upload") {
                (200, json!({"id": body["id"], "state": "preparing"}))
            } else if request.path.ends_with("/templates/conversions/accept") {
                (200, json!({"id": "11111111111111111111111111111111", "cleanup_pending": true}))
            } else if request.path.ends_with("/templates/conversions/message")
                && body["text"] == "confirm me"
                && body.get("confirmed_finds").is_none()
            {
                (
                    422,
                    json!({"error": {"code": "message_screening", "confirm": "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210", "hits": [{"kind": "email", "place": "correction", "sentence": "synthetic@example.invalid"}]}}),
                )
            } else if request.path.ends_with("/templates/conversions/message") && body["text"] == "confirm me" {
                (200, json!({"id": body["id"], "state": "ready", "revision": 2, "proposed_by": "model", "table": {"groups": [], "left_as_text": []}}))
            } else if request.path.ends_with("/templates/conversions/message") && body["text"] == "screen me" {
                (
                    422,
                    json!({"error": {"code": "message_screening", "hits": [
                        {"kind": "picture", "place": "file", "sentence": ""},
                        {"kind": "tracked_change", "place": "header", "sentence": "<b>synthetic</b>"},
                        {"kind": "comment", "place": "file", "sentence": ""},
                        {"kind": "email", "place": "correction", "sentence": "synthetic@example.invalid"}
                    ]}}),
                )
            } else if request.path.ends_with("/templates/conversions/message") {
                (409, json!({"error": {"code": "revision_conflict", "message": "Read the latest fields."}}))
            } else if request.path.ends_with("/templates/conversions/read") {
                let state = if body["id"].as_str().is_some_and(|id| id.ends_with('2')) { "accepted" } else { "ready" };
                let groups = if state == "ready" {
                    json!([{"label":"People","fields":[{"label":"<Name>","type":"text","found":[{"text":"<value>","where":"title"}]}]}])
                } else {
                    json!([])
                };
                (
                    200,
                    json!({"id": body["id"], "state": state, "revision": 2, "proposed_by": "model", "table": {"groups": groups, "left_as_text": []}}),
                )
            } else if request.path.ends_with("/templates/publish") {
                (409, json!({"error": {"code": "conflict"}}))
            } else if request.path.ends_with("/templates/read") {
                let manifest: Value =
                    serde_json::from_str(include_str!("../../../../linchpin/contracts/draft/fixtures/firm-template/template.json")).unwrap();
                (200, json!({"name": "Synthetic", "published_at": null, "groups": manifest["groups"], "sections": [], "docx": ""}))
            } else {
                (0, Value::Null)
            };
            if status != 0 {
                return lost.map_or(Ok(Reply { status, body: reply.to_string().into_bytes() }), Err);
            }
        }
        if self.world.lock().unwrap().firm_edited {
            let (status, reply) = if request.path.ends_with("/documents/read") {
                let manifest: Value =
                    serde_json::from_str(include_str!("../../../../linchpin/contracts/draft/fixtures/firm-template/template.json")).unwrap();
                let id = body["id"].as_str().unwrap();
                (200, json!({"document": {"template": format!("firm-{id}")}, "firm_template": {"id": id, "groups": manifest["groups"]}}))
            } else if request.path.ends_with("/templates/read") {
                let manifest: Value =
                    serde_json::from_str(include_str!("../../../../linchpin/contracts/draft/fixtures/firm-template/template.json")).unwrap();
                (200, json!({"name": "Synthetic", "published_at": "now", "groups": manifest["groups"], "sections": [], "docx": ""}))
            } else if request.path.ends_with("/documents/apply") && body["replace_edited"] == false {
                (422, json!({"error": {"code": "refused", "reason": "edited_fields", "at": "client_name"}}))
            } else if request.path.ends_with("/documents/apply") {
                (200, json!({"revision": 2, "disconnected": []}))
            } else {
                (0, Value::Null)
            };
            if status != 0 {
                return Ok(Reply { status, body: reply.to_string().into_bytes() });
            }
        }
        if let Some(error @ ForwardError::NotSent) = lost {
            return Err(error);
        }
        if !self.real_apply && request.path.ends_with("/documents/apply") {
            let body = json!({"revision": 2, "disconnected": self.world.lock().unwrap().disconnected}).to_string().into_bytes();
            return lost.map_or(Ok(Reply { status: 200, body }), Err);
        }
        let upstream = Request::post(&request.path)
            .header(header::CONTENT_TYPE, request.content_type)
            .header(header::AUTHORIZATION, format!("Bearer {}", request.bearer))
            .body(Body::from(request.body))
            .unwrap();
        let reply = tokio::runtime::Handle::current().block_on(async {
            let reply = self.service.clone().oneshot(upstream).await.unwrap();
            let status = reply.status().as_u16();
            Reply { status, body: to_bytes(reply.into_body(), usize::MAX).await.unwrap().to_vec() }
        });
        // The request arrived, and its answer did not.
        lost.map_or(Ok(reply), Err)
    }
}

pub(super) struct Desk {
    world: Arc<Mutex<World>>,
    pub(super) draft: Arc<DraftState>,
    plugins: Option<Arc<PluginState>>,
    _dir: tempfile::TempDir,
}

struct Page {
    status: StatusCode,
    headers: axum::http::HeaderMap,
    body: Bytes,
}

impl Page {
    fn text(&self) -> &str {
        std::str::from_utf8(&self.body).unwrap()
    }
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
    fn header(&self, name: &str) -> &str {
        self.headers.get(name).map_or("", |v| v.to_str().unwrap())
    }
    #[track_caller]
    fn says(&self, status: u16, words: &str) {
        assert_eq!(self.status.as_u16(), status, "{}", self.text());
        assert!(self.text().contains(words), "no {words:?} in {}", self.text());
    }
}

const ACTIVE: Option<PluginAccess> = Some(PluginAccess { access: true, licence_active: true, templates: false });
const EXPIRED: Option<PluginAccess> = Some(PluginAccess { access: true, licence_active: false, templates: false });
const NO_ACCESS: Option<PluginAccess> = Some(PluginAccess { access: false, licence_active: true, templates: false });

#[tokio::test]
async fn firm_apply_requires_explicit_confirmation_to_replace_edited_fields() {
    let desk = Desk::new(true);
    let page = desk.blank(ADA, KIND).await;
    let person = data(&page, "person");
    desk.world().firm_edited = true;
    let id = "11111111111111111111111111111111";
    let body = form(&[("id", id), ("revision", "1"), ("template", &format!("firm-{id}"))]);
    let refused = desk.api("apply", person, FORM, body.clone()).await;
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(refused.json()["error"], "edited_fields");
    assert!(refused.json()["message"].as_str().unwrap().contains("Client name"));
    assert_eq!(desk.calls("documents/apply").len(), 1);
    let accepted = desk.api("apply", person, FORM, format!("{body}&replace_edited=yes")).await;
    assert_eq!(accepted.status, StatusCode::OK);
    assert_eq!(desk.calls("documents/apply")[1]["replace_edited"], true);
    assert_eq!(desk.api("apply", person, FORM, format!("{body}&replace_edited=no")).await.status, StatusCode::BAD_REQUEST);
    assert!(desk.calls("templates/read").is_empty(), "the document supplies its own template fields even after removal");
}

#[tokio::test]
async fn conversion_screening_is_text_and_cleanup_retry_keeps_the_choice() {
    let desk = Desk::new(true);
    desk.world().firm_conversion = true;
    desk.get("/app/draft/templates/new").await.says(403, "Only a person who publishes");
    assert!(desk.calls("conversions/upload").is_empty());
    desk.world().plugin = Some(PluginAccess { access: true, licence_active: true, templates: true });
    let page = desk.get("/app/draft/templates/new").await;
    let id = hidden(page.text(), "id");
    let upload = format!(
        "--test\r\nContent-Disposition: form-data; name=\"id\"\r\n\r\n{id}\r\n--test\r\nContent-Disposition: form-data; name=\"name\"\r\n\r\nSynthetic\r\n--test\r\nContent-Disposition: form-data; name=\"confirmed\"\r\n\r\nyes\r\n--test\r\nContent-Disposition: form-data; name=\"docx\"; filename=\"sample.docx\"\r\n\r\nsynthetic\r\n--test--\r\n"
    );
    let headers = [SIGNED_IN[0], SIGNED_IN[1], ("origin", ORIGIN), ("content-type", "multipart/form-data; boundary=test")];
    let stopped = desk.ask("POST", "/app/draft/templates/conversion/upload", upload, &headers).await;
    stopped.says(422, "&lt;synthetic&gt;");
    assert!(stopped.text().contains("<li>Email address \u{2014} header: &lt;synthetic&gt;</li>"), "{}", stopped.text());
    assert!(!stopped.text().contains("<synthetic>"));
    assert_eq!(hidden(stopped.text(), "id"), id);
    desk.world().lost = Some(("conversions/upload", || ForwardError::Unknown));
    let upload = format!(
        "--test\r\nContent-Disposition: form-data; name=\"id\"\r\n\r\n{id}\r\n--test\r\nContent-Disposition: form-data; name=\"name\"\r\n\r\nRetry\r\n--test\r\nContent-Disposition: form-data; name=\"confirmed\"\r\n\r\nyes\r\n--test\r\nContent-Disposition: form-data; name=\"docx\"; filename=\"sample.docx\"\r\n\r\nsynthetic\r\n--test--\r\n"
    );
    let unknown = desk.ask("POST", "/app/draft/templates/conversion/upload", upload, &headers).await;
    unknown.says(502, "The result is not known");
    assert_eq!(hidden(unknown.text(), "id"), id);
    desk.world().lost = Some(("conversions/accept", || ForwardError::Unknown));
    let unknown = desk.post("/app/draft/templates/conversion/accept", &[("id", &id), ("revision", "2"), ("keep_blanks_as_text", "yes")]).await;
    unknown.says(502, "retry this same acceptance");
    assert_eq!(hidden(unknown.text(), "id"), id);
    assert_eq!(hidden(unknown.text(), "revision"), "2");
    assert_eq!(hidden(unknown.text(), "keep_blanks_as_text"), "yes");
    desk.world().lost = None;
    let accepted = desk.post("/app/draft/templates/conversion/accept", &[("id", &id), ("revision", "2"), ("keep_blanks_as_text", "yes")]).await;
    accepted.says(200, "removal from the preparation service is not confirmed");
    assert_eq!(hidden(accepted.text(), "id"), id);
    assert_eq!(hidden(accepted.text(), "revision"), "2");
    assert_eq!(hidden(accepted.text(), "keep_blanks_as_text"), "yes");
}

#[tokio::test]
async fn conversion_message_screening_shows_kinds_and_places() {
    let desk = Desk::new(true);
    desk.world().firm_conversion = true;
    desk.world().plugin = Some(PluginAccess { access: true, licence_active: true, templates: true });
    let page = desk.get("/app/draft/templates/new").await;
    let id = hidden(page.text(), "id");
    let stopped = desk.post("/app/draft/templates/conversion/message", &[("id", &id), ("revision", "1"), ("text", "screen me")]).await;
    stopped.says(422, "<h2>Your correction was not sent</h2>");
    assert!(stopped.text().contains("<li>Picture \u{2014} file</li>"), "{}", stopped.text());
    assert!(stopped.text().contains("<li>Tracked change \u{2014} header: &lt;b&gt;synthetic&lt;/b&gt;</li>"), "{}", stopped.text());
    assert!(stopped.text().contains("<li>Comment \u{2014} file</li>"), "{}", stopped.text());
    assert!(stopped.text().contains("<li>Email address \u{2014} correction: synthetic@example.invalid</li>"), "{}", stopped.text());
    assert!(!stopped.text().contains("<b>synthetic</b>"), "{}", stopped.text());
}

#[tokio::test]
async fn template_conflicts_keep_the_correction_and_offer_current_publish_choices() {
    let desk = Desk::new(true);
    desk.world().firm_conversion = true;
    desk.world().plugin = Some(PluginAccess { access: true, licence_active: true, templates: true });
    let id = "11111111111111111111111111111111";
    let previous = "22222222222222222222222222222222";
    let stale = desk.post("/app/draft/templates/publish", &[("id", id), ("replaces", previous)]).await;
    stale.says(409, "selected previous version changed");
    assert!(stale.text().contains("Publish as") && !stale.text().contains("already published"));
    assert_eq!(desk.calls("templates/publish")[0]["replaces"], previous);

    let conversion = "11111111-1111-1111-1111-111111111111";
    let text = "\nMove <synthetic>\nto Client";
    let conflict = desk.post("/app/draft/templates/conversion/message", &[("id", conversion), ("revision", "1"), ("text", text)]).await;
    conflict.says(409, "Read current fields");
    assert!(!conflict.text().contains("<synthetic>"));
    assert!(conflict.text().contains("&#10;"));
    let current = desk.post("/app/draft/templates/conversion/read", &[("id", conversion), ("text", text)]).await;
    current.says(200, "Move &lt;synthetic&gt;\nto Client");
    current.says(200, r#"<th scope="row">&lt;Name&gt;"#);
    current.says(200, r#"<td>People</td><td><div class="document-text">&lt;value&gt; (title)</div></td>"#);
    assert_eq!(hidden(current.text(), "revision"), "2");
    assert_eq!(desk.calls("conversions/message").len(), 1, "reading does not resend the correction");
    let accepted = desk.post("/app/draft/templates/conversion/read", &[("id", "11111111-1111-1111-1111-111111111112"), ("text", text)]).await;
    accepted.says(200, "This correction was not sent");
    accepted.says(200, "No fields found.");
    assert!(!accepted.text().contains(r#"class="data-scroll""#));
    accepted.says(200, "Move &lt;synthetic&gt;\nto Client");
}

/// A small editor bundle.
fn bundle(dir: &std::path::Path) -> EditorFiles {
    std::fs::create_dir_all(dir).unwrap();
    let files: Vec<Value> = ["editor-1.js.br", "editor-1_bg.wasm.br"]
        .iter()
        .map(|name| {
            std::fs::write(dir.join(name), name).unwrap();
            let sha256: String = Sha256::digest(name).iter().map(|b| format!("{b:02x}")).collect();
            json!({"path": name, "bytes": name.len(), "sha256": sha256})
        })
        .collect();
    let list = json!({"format": "linchpin-editor/v1", "commit": "c", "js": "editor-1.js", "wasm": "editor-1_bg.wasm", "files": files});
    std::fs::write(dir.join("assets.json"), list.to_string()).unwrap();
    EditorFiles::load(dir).unwrap()
}

impl Desk {
    pub(super) fn set_chat_link(&self, allowed: bool) {
        self.world().linked = allowed;
    }
    pub(super) async fn chat_context_sample(&self) -> String {
        let case = self.new_case(BO).await;
        self.service(
            BO,
            "documents/create",
            json!({
                "owner": BO, "proceeding": case, "template": KIND,
                "details": {"deponent_name": "Synthetic Deponent", "deponent_place": "City of Toronto"}, "kept": []
            }),
        )
        .await["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }
    pub(super) async fn sample(&self) -> String {
        data(&self.blank(ADA, KIND).await, "id").to_owned()
    }

    pub(super) fn new(editor: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let editor = editor.then(|| bundle(&dir.path().join("editor")));
        Self::start(dir, editor, None, vec![], None)
    }
    /// `program` is the Draft service program that does Apply. Without it, an export gives the saved file.
    fn start(
        dir: tempfile::TempDir,
        editor: Option<EditorFiles>,
        program: Option<std::path::PathBuf>,
        keys: Vec<linchpin_draft_contract::firm::TrustedKey>,
        hosted: Option<linchpin_draft_service::assistant::Client>,
    ) -> Self {
        logs();
        let world = Arc::new(Mutex::new(World {
            person: Ok(ADA),
            linked: false,
            plugin: ACTIVE,
            lost: None,
            calls: vec![],
            disconnected: json!([]),
            firm_edited: false,
            firm_conversion: false,
        }));
        let fake = Fake(world.clone());
        let store = Store::open(&dir.path().join("state")).unwrap();
        let real_apply = program.is_some();
        let program = program.unwrap_or(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/it/draft-child.sh").into());
        let apply = ApplyRunner::new(program, Duration::from_secs(60), Duration::from_secs(1));
        let mut service =
            Service::new(store, fake.clone(), fake.clone(), "lps_00000000000000000000000000000001".to_owned(), apply).with_template_keys(keys);
        if let Some(hosted) = hosted {
            service = service.with_template_assistant(hosted);
        }
        let wire = Wire { world: world.clone(), real_apply, service: linchpin_draft_service::http::routes(Arc::new(service)) };
        let draft = Arc::new(DraftState::new(Arc::new(fake), Arc::new(wire), editor).unwrap());
        Self { world, draft, plugins: None, _dir: dir }
    }
    fn world(&self) -> std::sync::MutexGuard<'_, World> {
        self.world.lock().unwrap()
    }
    fn calls(&self, end: &str) -> Vec<Value> {
        self.world().calls.iter().filter(|(path, _)| path.ends_with(end)).map(|(_, body)| body.clone()).collect()
    }
    async fn ask(&self, method: &str, uri: &str, body: String, headers: &[(&str, &str)]) -> Page {
        ask(AppState { draft: Some(self.draft.clone()), plugins: self.plugins.clone(), ..make_staff_state() }, method, uri, body, headers).await
    }
    async fn get(&self, uri: &str) -> Page {
        self.ask("GET", uri, String::new(), &SIGNED_IN).await
    }
    async fn post(&self, uri: &str, fields: &[(&str, &str)]) -> Page {
        self.post_form(uri, form(fields)).await
    }
    async fn post_form(&self, uri: &str, body: String) -> Page {
        self.ask("POST", uri, body, &[SIGNED_IN[0], SIGNED_IN[1], ("origin", ORIGIN), ("content-type", FORM)]).await
    }
    async fn api(&self, call: &str, person: &str, kind: &str, body: String) -> Page {
        let headers = [SIGNED_IN[0], SIGNED_IN[1], ("origin", ORIGIN), ("content-type", kind), ("x-linchpin-person", person)];
        self.ask("POST", &format!("/app/draft/api/{call}"), body, &headers).await
    }
    /// The page that offers the documents, and its token.
    async fn choices(&self, owner: &str, case: Option<&str>) -> (Page, String) {
        let fields = [("owner", owner), ("proceeding", case.unwrap_or_default())];
        let page = self.post("/app/draft/new", &fields[..if case.is_some() { 2 } else { 1 }]).await;
        page.says(200, "<h1>New document</h1>");
        let once = hidden(page.text(), "once");
        (page, once)
    }
    /// The body of a click on one document of that page.
    async fn create_form(&self, owner: &str, case: Option<&str>, kind: &str) -> String {
        let (_, once) = self.choices(owner, case).await;
        let mut fields = vec![("owner", owner), ("once", &once), ("template", kind)];
        fields.extend(case.map(|case| ("proceeding", case)));
        form(&fields)
    }
    /// Creates a document without a case, and gives its editor page.
    async fn blank(&self, owner: &str, kind: &str) -> Page {
        let page = self.post_form("/app/draft/new", self.create_form(owner, None, kind).await).await;
        page.says(200, "id=\"draft-editor\"");
        page
    }
    /// The controls that the editor page of a document sends, without the fields of the case.
    fn panels(&self, page: &Page, more: &[(&str, &str)]) -> String {
        let text = page.text();
        let mut fields: Vec<(&str, String)> = vec![("id", data(page, "id").to_owned()), ("revision", data(page, "revision").to_owned())];
        for name in ["owner", "template", "template_version", "linked", "own"] {
            fields.push((name, hidden(text, name).replace("&quot;", "\"").replace("&#39;", "'").replace("&lt;", "<").replace("&amp;", "&")));
        }
        let more = more.iter().map(|(name, value)| (*name, (*value).to_owned()));
        let fields: Vec<_> = fields.into_iter().chain(more).collect();
        form(&fields.iter().map(|(name, value)| (*name, value.as_str())).collect::<Vec<_>>())
    }
    /// Saves a new case from the Case tab of this document.
    async fn save_new_case(&self, page: &Page) -> Page {
        let once = hidden(page.text(), "once");
        let body = self.panels(page, &[("do", "refresh"), ("case_id", ""), ("case_revision", ""), ("once", &once)]) + "&" + &fixture_form();
        self.api("save_case", data(page, "person"), FORM, body).await
    }
    async fn open(&self, id: &str) -> Page {
        let page = self.post("/app/draft/open", &[("id", id)]).await;
        page.says(200, "id=\"draft-editor\"");
        page
    }
    /// Saves a case with the values of the contract fixture, and gives its ID.
    async fn new_case(&self, owner: &str) -> String {
        let values: Value = serde_json::from_str(include_str!("../../../../linchpin/contracts/draft/fixtures/proceeding.json")).unwrap();
        self.service(owner, "proceedings/create", json!({"owner": owner, "values": values})).await["id"].as_str().unwrap().to_owned()
    }
    /// A call to the Draft service that does not come from a page.
    async fn service(&self, person: &str, path: &str, body: Value) -> Value {
        let request = Upstream {
            method: Method::Post,
            path: format!("/staff/v1/{path}"),
            content_type: JSON,
            bearer: person.repeat(2),
            headers: vec![],
            body: body.to_string().into(),
        };
        let forward = self.draft.forward.clone();
        let reply = tokio::task::spawn_blocking(move || forward.forward(request)).await.unwrap().unwrap();
        assert!(reply.status < 300, "{path}: {}", String::from_utf8_lossy(&reply.body));
        self.world().calls.pop();
        serde_json::from_slice(&reply.body).unwrap()
    }
    /// Creates a document in a new case, and gives its editor page.
    async fn document(&self, owner: &str) -> Page {
        let case = self.new_case(owner).await;
        let page = self.post_form("/app/draft/new", self.create_form(owner, Some(&case), KIND).await).await;
        page.says(200, "id=\"draft-editor\"");
        page.says(200, "class=\"strip-item-tools\"");
        page
    }
}

const COOKIE: &str = "__Host-auth-session=0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const SIGNED_IN: [(&str, &str); 2] = [("host", HOST), ("cookie", COOKIE)];
const ORIGIN: &str = "https://firm.example.ts.net";

async fn ask(state: AppState, method: &str, uri: &str, body: String, headers: &[(&str, &str)]) -> Page {
    let mut request = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = routes(state).oneshot(request.body(Body::from(body)).unwrap()).await.unwrap();
    let (status, headers) = (response.status(), response.headers().clone());
    Page { status, headers, body: to_bytes(response.into_body(), usize::MAX).await.unwrap() }
}

fn form(fields: &[(&str, &str)]) -> String {
    fields.iter().map(|(name, value)| format!("{name}={}", encode(value))).collect::<Vec<_>>().join("&")
}

fn after<'a>(text: &'a str, mark: &str) -> &'a str {
    &text[text.find(mark).unwrap_or_else(|| panic!("no {mark:?} in {text}")) + mark.len()..]
}

/// The value of an attribute of the editor.
fn data<'a>(page: &'a Page, name: &str) -> &'a str {
    after(page.text(), &format!(" data-{name}=\"")).split('"').next().unwrap()
}

/// The proceeding fixture of the contract, as the form sends it.
fn fixture_form() -> String {
    fn put(name: &str, value: &Value, out: &mut Vec<String>) {
        match value {
            Value::String(text) => out.push(format!("{name}={}", encode(text))),
            Value::Array(rows) => rows.iter().enumerate().for_each(|(i, row)| put(&format!("{name}.{i}"), row, out)),
            Value::Object(party) if party.contains_key("side") => {
                let side = party["side"].as_str().unwrap();
                let text = party.get("name").map_or(side.to_owned(), |name| format!("{side}:{}", name.as_str().unwrap()));
                out.push(format!("{name}={}", encode(&text)));
            }
            Value::Object(cells) => cells.iter().for_each(|(key, cell)| put(&format!("{name}.{key}"), cell, out)),
            _ => panic!("{name}"),
        }
    }
    let values: Value = serde_json::from_str(include_str!("../../../../linchpin/contracts/draft/fixtures/proceeding.json")).unwrap();
    let mut out = vec![];
    values.as_object().unwrap().iter().for_each(|(key, value)| put(&format!("p.{key}"), value, &mut out));
    out.join("&")
}

/// Every address that takes a form, with a body that it accepts.
fn forms(id: &str) -> Vec<(&'static str, String)> {
    vec![
        ("/app/draft", form(&[("owner", ADA)])),
        ("/app/draft/new", form(&[("owner", ADA), ("proceeding", id)])),
        ("/app/draft/open", form(&[("id", id)])),
        ("/app/draft/version", form(&[("id", id), ("version", "1")])),
        ("/app/draft/download", form(&[("id", id), ("revision", "1"), ("name", "x")])),
        ("/app/draft/delete", form(&[("kind", "document"), ("id", id)])),
        ("/app/draft/delete/confirm", form(&[("kind", "document"), ("id", id), ("owner", ADA), ("confirm", "x")])),
        ("/app/draft/recover", form(&[("kind", "document"), ("id", id), ("owner", ADA)])),
    ]
}

#[tokio::test]
async fn each_page_needs_the_host_a_session_the_origin_and_draft_access() {
    let desk = Desk::new(true);
    let id = data(&desk.document(ADA).await, "id").to_owned();
    desk.world().calls.clear();
    let state = || AppState { draft: Some(desk.draft.clone()), ..make_staff_state() };
    for (uri, body) in forms(&id) {
        let ask = |headers: Vec<(&'static str, &'static str)>| ask(state(), "POST", uri, body.clone(), headers.leak());
        let (host, cookie, origin, kind) = (("host", HOST), ("cookie", COOKIE), ("origin", ORIGIN), ("content-type", FORM));
        assert_eq!(ask(vec![("host", "other.example"), cookie, origin, kind]).await.status, StatusCode::MISDIRECTED_REQUEST, "{uri}");
        assert_eq!(ask(vec![host, origin, kind]).await.status, StatusCode::UNAUTHORIZED, "{uri}");
        assert_eq!(ask(vec![host, cookie, kind]).await.status, StatusCode::FORBIDDEN, "{uri}");
        assert_eq!(ask(vec![host, cookie, ("origin", "https://evil.example"), kind]).await.status, StatusCode::FORBIDDEN, "{uri}");
    }
    assert!(desk.world().calls.is_empty(), "nothing reached the Draft service");

    let all: Vec<_> = forms(&id).into_iter().chain([("", String::new())]).collect();
    let cases: [(Result<&str, fn() -> AuthError>, Option<PluginAccess>, u16); 5] = [
        (Err(|| AuthError::Rejected), ACTIVE, 401),
        (Err(|| AuthError::Denied), ACTIVE, 403),
        (Err(|| AuthError::Unavailable), ACTIVE, 503),
        (Ok(ADA), NO_ACCESS, 403),
        (Ok(ADA), None, 503),
    ];
    for (person, plugin, status) in cases {
        for (uri, body) in &all {
            desk.world().person = person;
            desk.world().plugin = plugin;
            let page = if uri.is_empty() { desk.get("/app/draft").await } else { desk.post_form(uri, body.clone()).await };
            assert_eq!(page.status.as_u16(), status, "{uri}");
            assert!(!page.text().contains("Synthetic"), "{uri}");
        }
    }
    // Only the access question was asked.
    assert!(desk.world().calls.iter().all(|(path, _)| path.ends_with("/owners")));

    let off = ask(make_staff_state(), "GET", "/app/draft", String::new(), &SIGNED_IN).await;
    assert_eq!(off.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn another_person_gets_nothing_of_a_document() {
    let desk = Desk::new(true);
    let page = desk.document(ADA).await;
    let (id, tag) = (data(&page, "id").to_owned(), data(&page, "person").to_owned());
    desk.world().person = Ok(BO);
    for (uri, body) in forms(&id) {
        let seen = desk.post_form(uri, body).await;
        assert!(!seen.status.is_success() && !seen.text().contains("Synthetic"), "{uri} {}", seen.status);
    }
    let list = desk.get("/app/draft").await;
    list.says(200, "There are no documents.");
    assert!(!list.text().contains(&id));
    // A tab that Ada left open does nothing for Bo.
    let before = desk.world().calls.len();
    let seen = desk.api("open", &tag, JSON, json!({"id": id, "version": null, "read_only": false}).to_string()).await;
    seen.says(403, "other_person");
    assert_eq!(desk.world().calls.len(), before);
}

#[tokio::test]
async fn a_draft_link_opens_the_documents_of_that_owner_only() {
    let desk = Desk::new(true);
    desk.world().person = Ok(BO);
    let id = data(&desk.document(BO).await, "id").to_owned();
    desk.world().person = Ok(ADA);
    desk.post("/app/draft", &[("owner", BO)]).await.says(400, "Draft did not accept the request.");
    desk.world().linked = true;
    let list = desk.post("/app/draft", &[("owner", BO)]).await;
    list.says(200, TITLE);
    assert!(list.text().contains("Bo &lt;b&gt;") && !list.text().contains("Bo <b>"));
    desk.post("/app/draft/open", &[("id", &id)]).await.says(200, "id=\"draft-editor\"");
    assert!(!desk.get("/app/draft").await.text().contains(&id), "Ada's own list stays separate");
}

/// The editor loads as its own page. Time works there, and Record does not, because a new page ends a recording.
#[tokio::test(flavor = "multi_thread")]
async fn the_editor_has_the_place_and_the_tool_of_time() {
    use linchpin_app::app_service::{AppService, TIME};
    let desk = Desk::new(true);
    let id = data(&desk.document(ADA).await, "id").to_owned();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, axum::Router::new().fallback(|| async { "Timesheet" })).await.unwrap() });
    let time = Some(Arc::new(AppService::new(&TIME, Arc::new(Fake(desk.world.clone())), &origin)));
    let state = AppState { draft: Some(desk.draft.clone()), time, ..make_staff_state() };
    let headers = [SIGNED_IN[0], SIGNED_IN[1], ("origin", ORIGIN), ("content-type", FORM)];
    let page = ask(state, "POST", "/app/draft/open", form(&[("id", &id)]), &headers).await;
    page.says(200, "id=\"draft-editor\"");
    for part in ["href=\"/app/time\"", "aria-controls=\"tool-time\"", "data-tool-source=\"/app/time/tool\""] {
        page.says(200, part);
    }
    assert!(!page.text().contains("tool-record"));
}

#[tokio::test]
async fn the_menu_shows_draft_only_to_people_who_can_use_it() {
    let link = "href=\"/app/draft\"";
    let desk = Desk::new(true);
    assert_eq!(desk.get("/app/").await.text().matches(link).count(), 2, "the menu and the home task");
    // The answer is kept for a short time, so a page does not ask again.
    let asked = desk.calls("/owners").len();
    desk.get("/app/profile").await.says(200, link);
    assert_eq!(desk.calls("/owners").len(), asked);
    // The ID of a plugin has a dot, and its page still has the whole menu.
    assert!(desk.get("/app/plugins/firm.demo").await.text().contains(link));
    // A Draft page asks again and corrects the menu.
    desk.world().plugin = NO_ACCESS;
    assert_eq!(desk.get("/app/draft").await.status, StatusCode::FORBIDDEN);
    assert!(!desk.get("/app/").await.text().contains(link));

    for lost in [|| ForwardError::NotSent, || ForwardError::Unknown] as [fn() -> ForwardError; 2] {
        let desk = Desk::new(true);
        desk.world().lost = Some(("", lost));
        let home = desk.get("/app/").await;
        assert_eq!(home.status, StatusCode::OK, "Draft must not stop another page");
        assert!(!home.text().contains(link));
    }
}

#[tokio::test]
async fn one_click_makes_a_document_with_or_without_a_case() {
    let desk = Desk::new(true);
    let (page, _) = desk.choices(ADA, None).await;
    let text = page.text();
    let (starts, others) = text.split_once("In a case").unwrap();
    assert!(starts.contains("Start or answer a case") && starts.contains("Statement of Claim") && others.contains("Affidavit"), "{text}");
    assert!(desk.calls("documents/create").is_empty(), "the choice alone makes nothing");

    let page = desk.blank(ADA, "on-court-statement-of-claim").await;
    page.says(200, "No case yet");
    page.says(200, "You can write now and add the case later.");
    let sent = &desk.calls("documents/create")[0];
    assert!(sent["proceeding"].is_null() && !sent["kept"].as_array().unwrap().is_empty(), "{sent}");
    desk.get("/app/draft").await.says(200, "to finish");

    // A case limits the documents to those of its type.
    let case = desk.new_case(ADA).await;
    let (page, once) = desk.choices(ADA, Some(&case)).await;
    assert!(page.text().contains(TITLE) && page.text().contains("Statement of Claim") && !page.text().contains("Notice of Application"));
    let wrong = [("owner", ADA), ("proceeding", case.as_str()), ("once", once.as_str()), ("template", "on-court-notice-of-application")];
    assert_eq!(desk.post("/app/draft/new", &wrong).await.status, StatusCode::BAD_REQUEST);
    let page = desk.post_form("/app/draft/new", desk.create_form(ADA, Some(&case), KIND).await).await;
    page.says(200, TITLE);
    assert_eq!(hidden(page.text(), "linked"), "yes");
}

#[tokio::test]
async fn a_repeated_form_creates_one_document_and_the_way_out_works() {
    let desk = Desk::new(true);
    let body = desk.create_form(ADA, None, KIND).await;
    let page = desk.post_form("/app/draft/new", body.clone()).await;
    let id = data(&page, "id").to_owned();
    let again = desk.post_form("/app/draft/new", body.clone()).await;
    assert_eq!((again.status, data(&again, "id")), (StatusCode::OK, id.as_str()), "a reload opens the same document");
    assert_eq!(desk.calls("documents/create").len(), 1);
    // A person goes back to the choices and takes another document.
    let other = desk.post_form("/app/draft/new", body.replace(&encode(KIND), &encode("on-court-factum"))).await;
    other.says(200, "id=\"draft-editor\"");
    assert_ne!(data(&other, "id"), id);

    let ask = desk.post("/app/draft/delete", &[("kind", "document"), ("id", &id)]).await;
    ask.says(200, "You can recover it for 30 days.");
    assert!(desk.calls("documents/delete").is_empty(), "the first page changes nothing");
    let confirm = hidden(ask.text(), "confirm");
    let item = [("kind", "document"), ("id", id.as_str()), ("owner", ADA)];
    let sure = [&item[..], &[("confirm", confirm.as_str())]].concat();
    desk.post("/app/draft/delete/confirm", &sure).await.says(200, "Deleted items");
    desk.post_form("/app/draft/new", body).await.says(200, "This was already saved.");
    desk.post("/app/draft/delete/confirm", &sure).await.says(409, "Nothing was changed by this request.");
    assert_eq!(desk.calls("documents/delete").len(), 1);
    let back = desk.post("/app/draft/recover", &item).await;
    back.says(200, "The item is recovered.");
    assert!(!back.text().contains("Deleted items</summary>"));
}

#[tokio::test]
async fn the_list_has_a_group_for_each_case_and_for_documents_without_one() {
    let desk = Desk::new(true);
    desk.get("/app/draft").await.says(200, "There are no documents.");
    let page = desk.document(ADA).await;
    let case = hidden(page.text(), "case_id");
    desk.blank(ADA, "on-court-factum").await;
    let list = desk.get("/app/draft").await;
    let (first, rest) = list.text().split_once("No case yet").unwrap();
    assert!(first.contains(TITLE) && first.contains("Affidavit") && !first.contains("Factum") && rest.contains("Factum"), "{}", list.text());
    assert!(first.contains("1 document") && !list.text().contains("Complete"), "the list says nothing about the text");
    let plain = desk.post("/app/draft", &[("owner", ADA), ("group", "nothing")]).await;
    assert!(!plain.text().contains("No case yet") && plain.text().contains("Affidavit") && plain.text().contains("Factum"));

    // A deleted case leaves its documents, and a recovered case has them again.
    let item = [("kind", "proceeding"), ("id", case.as_str()), ("owner", ADA)];
    let ask = desk.post("/app/draft/delete", &item[..2]).await;
    ask.says(200, "The documents of the case stay");
    let confirm = hidden(ask.text(), "confirm");
    let list = desk.post("/app/draft/delete/confirm", &[&item[..], &[("confirm", &confirm)]].concat()).await;
    assert!(after(list.text(), "No case yet").contains("Affidavit"));
    let list = desk.post("/app/draft/recover", &item).await;
    assert!(!after(list.text(), "No case yet").contains("Affidavit"));
}

#[tokio::test]
async fn the_case_tab_makes_changes_and_chooses_a_case() {
    let desk = Desk::new(true);
    let page = desk.blank(ADA, KIND).await;
    let tag = data(&page, "person").to_owned();
    let api = async |call: &str, body: String| desk.api(call, &tag, FORM, body).await;
    // There is no case to choose, so the tab starts with a new one.
    page.says(200, "<h3>New case</h3>");
    let once = hidden(page.text(), "once");
    let new = [("case_id", ""), ("case_revision", ""), ("once", once.as_str()), ("do", "refresh")];
    let fields = |more: &[(&str, &str)], case: &str| desk.panels(&page, more) + "&" + case;

    // A wrong value: nothing is saved, and the group with the value is open.
    let long = format!("{}&p.first_parties.2={}", fixture_form(), "x".repeat(5000));
    let wrong = api("save_case", fields(&new, &long)).await;
    assert_eq!((wrong.status, wrong.json()["error"].clone()), (StatusCode::UNPROCESSABLE_ENTITY, json!("values")));
    assert_eq!((wrong.json()["field"].clone(), wrong.json()["panel"].clone()), (json!("f-p.first_parties.2"), json!("draft-workspace")));
    let html = wrong.json()["case_fields"].as_str().unwrap().to_owned();
    assert!(html.contains(TITLE) && html.contains("id=\"step-p-0\" open") && html.contains("Needs attention"), "{html}");
    assert!(desk.calls("proceedings/create").is_empty());

    // The case is saved, and then its values go into the document.
    api("save_case", fields(&new, &fixture_form())).await.says(200, "\"revision\"");
    let fixture: Value = serde_json::from_str(include_str!("../../../../linchpin/contracts/draft/fixtures/proceeding.json")).unwrap();
    assert_eq!(desk.calls("proceedings/create"), [json!({"owner": ADA, "values": fixture})]);
    let applied = &desk.calls("documents/apply")[0];
    let case = applied["linked_proceeding"]["id"].as_str().unwrap().to_owned();
    assert_eq!((&applied["linked_proceeding"]["revision"], applied.get("proceeding")), (&json!(1), None), "the case gives the values");
    // The same form again makes no second case.
    api("save_case", fields(&new, &fixture_form())).await.says(409, "This case was already saved.");
    assert_eq!(desk.calls("proceedings/create").len(), 1);

    // Now there is a case to choose.
    let picker = api("case", fields(&[("do", "pick")], "")).await.json()["case"].as_str().unwrap().to_owned();
    assert!(picker.contains(&format!("data-id=\"{case}\" data-revision=\"1\"")) && picker.contains(TITLE), "{picker}");
    api("use_case", fields(&[("do", "refresh"), ("use_id", &case), ("use_revision", "1")], "")).await.says(200, "\"revision\"");
    assert_eq!(desk.calls("documents/apply")[1]["linked_proceeding"], json!({"id": case, "revision": 1}));
    assert!(api("case", fields(&[("do", "new")], "")).await.json()["case"].as_str().unwrap().contains("New case"));
    assert_eq!(api("case", fields(&[("do", "other")], "")).await.status, StatusCode::BAD_REQUEST);

    // A change to a saved case has its revision. A late one is refused, and it is not a conflict of the document.
    let saved = [("case_id", case.as_str()), ("case_revision", "1"), ("once", ""), ("do", "refresh")];
    api("save_case", fields(&saved, &fixture_form())).await.says(200, "\"revision\"");
    let late = api("save_case", fields(&saved, &fixture_form())).await;
    late.says(409, "Someone changed this case after you opened it. Nothing was saved.");
    assert_eq!(late.json()["error"], "case_conflict");
}

#[tokio::test]
async fn a_changed_case_asks_and_changes_no_document_by_itself() {
    let desk = Desk::new(true);
    let page = desk.document(ADA).await;
    let (id, tag, case) = (data(&page, "id").to_owned(), data(&page, "person").to_owned(), hidden(page.text(), "case_id"));
    assert!(!page.text().contains("The case changed on"));
    let mut values = desk.service(ADA, "proceedings/read", json!({"id": case})).await["values"].clone();
    // The same values again are not a change to decide on.
    desk.service(ADA, "proceedings/save", json!({"id": case, "revision": 1, "values": values})).await;
    assert!(!desk.open(&id).await.text().contains("The case changed on"));
    values["court_location"] = json!("Ottawa <b>");
    desk.service(ADA, "proceedings/save", json!({"id": case, "revision": 2, "values": values})).await;

    let open = desk.open(&id).await;
    open.says(200, "The case changed on");
    assert!(open.text().contains("<ins>Ottawa &lt;b&gt;</ins>"), "{}", open.text());
    assert!(
        !hidden(open.text(), "own").contains("Ottawa") && open.text().contains("value=\"Ottawa &lt;b&gt;\""),
        "the tab has the case, the document has its own values"
    );
    assert!(desk.calls("documents/apply").is_empty());

    let keep = json!({"id": id, "revision": 1, "linked_proceeding": {"id": case, "revision": 3}}).to_string();
    desk.api("keep", &tag, JSON, keep).await.says(200, "\"revision\"");
    let open = desk.open(&id).await;
    assert!(!open.text().contains("The case changed on") && !hidden(open.text(), "own").contains("Ottawa"));
}

#[tokio::test]
async fn a_saved_case_whose_values_did_not_arrive_says_so() {
    let desk = Desk::new(true);
    let page = desk.blank(ADA, KIND).await;
    desk.world().lost = Some(("documents/apply", || ForwardError::NotSent));
    let seen = desk.save_new_case(&page).await;
    seen.says(503, "The case is saved, but its values are not in this document.");
    // The fields now belong to the saved case, so the next try makes no second case.
    let fields = seen.json()["case_fields"].as_str().unwrap().to_owned();
    assert_eq!((hidden(&fields, "case_id").len(), hidden(&fields, "case_revision")), (32, "1".to_owned()));
    desk.world().lost = Some(("documents/apply", || ForwardError::Unknown));
    let page = desk.blank(ADA, KIND).await;
    let other = desk.api("case", data(&page, "person"), FORM, desk.panels(&page, &[("do", "new")])).await.json()["case"].as_str().unwrap().to_owned();
    let body =
        desk.panels(&page, &[("do", "refresh"), ("case_id", ""), ("case_revision", ""), ("once", &hidden(&other, "once"))]) + "&" + &fixture_form();
    desk.api("save_case", data(&page, "person"), FORM, body).await.says(502, "Linchpin cannot confirm that its values are in this document.");
}

#[tokio::test]
async fn an_unknown_result_is_never_called_a_failure_or_sent_twice() {
    let desk = Desk::new(true);
    let body = desk.create_form(ADA, None, KIND).await;
    // Nothing was sent: the same form can go again.
    desk.world().lost = Some(("documents/create", || ForwardError::NotSent));
    desk.post_form("/app/draft/new", body.clone()).await.says(503, "Nothing was changed.");
    // It was sent: the person looks at the list, and the form does not go again.
    desk.world().lost = Some(("documents/create", || ForwardError::Unknown));
    let seen = desk.post_form("/app/draft/new", body.clone()).await;
    seen.says(502, "Linchpin cannot confirm the result.");
    assert!(!seen.text().contains("Nothing was changed"));
    desk.world().lost = None;
    desk.post_form("/app/draft/new", body).await.says(200, "This was already saved.");
    assert_eq!(desk.calls("documents/create").len(), 2);
}

#[tokio::test]
async fn an_expired_licence_leaves_read_download_delete_and_recover() {
    let desk = Desk::new(true);
    let page = desk.document(ADA).await;
    let (id, tag) = (data(&page, "id").to_owned(), data(&page, "person").to_owned());
    page.says(200, "id=\"draft-save\"");
    let case = hidden(page.text(), "case_id");
    desk.world().plugin = EXPIRED;
    let words = "The Draft licence of your firm is not active.";
    let list = desk.get("/app/draft").await;
    list.says(200, words);
    assert!(list.text().contains(TITLE) && !list.text().contains("/app/draft/new"));
    let open = desk.post("/app/draft/open", &[("id", &id)]).await;
    open.says(200, words);
    assert_eq!(data(&open, "read-only"), "true");
    for absent in ["id=\"draft-apply\"", "id=\"draft-save\"", "share_word", "data-draft-restore", "data-draft-case", "data-draft-go"] {
        assert!(!open.text().contains(absent), "{absent}");
    }
    let file = desk.post("/app/draft/download", &[("id", &id), ("revision", "1"), ("name", "A")]).await;
    assert!(file.status.is_success() && file.body.starts_with(b"PK"));
    desk.post("/app/draft/new", &[("owner", ADA), ("proceeding", &case)]).await.says(403, words);
    desk.api("copy", &tag, JSON, json!({"id": id, "revision": 1, "docx": "UEs="}).to_string()).await.says(403, "licence_inactive");
    let export = async |format: &str| desk.api("export", &tag, JSON, json!({"id": id, "revision": 1, "format": format}).to_string()).await;
    export("pdf").await.says(200, "\"revision\"");
    for format in ["share_word", "share_pdf"] {
        export(format).await.says(403, "licence_inactive");
    }
    let item = [("kind", "document"), ("id", id.as_str()), ("owner", ADA)];
    let confirm = hidden(desk.post("/app/draft/delete", &item[..2]).await.text(), "confirm");
    desk.post("/app/draft/delete/confirm", &[&item[..], &[("confirm", &confirm)]].concat()).await.says(200, "The item is deleted.");
    desk.post("/app/draft/recover", &item).await.says(200, "The item is recovered.");
}

#[tokio::test]
async fn the_editor_calls_save_apply_and_report_a_conflict() {
    let desk = Desk::new(true);
    let page = desk.document(ADA).await;
    let (id, tag) = (data(&page, "id").to_owned(), data(&page, "person").to_owned());
    assert_eq!((data(&page, "js"), data(&page, "wasm"), data(&page, "revision")), ("editor-1.js", "editor-1_bg.wasm", "1"));
    let open = desk.api("open", &tag, JSON, json!({"id": id, "version": null, "read_only": false}).to_string()).await.json();
    let save = json!({"id": id, "revision": 1, "kind": "manual", "docx": open["docx"]}).to_string();
    let saved = desk.api("save", &tag, JSON, save.clone()).await;
    assert_eq!((saved.status, saved.json()["revision"].clone()), (StatusCode::OK, json!(2)));
    assert_eq!(saved.header("cache-control"), "no-store");
    let list = saved.json()["versions"].as_str().unwrap().to_owned();
    assert!(list.contains("data-draft-restore=\"1\"") && !list.contains("Time not known"), "{list}");
    assert_eq!(desk.api("open", &tag, JSON, json!({"id": id, "version": null, "read_only": false}).to_string()).await.json()["versions"], list);
    let late = desk.api("save", &tag, JSON, save).await;
    assert_eq!((late.status, late.json()["error"].clone()), (StatusCode::CONFLICT, json!("conflict")));
    // The first version is in the list now, and has its own page and file.
    let old = desk.post("/app/draft/version", &[("id", &id), ("version", "1")]).await;
    old.says(200, "Version 1. You can read it.");
    assert_eq!((data(&old, "version"), data(&old, "read-only")), ("1", "true"));
    let file = desk.post("/app/draft/download", &[("id", &id), ("revision", "2"), ("version", "1"), ("name", "A/../b")]).await;
    assert_eq!(
        file.header("content-disposition"),
        "attachment; filename=\"A .. b - version 1.docx\"; filename*=UTF-8''A%20..%20b%20-%20version%201.docx"
    );
    desk.post("/app/draft/download", &[("id", &id), ("revision", "1"), ("name", "A")]).await.says(409, "There is a newer version");

    let page = desk.open(&id).await;
    let own = page.text().split("name=\"d.").nth(1).unwrap().split('"').next().unwrap().to_owned();
    let fields = |more: &str| desk.panels(&page, &[("do", "refresh")]) + more;
    let wrong = desk.api("apply", &tag, FORM, fields(&format!("&d.{own}={}", "x".repeat(5000)))).await;
    assert_eq!((wrong.status, wrong.json()["error"].clone()), (StatusCode::UNPROCESSABLE_ENTITY, json!("values")));
    assert_eq!((wrong.json()["field"].clone(), wrong.json()["panel"].clone()), (json!(format!("f-d.{own}")), json!("draft-tools")));
    assert_eq!(desk.api("apply", &tag, FORM, fields("&d.not_a_field=1")).await.status, StatusCode::BAD_REQUEST);
    assert!(desk.calls("documents/apply").is_empty());
    // The fields of the document have the parties that the document has.
    let seen = desk.api("panels", &tag, FORM, fields("")).await.json();
    assert!(seen["details"].as_str().unwrap().contains(TITLE) && seen["case_fields"].is_null(), "{seen}");
    assert_eq!(desk.api("apply", &tag, FORM, fields("")).await.json(), json!({"revision": 2, "check": ""}));
    // Apply says which paragraph kept an old value, in the words of the screen.
    let template = &desk.draft.release.offered().find(|d| d.template.slug == KIND).unwrap().template;
    let (block, field) = (&template.blocks[0], template.own_fields().next().unwrap());
    desk.world().disconnected = json!([{"block": block.slug, "field": field.key}]);
    let check = desk.api("apply", &tag, FORM, fields("")).await.json()["check"].as_str().unwrap().to_owned();
    assert!(check.starts_with(&format!("<li><strong>{}</strong>, in: ", field.label)) && !check.contains(&block.slug), "{check}");
    let sent = &desk.calls("documents/apply")[0];
    assert_eq!((&sent["id"], &sent["revision"]), (&json!(id), &json!(2)));
    assert!(sent["linked_proceeding"].is_null() && sent.get("proceeding").is_none(), "the document keeps its case values: {sent}");

    desk.world().lost = Some(("documents/save", || ForwardError::Unknown));
    let unsure = desk.api("save", &tag, JSON, "{}".to_owned()).await;
    assert_eq!((unsure.status, unsure.json()["error"].clone()), (StatusCode::BAD_GATEWAY, json!("outcome_unknown")));
    assert_eq!(desk.api("save", &tag, FORM, String::new()).await.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(desk.api("owners", &tag, JSON, "{}".to_owned()).await.status, StatusCode::NOT_FOUND);
    let no_origin = [SIGNED_IN[0], SIGNED_IN[1], ("content-type", JSON), ("x-linchpin-person", tag.as_str())];
    desk.ask("POST", "/app/draft/api/save", "{}".to_owned(), &no_origin).await.says(403, "forbidden_origin");
}

#[tokio::test]
async fn no_address_header_or_log_line_has_an_id_or_client_text() {
    let desk = Desk::new(true);
    let first = desk.document(ADA).await;
    let id = data(&first, "id").to_owned();
    let proceeding = hidden(first.text(), "case_id");
    let mut pages = vec![first, desk.get("/app/draft").await, desk.choices(ADA, Some(&proceeding)).await.0];
    for (uri, body) in forms(&id) {
        pages.push(desk.post_form(uri, body).await);
        if uri != "/app/draft" {
            let get = desk.get(uri).await;
            assert!(matches!(get.status.as_u16(), 404 | 405), "{uri} opens only from a form");
        }
    }
    for page in &pages {
        let headers = format!("{:?}", page.headers);
        for secret in [id.as_str(), &proceeding, "Synthetic", ADA] {
            assert!(!headers.contains(secret), "{headers}");
        }
        let Ok(text) = std::str::from_utf8(&page.body) else { continue };
        for attribute in ["href=\"", "action=\"", "src=\""] {
            for address in text.split(attribute).skip(1).map(|rest| rest.split('"').next().unwrap()) {
                assert!(!address.contains(&id) && !address.contains(&proceeding), "{address}");
            }
        }
    }
    let log = logs().lock().unwrap();
    for secret in [id.as_str(), &proceeding, TITLE] {
        assert!(!log.contains(secret));
    }
}

/// Records everything that the app sends to the plugin service.
struct Recorder(Arc<dyn PluginForward>, Mutex<Vec<(Method, String)>>);

impl PluginForward for Recorder {
    fn forward(&self, request: Upstream) -> Result<Reply, ForwardError> {
        let sent = format!("{} {:?} {}", request.path, request.headers, String::from_utf8_lossy(&request.body));
        self.1.lock().unwrap().push((request.method, sent));
        self.0.forward(request)
    }
}

/// ADR 0026, decision 2: a plugin with the `draft` location gets no document data.
#[tokio::test]
async fn a_plugin_that_lists_draft_gets_no_text_name_or_id_of_a_document() {
    let plugin = super::plugin_pages::Desk::ready_with(&research_manifest()).await;
    let state = plugin.state(make_staff_state()).plugins.unwrap();
    let sent = Arc::new(Recorder(state.forward.clone(), Mutex::default()));
    let plugins = PluginState {
        exchange: state.exchange.clone(),
        staff: state.staff.clone(),
        forward: sent.clone(),
        not_activated: Default::default(),
        catalogue: None,
    };
    let desk = Desk { plugins: Some(Arc::new(plugins)), ..Desk::new(true) };

    // Staff can use the plugin, and work on a document at the same time.
    assert!(desk.get("/app/plugins").await.text().contains("/app/plugins/firm.demo"));
    let page = desk.document(ADA).await;
    let (id, tag) = (data(&page, "id").to_owned(), data(&page, "person").to_owned());
    let proceeding = desk.calls("documents/create")[0]["proceeding"].as_str().unwrap().to_owned();
    let open = desk.api("open", &tag, JSON, json!({"id": id, "version": null, "read_only": false}).to_string()).await.json();
    let save = json!({"id": id, "revision": 1, "kind": "manual", "docx": open["docx"]});
    assert_eq!(desk.api("save", &tag, JSON, save.to_string()).await.status, StatusCode::OK);
    let name = "Synthetic file name";
    assert!(desk.post("/app/draft/download", &[("id", &id), ("revision", "2"), ("name", name)]).await.body.starts_with(b"PK"));
    for (uri, body) in forms(&id) {
        desk.post_form(uri, body).await;
    }
    assert!(plugin.backend.requests().is_empty(), "work in Draft calls no plugin");

    // The plugin page is used next, and its form also has data of the document.
    let revision = hidden(desk.get(super::plugin_pages::PAGE).await.text(), "revision");
    let docx = open["docx"].as_str().unwrap();
    let extra = [("id", id.as_str()), ("f:draft_id", &id), ("proceeding", &proceeding), ("name", name), ("title", TITLE), ("docx", &docx[..200])];
    let typed = [("revision", revision.as_str()), ("f:query", "typed words"), ("run", "find")];
    let headers = [SIGNED_IN[0], SIGNED_IN[1], ("origin", ORIGIN), ("content-type", FORM), ("referer", "https://firm.example.ts.net/app/draft/open")];
    let shown = desk.ask("POST", super::plugin_pages::PAGE, form(&[&typed[..], &extra].concat()), &headers).await;
    assert_eq!(shown.status, StatusCode::OK);
    let request = json!({"version": 2, "operation": "demo.find", "inputs": {"query": "typed words"}}).to_string();
    assert_eq!(plugin.backend.requests(), [request.as_str()], "the plugin gets the typed words only");

    let sent = sent.1.lock().unwrap();
    assert_eq!(sent.iter().filter(|(method, _)| *method != Method::Get).count(), 1, "{sent:?}");
    for (_, sent) in sent.iter() {
        for secret in [id.as_str(), &proceeding, "Synthetic", &docx[..40], "/app/draft"] {
            assert!(!sent.contains(secret), "{sent}");
        }
    }
}

/// The demo plugin, which names Draft.
fn research_manifest() -> Value {
    let mut manifest = super::plugin_pages::manifest();
    manifest["apps"] = json!(["plugins", "draft"]);
    manifest
}

pub(super) fn research_card() -> Value {
    json!({"version": 2, "result": {
        "type": "card/v1", "title": "Synthetic One v. \"Two\"", "fields": [{"label": "Citation", "value": "2099 ONSC 1 (CanLII)"}],
        "sections": [
            {"label": "Source", "truncated": false, "items": [{"text": "View", "url": "https://www.example.org/case?a=1&b=2"}]},
            {"label": "Cited cases", "truncated": false, "items": [
                {"text": "2098 ONSC 2", "url": "https://www.example.org/two"}, {"text": "No link"}, {"text": "Other host", "url": "https://evil.example/x"}]}
        ],
        "source": {"name": "Demo source", "operation": "demo.find", "fetched_at": "2026-12-23T10:00:00Z"}
    }})
}

#[tokio::test]
async fn research_sends_only_the_typed_words_and_offers_citations_with_approved_links() {
    let plugin = super::plugin_pages::Desk::ready_with(&research_manifest()).await;
    plugin.backend.answer(200, &research_card());
    let desk = Desk { plugins: plugin.state(make_staff_state()).plugins, ..Desk::new(true) };
    let page = desk.document(ADA).await;
    page.says(200, "<summary>Research</summary>");
    let tag = data(&page, "person").to_owned();
    let pane = async || desk.api("research", &tag, JSON, "{}".to_owned()).await.json()["html"].as_str().unwrap().to_owned();
    let shown = pane().await;
    // The words and the destination are next to the button. The action that changes data is not here.
    assert!(shown.contains(&format!("Sends only “Query &lt;u&gt;text&lt;/u&gt;” to <code>{}</code>.", super::plugin_pages::DESTINATION)), "{shown}");
    assert!(shown.contains("data-research-run=\"find\"") && !shown.contains("data-research-run=\"file\""), "{shown}");
    assert!(!shown.contains(" name=\"") && !shown.contains("<b>plugin"), "{shown}");
    assert!(plugin.backend.requests().is_empty(), "opening Research sends nothing to the plugin");

    let revision = after(&shown, "data-revision=\"").split('"').next().unwrap().to_owned();
    let search =
        |revision: &str, action: &str| json!({"package": "firm.demo", "revision": revision, "action": action, "values": {"f:query": "typed words"}});
    let run = async |body: Value| desk.api("research_run", &tag, JSON, body.to_string()).await;
    let found = run(search(&revision, "find")).await.json();
    let request = json!({"version": 2, "operation": "demo.find", "inputs": {"query": "typed words"}}).to_string();
    assert_eq!(plugin.backend.requests(), [request.as_str()]);
    let html = found["html"].as_str().unwrap();
    assert!(html.contains("Retrieved, not verified.") && html.contains("Demo source"), "{html}");
    assert!(html.contains("<br>Citation: Synthetic One v. &quot;Two&quot;, 2099 ONSC 1 (CanLII) <button"), "{html}");
    assert!(html.contains("data-research-insert=\"2098 ONSC 2\" data-url=\"https://www.example.org/two\" data-name=\"Demo source\" data-fetched=\"2026-12-23T10:00:00Z\""), "{html}");
    assert_eq!(html.matches("data-research-insert").count(), 2, "only an approved link makes a citation: {html}");

    // A tab that was open when the licence ended or the access stopped sends nothing.
    for (state, code) in [(EXPIRED, "licence_inactive"), (NO_ACCESS, "not_authorized")] {
        desk.world().plugin = state;
        run(search(&revision, "find")).await.says(403, code);
        desk.api("research", &tag, JSON, "{}".to_owned()).await.says(403, code);
    }
    assert_eq!(plugin.backend.requests().len(), 1);
    desk.world().plugin = EXPIRED;
    assert!(!desk.post("/app/draft/open", &[("id", data(&page, "id"))]).await.text().contains("<summary>Research</summary>"));
    desk.world().plugin = ACTIVE;
    assert!(!html.contains("evil.example"));

    // A request has no place for a document, and a refused one goes nowhere.
    let mut extra = search(&revision, "find");
    extra["id"] = json!(data(&page, "id"));
    assert_eq!(run(extra).await.status, StatusCode::BAD_REQUEST);
    for (body, words, changed) in [
        (search(&"0".repeat(64), "find"), "The plugin or its destination changed. Nothing was sent.", true),
        (search(&revision, "file"), "This search is not available now. Nothing was sent.", true),
        (
            json!({"package": "linchpin.draft", "revision": revision, "action": "find", "values": {}}),
            "That plugin was not found. Nothing was sent.",
            true,
        ),
        (json!({"package": "firm.demo", "revision": revision, "action": "find", "values": {"f:query": "x".repeat(4097)}}), "is too long.", false),
    ] {
        let reply = run(body).await.json();
        assert!(reply["html"].as_str().unwrap().contains(words), "{reply}");
        assert_eq!(reply["changed"], changed, "{reply}");
    }
    assert_eq!(plugin.backend.requests().len(), 1);
    // Each problem has its own words.
    for (status, code, words) in [
        (404, "not_found", "Nothing was found for these values."),
        (403, "not_authorized", "The action was refused."),
        (503, "setup_required", "Key missing."),
        (503, "unavailable", "No result."),
    ] {
        plugin.backend.answer(status, &json!({"version": 2, "error": {"code": code}}));
        let reply = run(search(&revision, "find")).await.json();
        assert!(reply["html"].as_str().unwrap().contains(words), "{reply}");
    }

    // The plugin is turned off: it is not in Research, and the document still opens.
    let off = plugin.admin(&format!("{}/disable", super::plugin_pages::ADMIN), "").await;
    assert_eq!(off.status, StatusCode::OK, "{}", off.body);
    let shown = pane().await;
    assert!(shown.contains("There is no research plugin that you can use here.") && !shown.contains("firm.demo"), "{shown}");
    assert!(run(search(&revision, "find")).await.json()["html"].as_str().unwrap().contains("Nothing was sent."));
    desk.post("/app/draft/open", &[("id", data(&page, "id"))]).await.says(200, "id=\"draft-editor\"");
}

async fn open_research() -> (Desk, super::plugin_pages::Desk, String, Value) {
    let plugin = super::plugin_pages::Desk::ready_with(&research_manifest()).await;
    plugin.backend.answer(200, &research_card());
    let desk = Desk { plugins: plugin.state(make_staff_state()).plugins, ..Desk::new(true) };
    let tag = data(&desk.document(ADA).await, "person").to_owned();
    let pane = desk.api("research", &tag, JSON, "{}".to_owned()).await.json();
    let revision = after(pane["html"].as_str().unwrap(), "data-revision=\"").split('"').next().unwrap();
    let search = json!({"package": "firm.demo", "revision": revision, "action": "find", "values": {"f:query": "typed words"}});
    (desk, plugin, tag, search)
}

#[tokio::test]
async fn research_refuses_stale_unknown_and_revoked_searches_before_dispatch() {
    let (desk, plugin, tag, search) = open_research().await;
    let refused = async |body: &Value| {
        let reply = desk.api("research_run", &tag, JSON, body.to_string()).await;
        reply.says(200, "Nothing was sent.");
        assert_eq!(reply.json()["changed"], true);
        assert_eq!(plugin.action_count(), 0);
        assert!(plugin.backend.requests().is_empty());
    };
    let mut unknown = search.clone();
    unknown["action"] = json!("unknown");
    refused(&unknown).await;
    let mut stale = search.clone();
    stale["revision"] = json!("0".repeat(64));
    refused(&stale).await;

    let access = format!("{}/access", super::plugin_pages::ADMIN);
    assert_eq!(plugin.admin(&access, &format!("staff={ADA}&allow=false")).await.status, StatusCode::OK);
    refused(&search).await;
}

#[tokio::test]
async fn research_hides_a_returned_card_if_draft_access_was_revoked() {
    let (desk, plugin, tag, search) = open_research().await;
    let world = desk.world.clone();
    plugin.tamper(move |reply| {
        world.lock().unwrap().plugin = NO_ACCESS;
        Ok(reply)
    });
    let reply = desk.api("research_run", &tag, JSON, search.to_string()).await;
    reply.says(403, "not_authorized");
    assert!(!reply.text().contains("Demo source"));
    assert_eq!(plugin.backend.requests().len(), 1);
    desk.api("research_run", &tag, JSON, search.to_string()).await.says(403, "not_authorized");
    assert_eq!(plugin.action_count(), 1);
}

#[tokio::test]
async fn research_hides_a_returned_card_and_stops_new_searches_if_the_destination_changes() {
    let (desk, plugin, tag, search) = open_research().await;
    let backend = plugin.backend.clone();
    plugin.tamper(move |reply| {
        *backend.destination.lock().unwrap() = Some("https://changed.internal.example/v1/action");
        Ok(reply)
    });
    let reply = desk.api("research_run", &tag, JSON, search.to_string()).await;
    assert_eq!(reply.json()["changed"], true);
    assert!(!reply.text().contains("Demo source") && !reply.text().contains("data-research-insert"));
    assert_eq!(plugin.backend.requests().len(), 1);
    desk.api("research_run", &tag, JSON, search.to_string()).await.says(200, "Nothing was sent.");
    assert_eq!(plugin.action_count(), 1);
    assert_eq!(plugin.backend.requests().len(), 1);
}

/// Answers each request like a plugin service of a firm that has only the Draft licence.
struct DraftOnly;
impl PluginForward for DraftOnly {
    fn forward(&self, _: Upstream) -> Result<Reply, ForwardError> {
        Ok(Reply { status: 503, body: json!({"version": 2, "error": {"code": "module_not_activated"}}).to_string().into_bytes() })
    }
}

#[tokio::test]
async fn research_is_only_for_plugins_that_name_draft_in_a_firm_with_external_plugins() {
    // A plugin that does not name Draft.
    let plugin = super::plugin_pages::Desk::ready_with(&super::plugin_pages::manifest()).await;
    let state = plugin.state(make_staff_state()).plugins.unwrap();
    let desk = Desk { plugins: Some(state.clone()), ..Desk::new(true) };
    let page = desk.document(ADA).await;
    let tag = data(&page, "person").to_owned();
    desk.api("research", &tag, JSON, "{}".to_owned()).await.says(200, "There is no research plugin that you can use here.");
    let search = json!({"package": "firm.demo", "revision": "0".repeat(64), "action": "find", "values": {}}).to_string();
    desk.api("research_run", &tag, JSON, search.clone()).await.says(200, "You cannot use this plugin in Draft now. Nothing was sent.");
    assert!(plugin.backend.requests().is_empty());

    let only = PluginState {
        exchange: state.exchange.clone(),
        staff: state.staff.clone(),
        forward: Arc::new(DraftOnly),
        not_activated: Default::default(),
        catalogue: None,
    };
    for (plugins, status) in [(Some(Arc::new(only)), StatusCode::OK), (None, StatusCode::NOT_FOUND)] {
        let desk = Desk { plugins, ..Desk::new(true) };
        let page = desk.document(ADA).await;
        assert!(!page.text().contains("Research") && !page.text().contains("draft-research"), "{}", page.text());
        assert_eq!(desk.api("research_run", data(&page, "person"), JSON, search.clone()).await.status, status);
    }
}

#[tokio::test]
async fn editor_files_are_checked_code_and_the_word_file_does_not_need_them() {
    let desk = Desk::new(true);
    let file =
        |uri: &'static str, coding: &'static str| desk.ask("GET", uri, String::new(), vec![("host", HOST), ("accept-encoding", coding)].leak());
    let js = file("/app/draft/editor/editor-1.js", "gzip, br").await;
    assert_eq!((js.status, js.text()), (StatusCode::OK, "editor-1.js.br"));
    assert_eq!((js.header("content-encoding"), js.header("vary")), ("br", "accept-encoding"));
    assert_eq!(js.header("cache-control"), "public, max-age=31536000, immutable");
    assert_eq!(file("/app/draft/editor/editor-1_bg.wasm", "br").await.header("content-type"), "application/wasm");
    assert_eq!(file("/app/draft/editor/editor-1.js", "gzip").await.status, StatusCode::NOT_ACCEPTABLE);
    for path in ["/app/draft/editor/assets.json", "/app/draft/editor/editor-1.js.br", "/app/draft/editor/../state/key"] {
        assert_eq!(file(path, "br").await.status, StatusCode::NOT_FOUND, "{path}");
    }
    for script in ["/app/draft/page.js", "/app/draft/list.js"] {
        let seen = file(script, "br").await;
        assert_eq!((seen.status, seen.header("cache-control")), (StatusCode::OK, "no-cache"));
        assert_eq!(ask(make_staff_state(), "GET", script, String::new(), &SIGNED_IN).await.status, StatusCode::NOT_FOUND);
    }
    // The browser's stored copy of the app has no part of Draft.
    let worker = include_str!("../../assets/sw.js");
    assert!(!worker.contains("/app/draft"));

    let desk = Desk::new(false);
    let page = desk.document(ADA).await;
    assert_eq!(data(&page, "js"), "");
    let word = [("id", data(&page, "id")), ("revision", "1"), ("name", "A")];
    let word = desk.post("/app/draft/download", &word).await;
    assert!(word.body.starts_with(b"PK"));
    assert_eq!(word.header("cache-control"), "no-store");
}

/// The app for `scripts/test-draft-browser.py`: the real editor and the real Apply program, on a
/// loopback port. The script stops it. Share has a small stand-in that only shows its page.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "scripts/test-draft-browser.py starts this"]
async fn serve_the_browser_test() {
    let set = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
    let editor = EditorFiles::load(std::path::Path::new(&set("DRAFT_BROWSER_EDITOR"))).unwrap();
    use ring::signature::{Ed25519KeyPair, KeyPair};
    // Synthetic key used only by this local browser harness.
    let signer = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
    let mut keys =
        vec![linchpin_draft_contract::firm::TrustedKey { id: "browser-test".into(), key: signer.public_key().as_ref().try_into().unwrap() }];
    let hosted = std::env::var_os("DRAFT_BROWSER_ASSISTANT_CONFIG").map(|path| {
        use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
        let cfg: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let string = |name: &str| cfg[name].as_str().unwrap();
        let key: [u8; 32] = URL_SAFE_NO_PAD.decode(string("public_key")).unwrap().try_into().unwrap();
        keys.push(linchpin_draft_contract::firm::TrustedKey { id: string("key_id").to_owned(), key });
        let credential = std::fs::read_to_string(string("credential_file")).unwrap();
        linchpin_draft_service::assistant::Client::new(
            linchpin_auth_client::Server::parse(string("origin")).unwrap(),
            string("deployment").to_owned(),
            Secret::from_string(credential.trim().to_owned()),
        )
    });
    let desk = Desk::start(tempfile::tempdir().unwrap(), Some(editor), Some(set("DRAFT_BROWSER_PROGRAM").into()), keys, hosted);
    let show = "export default () => { document.getElementById('share-compose').hidden = false; };";
    let share = ShareState {
        exchange: Arc::new(ShareAuth(Mutex::new(None))),
        forward: Arc::new(ShareUp { calls: Mutex::new(vec![]), answer: Mutex::new(None) }),
        public_origin: "https://share.firm.example".into(),
        files: Arc::new(module_files(show)),
    };
    let sign_dir = sign_drafts::Dir::new();
    let (plugin, sign) = if let Some(path) = std::env::var_os("DRAFT_BROWSER_LEGALX_MANIFEST") {
        let plugin = super::plugin_pages::Desk::empty();
        plugin.enable("firm.canlii", linchpin_canlii_plugin::MANIFEST).await;
        plugin.enable("firm.legalx", &std::fs::read_to_string(path).unwrap()).await;
        let (mut app, _, _) = sign_relay::mount(Err(linchpin_app::firm_sign::FirmError::Unknown), &sign_dir);
        let sign = Arc::get_mut(app.sign.as_mut().unwrap()).unwrap();
        sign.files = Arc::new(module_files("export default () => { document.getElementById('sign-workspace').hidden = false; };"));
        (plugin, app.sign)
    } else {
        let plugin = super::plugin_pages::Desk::ready_with(&research_manifest()).await;
        plugin.backend.answer(200, &research_card());
        (plugin, None)
    };
    let bridge = Arc::new(Fake(desk.world.clone()));
    let mut state = AppState { bridge, draft: Some(desk.draft.clone()), share: Some(Arc::new(share)), sign, ..plugin.state(make_staff_state()) };
    if let Ok(host) = std::env::var("DRAFT_BROWSER_HOST") {
        state.expected_hostname = host.into();
    }
    // The script changes the world with these addresses. The app does not have them.
    let world = desk.world.clone();
    let change = move |axum::extract::Path(change): axum::extract::Path<String>| async move {
        let mut world = world.lock().unwrap();
        match change.as_str() {
            "auth-stopped" => world.person = Err(|| AuthError::Unavailable),
            "auth-running" => world.person = Ok(ADA),
            "linked" => world.linked = true,
            "not-linked" => world.linked = false,
            "licence-expired" => world.plugin = EXPIRED,
            "licence-active" => world.plugin = ACTIVE,
            "template-publisher" => world.plugin = Some(PluginAccess { access: true, licence_active: true, templates: true }),
            "template-conflicts" => {
                world.plugin = Some(PluginAccess { access: true, licence_active: true, templates: true });
                world.firm_conversion = true;
            }
            "no-access" => world.plugin = NO_ACCESS,
            _ => return StatusCode::NOT_FOUND,
        }
        StatusCode::OK
    };
    let plugin = Arc::new(plugin);
    let evidence = move || async move {
        let audit = super::plugins::send(plugin.state(make_state(true)), "GET", "/app/admin/plugins/audit", "", None).await;
        assert_eq!(audit.status, StatusCode::OK);
        assert!(!audit.body.contains(super::plugins::KEY));
        let audit: Value = serde_json::from_str(&audit.body).unwrap();
        axum::Json(json!({"requests": plugin.backend.requests(), "audit": audit, "staff": ADA}))
    };
    let app = axum::Router::new()
        .route("/browser-test/{change}", axum::routing::post(change))
        .route("/browser-test/research", axum::routing::get(evidence))
        .fallback_service(routes(state));
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", set("DRAFT_BROWSER_PORT").parse::<u16>().unwrap())).await.unwrap();
    axum::serve(listener, app).await.unwrap();
}

#[tokio::test]
async fn conversion_upload_confirm_form_resends_the_same_file() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let desk = Desk::new(true);
    desk.world().firm_conversion = true;
    desk.world().plugin = Some(PluginAccess { access: true, licence_active: true, templates: true });
    let page = desk.get("/app/draft/templates/new").await;
    let id = hidden(page.text(), "id");
    let headers = [SIGNED_IN[0], SIGNED_IN[1], ("origin", ORIGIN), ("content-type", "multipart/form-data; boundary=test")];
    let part = |name: &str, value: &str| format!("--test\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n");
    let upload = |parts: &[(&str, &str)]| {
        let fields = [("id", id.as_str()), ("name", "Synthetic"), ("confirmed", "yes")];
        fields.iter().chain(parts).map(|(name, value)| part(name, value)).collect::<String>() + "--test--\r\n"
    };
    let path = "/app/draft/templates/conversion/upload";
    let file = STANDARD.encode("synthetic");
    let stopped = desk.ask("POST", path, upload(&[("docx", "synthetic")]), &headers).await;
    stopped.says(422, "Check what was found");
    assert!(stopped.text().contains("The file was not sent. Look at each item."), "{}", stopped.text());
    assert!(stopped.text().contains("I checked this list. Nothing in it is about a real client."), "{}", stopped.text());
    assert!(stopped.text().contains("Choose a different file"), "{}", stopped.text());
    let confirm = hidden(stopped.text(), "confirmed_finds");
    assert_eq!(hidden(stopped.text(), "file"), file);
    assert_eq!(hidden(stopped.text(), "id"), id);
    assert_eq!(hidden(stopped.text(), "name"), "Synthetic");

    // Without the tick, with both file sources or with neither, the service gets nothing.
    let confirmed = [("confirmed_finds", confirm.as_str()), ("checked", "yes"), ("file", file.as_str())];
    for parts in [&[confirmed[0], confirmed[2]][..], &[("docx", "synthetic"), ("file", &file)], &[]] {
        desk.ask("POST", path, upload(parts), &headers).await.says(400, "");
    }
    assert_eq!(desk.calls("conversions/upload").len(), 1);

    // With no answer, the page keeps the file and the value for the retry.
    desk.world().lost = Some(("conversions/upload", || ForwardError::Unknown));
    let unknown = desk.ask("POST", path, upload(&confirmed), &headers).await;
    unknown.says(502, "Linchpin cannot confirm the result.");
    for (field, value) in [("id", id.as_str()), ("name", "Synthetic"), ("file", &file), ("confirmed_finds", &confirm)] {
        assert_eq!(hidden(unknown.text(), field), value);
    }
    assert!(!unknown.text().contains("this list"), "{}", unknown.text());

    desk.world().lost = None;
    // An answer that the page cannot show keeps the file and the value also.
    let odd = desk.ask("POST", path, upload(&confirmed).replace("Synthetic", "Not readable"), &headers).await;
    odd.says(502, "Linchpin cannot confirm the result.");
    assert_eq!(hidden(odd.text(), "file"), file);
    assert_eq!(hidden(odd.text(), "confirmed_finds"), confirm);
    desk.ask("POST", path, upload(&confirmed), &headers).await.says(200, "preparing");
    let sent = &desk.calls("conversions/upload")[3];
    assert_eq!(sent["docx"], file);
    assert_eq!(sent["confirmed_finds"], confirm);
}

#[tokio::test]
async fn conversion_message_confirm_form_sends_the_correction() {
    let desk = Desk::new(true);
    desk.world().firm_conversion = true;
    desk.world().plugin = Some(PluginAccess { access: true, licence_active: true, templates: true });
    let page = desk.get("/app/draft/templates/new").await;
    let id = hidden(page.text(), "id");
    let stopped = desk.post("/app/draft/templates/conversion/message", &[("id", &id), ("revision", "1"), ("text", "confirm me")]).await;
    stopped.says(422, "Check what was found");
    assert!(stopped.text().contains("Send correction"), "{}", stopped.text());
    assert_eq!(hidden(stopped.text(), "text"), "confirm me");
    assert_eq!(hidden(stopped.text(), "revision"), "1");
    let confirm = hidden(stopped.text(), "confirmed_finds");
    assert_eq!(desk.calls("conversions/message").len(), 1);
    desk.post("/app/draft/templates/conversion/message", &[("id", &id), ("revision", "1"), ("text", "confirm me"), ("confirmed_finds", &confirm)])
        .await
        .says(400, "");
    assert_eq!(desk.calls("conversions/message").len(), 1);
    let confirmed = [("id", id.as_str()), ("revision", "1"), ("text", "confirm me"), ("confirmed_finds", &confirm), ("checked", "yes")];
    desk.world().lost = Some(("conversions/message", || ForwardError::Unknown));
    let unknown = desk.post("/app/draft/templates/conversion/message", &confirmed).await;
    unknown.says(502, "Linchpin cannot confirm the result.");
    assert_eq!(hidden(unknown.text(), "confirmed_finds"), confirm);
    assert_eq!(hidden(unknown.text(), "revision"), "1");
    assert_eq!(hidden(unknown.text(), "text"), "confirm me");
    desk.world().lost = None;
    // The longest correction fits in the form, also with letters that take more room.
    let long = "\u{1f600}".repeat(1000);
    desk.post("/app/draft/templates/conversion/message", &[("id", &id), ("revision", "1"), ("text", &long)]).await;
    assert_eq!(desk.calls("conversions/message").last().unwrap()["text"], long);
    let odd = [("id", id.as_str()), ("revision", "1"), ("text", "not readable"), ("confirmed_finds", &confirm), ("checked", "yes")];
    let odd = desk.post("/app/draft/templates/conversion/message", &odd).await;
    odd.says(502, "Linchpin cannot confirm the result.");
    assert_eq!(hidden(odd.text(), "confirmed_finds"), confirm);
    desk.post("/app/draft/templates/conversion/message", &confirmed).await.says(200, "Fields found");
    assert_eq!(desk.calls("conversions/message").last().unwrap()["confirmed_finds"], confirm);
}
