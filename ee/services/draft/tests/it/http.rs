//! The staff routes over real loopback HTTP, with a fake Auth and a fake plugin service.

use std::collections::{HashMap, HashSet};
use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpStream};
use std::time::Instant;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use linchpin_auth_client::Secret;
use linchpin_auth_client::admission::{AdmissionError, DraftGrant, DraftOperation as Op, LinkedOwner, OwnedGrant, Phase};
use linchpin_draft_contract::Document;
use linchpin_draft_service::access::{Auth, PluginAccess, PluginService, Plugins};
use linchpin_draft_service::http::{MAX_LARGE_REQUESTS, Service, routes};
use linchpin_draft_service::{AuditAction, AuditResult};
use serde_json::json;

use super::*;

mod templates;

const INSTALLATION: &str = "lps_00000000000000000000000000000001";
const MARKER: &str = "Zyqx7marker";
const ACTIVE: Option<PluginAccess> = Some(PluginAccess { access: true, licence_active: true, templates: false });
const EXPIRED: Option<PluginAccess> = Some(PluginAccess { access: true, licence_active: false, templates: false });
const NO_ACCESS: Option<PluginAccess> = Some(PluginAccess { access: false, licence_active: true, templates: false });

#[derive(Clone, Copy, Debug, PartialEq)]
enum Fault {
    Deny,
    Unavailable,
    /// An allow for another user, device or owner, or one that is too old.
    OtherUser,
    OtherDevice,
    OtherOwner,
    Old,
}

#[derive(Debug, PartialEq)]
enum Call {
    Auth(Op, Phase, String, Option<String>),
    Plugin(String),
}

struct World {
    /// Token to (user, device).
    sessions: HashMap<String, (String, String)>,
    draft_links: HashSet<(String, String)>,
    sign_links: HashSet<(String, String)>,
    fault: Option<(Phase, Fault)>,
    plugin: Option<PluginAccess>,
    calls: Vec<Call>,
}

#[derive(Clone)]
struct Fake(Arc<Mutex<World>>);

impl Auth for Fake {
    /// The Auth rules of `staff-operations.md`: a create names no owner at Admission, and
    /// only a Draft link lets one member act for another.
    fn check(&self, subject: &Secret, op: Op, phase: Phase, target: &str, owner: Option<&str>) -> Result<DraftGrant, AdmissionError> {
        let mut world = self.0.lock().unwrap();
        world.calls.push(Call::Auth(op, phase, target.to_owned(), owner.map(str::to_owned)));
        let fault = world.fault.filter(|(at, _)| *at == phase).map(|(_, fault)| fault);
        if fault == Some(Fault::Unavailable) {
            return Err(AdmissionError::Unavailable);
        }
        let create = matches!(op, Op::DocumentCreate | Op::ProceedingCreate);
        assert_eq!(owner.is_none(), create && phase == Phase::Admission, "{op:?} {phase:?}");
        assert_eq!(target == INSTALLATION, matches!(op, Op::DocumentList | Op::ProceedingList | Op::TemplateList));
        let (mut user, mut device) = world.sessions.get(subject.expose()).cloned().ok_or(AdmissionError::Denied)?;
        let mut linked = owner.filter(|owner| *owner != user).map(str::to_owned);
        if fault == Some(Fault::Deny) || linked.clone().is_some_and(|owner| !world.draft_links.contains(&(user.clone(), owner))) {
            return Err(AdmissionError::Denied);
        }
        let mut deadline = Instant::now() + std::time::Duration::from_secs(20);
        match fault {
            Some(Fault::OtherUser) => user = PERSON2.to_owned(),
            Some(Fault::OtherDevice) => device = "other".to_owned(),
            Some(Fault::OtherOwner) => linked = Some(PERSON2.to_owned()),
            Some(Fault::Old) => deadline = Instant::now(),
            _ => {}
        }
        Ok(OwnedGrant::new(deadline, user, device, linked, owner.map(str::to_owned)))
    }
    fn linked_owners(&self, subject: &Secret) -> Result<Vec<LinkedOwner>, AdmissionError> {
        let world = self.0.lock().unwrap();
        let (user, _) = world.sessions.get(subject.expose()).ok_or(AdmissionError::Denied)?;
        let owners = world.draft_links.iter().filter(|(caller, _)| caller == user);
        Ok(owners.map(|(_, owner)| LinkedOwner { user_id: owner.clone(), display_name: "Synthetic Owner".to_owned() }).collect())
    }
}

impl Plugins for Fake {
    fn access(&self, staff: &Id) -> Option<PluginAccess> {
        let mut world = self.0.lock().unwrap();
        world.calls.push(Call::Plugin(staff.to_string()));
        world.plugin
    }
}

struct Site {
    dir: tempfile::TempDir,
    address: SocketAddr,
    world: Arc<Mutex<World>>,
    offered: Vec<Document>,
    _runtime: tokio::runtime::Runtime,
}

#[derive(Debug, PartialEq)]
struct Answer {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl Answer {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap()
    }
    fn code(&self) -> String {
        self.json()["error"]["code"].as_str().unwrap_or("none").to_owned()
    }
    #[track_caller]
    fn is(&self, status: u16, code: &str) {
        assert_eq!((self.status, self.code().as_str()), (status, code), "{}", self.body.chars().take(200).collect::<String>());
    }
}

fn token(user: &str) -> String {
    user.repeat(2)
}
fn other_device(user: &str) -> String {
    format!("{user}{}", "1".repeat(32))
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().proxy(None).http_status_as_error(false).build().into()
}

fn send(request: ureq::http::request::Builder, body: &str) -> Answer {
    let mut reply = agent().run(request.body(body.to_owned()).unwrap()).unwrap();
    let mut headers: Vec<_> = reply
        .headers()
        .iter()
        .filter(|(name, _)| *name != "date")
        .map(|(name, value)| (name.to_string(), value.to_str().unwrap().to_owned()))
        .collect();
    headers.sort();
    let body = reply.body_mut().with_config().limit(64 * 1024 * 1024).read_to_string().unwrap();
    Answer { status: reply.status().as_u16(), headers, body }
}

impl Site {
    fn new() -> Self {
        Self::trusting(Vec::new())
    }
    /// A site that accepts firm templates signed with these keys.
    fn trusting(keys: Vec<linchpin_draft_contract::firm::TrustedKey>) -> Self {
        Self::at(tempfile::tempdir().unwrap(), keys)
    }
    /// The same data, with a service that accepts other keys.
    fn restart_trusting(self, keys: Vec<linchpin_draft_contract::firm::TrustedKey>) -> Self {
        let Self { dir, _runtime, .. } = self;
        drop(_runtime);
        let site = Self::at(dir, keys);
        site.world().plugin = Some(PluginAccess { access: true, licence_active: true, templates: true });
        site
    }
    fn at(dir: tempfile::TempDir, keys: Vec<linchpin_draft_contract::firm::TrustedKey>) -> Self {
        Self::with_hosted(dir, keys, None::<templates::SyntheticHost>)
    }
    fn with_hosted(
        dir: tempfile::TempDir,
        keys: Vec<linchpin_draft_contract::firm::TrustedKey>,
        hosted: Option<impl linchpin_draft_service::assistant::Hosted + 'static>,
    ) -> Self {
        let store = make_store(dir.path());
        let offered = store.release().offered().cloned().collect();
        let mut sessions = HashMap::new();
        for user in [OWNER, OWNER2, PERSON] {
            sessions.insert(token(user), (user.to_owned(), "device".to_owned()));
            sessions.insert(other_device(user), (user.to_owned(), "second device".to_owned()));
        }
        let world = Arc::new(Mutex::new(World {
            sessions,
            draft_links: HashSet::new(),
            sign_links: HashSet::new(),
            fault: None,
            plugin: ACTIVE,
            calls: Vec::new(),
        }));
        let mut service = Service::new(store, Fake(world.clone()), Fake(world.clone()), INSTALLATION.to_owned(), runner()).with_template_keys(keys);
        if let Some(hosted) = hosted {
            service = service.with_template_assistant(hosted);
        }
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let listener = runtime.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
        let address = listener.local_addr().unwrap();
        runtime.spawn(async move { axum::serve(listener, routes(Arc::new(service))).await });
        Self { dir, address, world, offered, _runtime: runtime }
    }
    fn world(&self) -> std::sync::MutexGuard<'_, World> {
        self.world.lock().unwrap()
    }
    fn post_with(&self, token: &str, path: &str, body: &Value) -> Answer {
        let request = ureq::http::Request::post(format!("http://{}/staff/v1/{path}", self.address))
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json");
        let answer = send(request, &body.to_string());
        assert!(answer.headers.contains(&("cache-control".to_owned(), "no-store".to_owned())));
        answer
    }
    fn post(&self, user: &str, path: &str, body: Value) -> Answer {
        self.post_with(&token(user), path, &body)
    }
    #[track_caller]
    fn good(&self, user: &str, path: &str, body: Value) -> Value {
        let answer = self.post(user, path, body);
        assert!(matches!(answer.status, 200 | 201), "{path}: {} {}", answer.status, answer.body);
        answer.json()
    }
    fn proceeding(&self, owner: &str) -> String {
        text(&self.good(owner, "proceedings/create", json!({"owner": owner, "values": proceeding_fixture()}))["id"])
    }
    fn create_body(&self, owner: &str, proceeding: &str, doc: &Document) -> Value {
        json!({"owner": owner, "proceeding": proceeding, "template": doc.template.slug, "details": details_for(doc), "kept": kept_for(doc)})
    }
    fn draft(&self, owner: &str) -> (String, String) {
        let proceeding = self.proceeding(owner);
        let body = self.create_body(owner, &proceeding, &self.offered[0]);
        (proceeding, text(&self.good(owner, "documents/create", body)["id"]))
    }
    fn save(&self, user: &str, id: &str, revision: u64, docx: &[u8]) -> Answer {
        self.post(user, "documents/save", json!({"id": id, "revision": revision, "kind": "manual", "docx": STANDARD.encode(docx)}))
    }
    fn docx(&self, user: &str, id: &str) -> Vec<u8> {
        STANDARD.decode(text(&self.good(user, "documents/read", json!({"id": id}))["docx"])).unwrap()
    }
    /// The records and contents on the disk, without the audit log.
    fn saved(&self) -> Vec<(PathBuf, Vec<u8>)> {
        ["drafts", "contents", "proceedings"].iter().flat_map(|sub| snapshot(&self.dir.path().join("state").join(sub))).collect()
    }
    fn fault(&self, phase: Phase, fault: Fault) {
        self.world().fault = Some((phase, fault));
    }
    fn clear(&self) {
        let mut world = self.world();
        world.fault = None;
        world.plugin = ACTIVE;
        world.calls.clear();
    }
}

fn text(value: &Value) -> String {
    value.as_str().unwrap().to_owned()
}

/// Every route for an existing record: path, body, and whether the licence is needed.
fn record_routes(site: &Site, proceeding: &str, draft: &str) -> Vec<(&'static str, Value, bool)> {
    let doc = &site.offered[0];
    vec![
        ("documents/read", json!({"id": draft}), false),
        ("documents/export", json!({"id": draft, "revision": 2, "format": "word"}), false),
        ("documents/export", json!({"id": draft, "revision": 2, "format": "pdf"}), false),
        ("documents/export", json!({"id": draft, "revision": 2, "format": "share_word"}), true),
        ("documents/export", json!({"id": draft, "revision": 2, "format": "share_pdf"}), true),
        ("documents/versions/read", json!({"id": draft, "version": 1}), false),
        ("documents/save", json!({"id": draft, "revision": 2, "kind": "autosave", "docx": STANDARD.encode(good_docx())}), true),
        ("documents/versions/restore", json!({"id": draft, "revision": 2, "version": 1}), true),
        (
            "documents/apply",
            json!({"id": draft, "revision": 2, "proceeding": proceeding_fixture(), "details": details_for(doc), "kept": kept_for(doc)}),
            true,
        ),
        ("documents/keep-values", json!({"id": draft, "revision": 2, "linked_proceeding": {"id": proceeding, "revision": 1}}), true),
        ("documents/delete", json!({"id": draft}), false),
        ("documents/recover", json!({"id": draft}), false),
        ("proceedings/read", json!({"id": proceeding}), false),
        ("proceedings/save", json!({"id": proceeding, "revision": 1, "values": proceeding_fixture()}), true),
        ("proceedings/delete", json!({"id": proceeding}), false),
        ("proceedings/recover", json!({"id": proceeding}), false),
    ]
}

/// The routes that name an owner and no record. A denial here is 403.
fn owner_routes(site: &Site, owner: &str, proceeding: &str) -> Vec<(&'static str, Value)> {
    vec![
        ("owners", json!({"caller": owner})),
        ("documents/list", json!({"owner": owner})),
        ("proceedings/list", json!({"owner": owner})),
        ("proceedings/create", json!({"owner": owner, "values": proceeding_fixture()})),
        ("documents/create", site.create_body(owner, proceeding, &site.offered[0])),
    ]
}

/// A draft of OWNER at revision 2 with version 1, and its proceeding.
fn site_with_version() -> (Site, String, String) {
    let site = Site::new();
    let (proceeding, draft) = site.draft(OWNER);
    assert_eq!(site.save(OWNER, &draft, 1, &site.docx(OWNER, &draft)).json()["revision"], 2);
    site.clear();
    (site, proceeding, draft)
}

const UNKNOWN: &str = "ffffffffffffffffffffffffffffffff";

#[test]
fn other_members_and_sign_links_get_the_reply_of_an_unknown_id() {
    let (site, proceeding, draft) = site_with_version();
    // Criterion 1 and the Sign gate: a Sign link alone gives nothing.
    site.world().sign_links.insert((PERSON.to_owned(), OWNER.to_owned()));
    let before = site.saved();
    let denied = record_routes(&site, &proceeding, &draft);
    let unknown = record_routes(&site, UNKNOWN, UNKNOWN);
    for ((path, body, _), (_, unknown, _)) in denied.iter().zip(&unknown) {
        let answer = site.post(PERSON, path, body.clone());
        answer.is(404, "not_found");
        // Same bytes for a denied person, an unknown ID, and an unknown ID asked by the owner.
        assert_eq!(answer, site.post(PERSON, path, unknown.clone()), "{path}");
        assert_eq!(answer, site.post(OWNER, path, unknown.clone()), "{path}");
        // Also when Auth is down: the reply must not depend on whether the ID exists.
        site.fault(Phase::Admission, Fault::Unavailable);
        let down = site.post(PERSON, path, body.clone());
        down.is(503, "unavailable");
        assert_eq!(down, site.post(PERSON, path, unknown.clone()), "{path}");
        site.clear();
        // Every check named the owner from the store, never the caller.
        site.post(PERSON, path, body.clone());
        assert!(matches!(&site.world().calls[..], [Call::Auth(_, Phase::Admission, _, Some(owner))] if owner == OWNER), "{path}");
    }
    for (path, body) in owner_routes(&site, OWNER, &proceeding) {
        // documents/create names a proceeding, so its denial is the 404 of that proceeding.
        let (status, code) = if path == "documents/create" { (404, "not_found") } else { (403, "not_authorized") };
        site.post(PERSON, path, body).is(status, code);
    }
    assert_eq!(site.saved(), before);
}

#[test]
fn no_session_no_draft_access_or_no_plugin_answer_refuses_every_route() {
    let (site, proceeding, draft) = site_with_version();
    let before = site.saved();
    let mut all: Vec<(&str, Value)> = record_routes(&site, &proceeding, &draft).into_iter().map(|(path, body, _)| (path, body)).collect();
    let records = all.len();
    all.extend(owner_routes(&site, OWNER, &proceeding));
    for (n, (path, body)) in all.iter().enumerate() {
        // A disabled member or an ended session: Auth denies the token.
        let gone = site.post_with(&"9".repeat(64), path, body);
        if n < records {
            gone.is(404, "not_found")
        } else {
            gone.is(403, "not_authorized")
        }
        for (plugin, status, code) in [(NO_ACCESS, 403, "not_authorized"), (None, 503, "unavailable")] {
            site.world().plugin = plugin;
            site.post(OWNER, path, body.clone()).is(status, code);
            site.clear();
        }
        site.post_with("", path, body).is(403, "not_authorized");
        site.post_with(&token(OWNER).to_uppercase(), path, body).is(403, "not_authorized");
    }
    assert_eq!(site.saved(), before);
}

#[test]
fn request_shape_is_checked_before_any_access_check() {
    let site = Site::new();
    let url = format!("http://{}/staff/v1/documents/list", site.address);
    let body = json!({"owner": OWNER}).to_string();
    let bearer = format!("Bearer {}", token(OWNER));
    let base = || ureq::http::Request::post(&url).header("authorization", &bearer);
    send(base().header("authorization", &bearer).header("content-type", "application/json"), &body).is(403, "not_authorized");
    send(base().header("content-type", "text/plain"), &body).is(415, "unsupported_type");
    send(base(), &body).is(415, "unsupported_type");
    for wrong in [json!({"owner": OWNER, "extra": 1}), json!({}), json!({"owner": "../x"}), json!({"owner": 5})] {
        site.post(OWNER, "documents/list", wrong).is(400, "invalid_input");
    }
    site.post(OWNER, "documents/list", json!({"owner": "a".repeat(2000)})).is(413, "too_large");
    site.post(OWNER, "documents/save", json!({"id": UNKNOWN, "revision": 1, "kind": "manual", "docx": "not base64!"})).is(400, "invalid_input");
    site.post(OWNER, "documents/save", json!({"id": UNKNOWN, "kind": "manual", "docx": ""})).is(400, "invalid_input");
    site.post(OWNER, &format!("documents/{UNKNOWN}"), json!({})).is(404, "not_found");
    let get = agent().get(&url).header("authorization", &bearer).call().unwrap();
    assert_eq!(get.status().as_u16(), 404);
    assert!(site.world().calls.is_empty());
}

#[test]
fn checks_run_in_order_and_a_draft_link_gives_access() {
    let (site, proceeding, draft) = site_with_version();
    site.world().draft_links.insert((PERSON.to_owned(), OWNER.to_owned()));
    let auth = |op, phase, id: &str| Call::Auth(op, phase, id.to_owned(), Some(OWNER.to_owned()));
    let plugin = || Call::Plugin(PERSON.to_owned());

    site.good(PERSON, "documents/read", json!({"id": draft}));
    let expected = [auth(Op::DocumentRead, Phase::Admission, &draft), plugin(), auth(Op::DocumentRead, Phase::Disclosure, &draft)];
    assert_eq!(site.world().calls, expected);

    let operations = [
        ("documents/save", Op::DocumentSave),
        ("documents/versions/restore", Op::DocumentSave),
        ("documents/apply", Op::DocumentSave),
        ("documents/delete", Op::DocumentDelete),
        ("documents/recover", Op::DocumentRecover),
        ("proceedings/save", Op::ProceedingSave),
        ("proceedings/delete", Op::ProceedingDelete),
        ("proceedings/recover", Op::ProceedingDelete),
    ];
    // Restore first: Apply needs the layout parts, and the save replaces the file.
    let mut revision = 2;
    for (path, op) in [operations[1], operations[2], operations[0], operations[3], operations[4], operations[5], operations[6], operations[7]] {
        let mut body = record_routes(&site, &proceeding, &draft).into_iter().find(|(p, _, _)| *p == path).unwrap().1;
        if op == Op::DocumentSave {
            body["revision"] = json!(revision);
            revision += 1;
        }
        site.clear();
        site.good(PERSON, path, body);
        let id = if path.starts_with("doc") { &draft } else { &proceeding };
        let expected = [auth(op, Phase::Admission, id), plugin(), auth(op, Phase::Effect, id), auth(op, Phase::Disclosure, id)];
        assert_eq!(site.world().calls, expected, "{path}");
    }

    site.clear();
    let created = text(&site.good(PERSON, "documents/create", site.create_body(OWNER, &proceeding, &site.offered[0]))["id"]);
    let expected = [
        Call::Auth(Op::DocumentCreate, Phase::Admission, "new".to_owned(), None),
        auth(Op::ProceedingRead, Phase::Admission, &proceeding),
        plugin(),
        auth(Op::DocumentCreate, Phase::Effect, "new"),
        auth(Op::DocumentCreate, Phase::Disclosure, &created),
    ];
    assert_eq!(site.world().calls, expected);

    // The caller's own links only, although a link admits the list of the owner.
    let owners = site.good(PERSON, "owners", json!({"caller": PERSON}));
    assert_eq!(owners, json!({"owners": [{"user_id": OWNER, "display_name": "Synthetic Owner"}], "licence_active": true}));
    site.post(PERSON, "owners", json!({"caller": OWNER})).is(403, "not_authorized");
}

#[test]
fn a_linked_person_cannot_copy_a_proceeding_to_another_owner() {
    let site = Site::new();
    let proceeding = site.proceeding(OWNER);
    site.world().draft_links.insert((PERSON.to_owned(), OWNER.to_owned()));
    site.world().draft_links.insert((PERSON.to_owned(), OWNER2.to_owned()));
    let before = site.saved();
    for owner in [PERSON, OWNER2] {
        site.post(PERSON, "documents/create", site.create_body(owner, &proceeding, &site.offered[0])).is(404, "not_found");
    }
    assert_eq!(site.saved(), before);
}

#[test]
fn access_lost_at_effect_writes_nothing() {
    let (site, proceeding, draft) = site_with_version();
    // Recover needs a deleted record, so two more records are deleted first.
    let (deleted_proceeding, deleted_draft) = site.draft(OWNER);
    site.good(OWNER, "documents/delete", json!({"id": deleted_draft}));
    site.good(OWNER, "proceedings/delete", json!({"id": deleted_proceeding}));
    let before = site.saved();
    let mut changes: Vec<(&str, Value)> = record_routes(&site, &proceeding, &draft)
        .into_iter()
        .filter(|(path, _, _)| !path.ends_with("read") && !path.ends_with("export") && !path.ends_with("recover"))
        .map(|(path, body, _)| (path, body))
        .collect();
    changes.push(("documents/recover", json!({"id": deleted_draft})));
    changes.push(("proceedings/recover", json!({"id": deleted_proceeding})));
    assert_eq!(changes.len(), 9);
    let records = changes.len();
    changes.extend(owner_routes(&site, OWNER, &proceeding).into_iter().filter(|(path, _)| path.ends_with("create")));
    for (n, (path, body)) in changes.iter().enumerate() {
        for fault in [Fault::Deny, Fault::Unavailable, Fault::OtherUser, Fault::OtherDevice, Fault::OtherOwner, Fault::Old] {
            site.fault(Phase::Effect, fault);
            let answer = site.post(OWNER, path, body.clone());
            match fault {
                Fault::Unavailable | Fault::Old => answer.is(503, "unavailable"),
                _ if n < records => answer.is(404, "not_found"),
                _ => answer.is(403, "not_authorized"),
            }
            assert_eq!(site.saved(), before, "{path} {fault:?}");
        }
        site.clear();
    }
    // Each of them works without the fault, so the fault was the reason.
    let mut later = 0;
    for (path, body) in &changes {
        let answer = site.post(OWNER, path, body.clone());
        later += usize::from(answer.status < 300);
    }
    assert!(later >= 7, "{later}");
}

#[test]
fn lost_access_at_disclosure_hides_a_read_and_never_calls_a_change_refused() {
    let (site, proceeding, draft) = site_with_version();
    for fault in [Fault::Deny, Fault::Unavailable, Fault::OtherUser, Fault::OtherDevice, Fault::OtherOwner] {
        site.fault(Phase::Disclosure, fault);
        for (path, body, _) in record_routes(&site, &proceeding, &draft).into_iter().filter(|(p, _, _)| p.ends_with("read") || p.ends_with("export"))
        {
            let answer = site.post(OWNER, path, body);
            if fault == Fault::Unavailable { answer.is(503, "unavailable") } else { answer.is(404, "not_found") }
        }
        for (path, body) in owner_routes(&site, OWNER, &proceeding) {
            let answer = site.post(OWNER, path, body);
            if path.ends_with("create") {
                answer.is(503, "outcome_unknown");
            } else {
                assert!(matches!(answer.status, 403 | 503), "{path}");
            }
        }
    }
    // The creates above were committed, so the list shows them. That is why the reply is "unknown".
    site.clear();
    let list = site.good(OWNER, "documents/list", json!({"owner": OWNER}));
    assert_eq!(list["documents"].as_array().unwrap().len(), 6);
    site.fault(Phase::Disclosure, Fault::Deny);
    let answer = site.save(OWNER, &draft, 2, &good_docx());
    answer.is(503, "outcome_unknown");
    assert!(!answer.body.contains(&draft));
    let apply = record_routes(&site, &proceeding, &draft).into_iter().find(|(p, _, _)| *p == "documents/apply").unwrap().1;
    // A refusal by the store changed nothing, and stays a refusal.
    site.post(OWNER, "documents/apply", apply).is(409, "conflict");
    site.clear();
    assert_eq!(site.docx(OWNER, &draft), good_docx());
}

#[test]
fn an_inactive_licence_stops_changes_but_not_the_way_out() {
    // Criterion 24.
    let (site, proceeding, draft) = site_with_version();
    let before = site.saved();
    let all = || {
        let mut all = record_routes(&site, &proceeding, &draft);
        all.extend(owner_routes(&site, OWNER, &proceeding).into_iter().map(|(path, body)| (path, body, path.ends_with("create"))));
        all
    };
    for (path, body, needed) in all().into_iter().filter(|(_, _, needed)| *needed) {
        site.world().plugin = EXPIRED;
        site.post(OWNER, path, body).is(403, "licence_inactive");
        assert!(needed && site.saved() == before, "{path}");
    }
    let mut free = 0;
    for (path, body, _) in all().into_iter().filter(|(_, _, needed)| !needed) {
        site.good(OWNER, path, body);
        free += 1;
    }
    assert_eq!(free, 12);
}

#[test]
fn one_proceeding_fills_every_document_and_a_later_change_stays_out() {
    // Criterion 26.
    let site = Site::new();
    let proceeding = site.proceeding(OWNER);
    assert_eq!(site.offered.len(), 6);
    let made: Vec<(String, Vec<u8>)> = site
        .offered
        .iter()
        .map(|doc| {
            let id = text(&site.good(OWNER, "documents/create", site.create_body(OWNER, &proceeding, doc))["id"]);
            let docx = site.docx(OWNER, &id);
            (id, docx)
        })
        .collect();
    let mut changed = proceeding_fixture();
    let key = changed.iter().find(|(_, value)| value.is_string()).unwrap().0.clone();
    changed.insert(key, json!(MARKER));
    let saved = site.post(OWNER, "proceedings/save", json!({"id": proceeding, "revision": 1, "values": changed}));
    assert_eq!(saved.json(), json!({"id": proceeding, "revision": 2}));
    for (id, docx) in made {
        let read = site.good(OWNER, "documents/read", json!({"id": id}));
        assert_eq!(STANDARD.decode(text(&read["docx"])).unwrap(), docx);
        assert_eq!(read["proceeding"], Value::Object(proceeding_fixture()));
    }
}

#[test]
fn another_device_gets_the_same_bytes_and_a_second_tab_gets_a_conflict() {
    // Criteria 6 and 7.
    let site = Site::new();
    let (proceeding, draft) = site.draft(OWNER);
    let first = docx_with_text("first tab");
    let second = docx_with_text("second tab");
    let saved = site.save(OWNER, &draft, 1, &first).json();
    assert_eq!((&saved["id"], &saved["revision"]), (&json!(draft), &json!(2)));
    let listed = &site.good(OWNER, "documents/list", json!({"owner": OWNER}))["documents"][0];
    assert_eq!((&saved["versions"], &saved["saved"]), (&listed["versions"], &listed["saved"]));
    assert_eq!((&saved["versions"], saved["saved"].as_array().unwrap().len()), (&json!([1]), 1));
    let before = site.saved();
    site.save(OWNER, &draft, 1, &second).is(409, "conflict");
    assert_eq!(site.saved(), before);
    let export = json!({"id": draft, "revision": 2, "format": "word"});
    for (path, body) in [("documents/read", json!({"id": draft})), ("documents/export", export.clone())] {
        let other = site.post_with(&other_device(OWNER), path, &body).json();
        assert_eq!(STANDARD.decode(text(&other["docx"])).unwrap(), first);
    }
    let export = site.good(OWNER, "documents/export", export);
    let keys: Vec<&String> = export.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["docx", "id", "revision"]);
    let stale = json!({"id": proceeding, "revision": 9, "values": proceeding_fixture()});
    site.post(OWNER, "proceedings/save", stale).is(409, "conflict");
    // The second tab can save after it read the new revision, and the first text stays a version.
    assert_eq!(site.save(OWNER, &draft, 2, &second).status, 200);
    let version = site.good(OWNER, "documents/versions/read", json!({"id": draft, "version": 2}));
    assert_eq!(STANDARD.decode(text(&version["docx"])).unwrap(), first);
    let list = site.good(OWNER, "documents/list", json!({"owner": OWNER}));
    assert_eq!(list["documents"][0]["versions"], json!([2, 1]));
}

#[test]
fn an_export_names_its_revision_and_refuses_another_one() {
    let (site, _, draft) = site_with_version();
    let before = site.saved();
    for format in ["word", "pdf", "share_word", "share_pdf"] {
        let reply = site.good(OWNER, "documents/export", json!({"id": draft, "revision": 2, "format": format}));
        assert_eq!((reply["revision"].as_u64(), reply.get("docx").is_some()), (Some(2), format.ends_with("word")), "{format}");
        for revision in [1, 3] {
            site.post(OWNER, "documents/export", json!({"id": draft, "revision": revision, "format": format})).is(409, "conflict");
        }
    }
    assert_eq!(site.saved(), before);
    let Site { dir, _runtime, .. } = site;
    drop(_runtime);
    let events = make_store(dir.path()).audit_log().unwrap().events;
    let kept = |action| events.iter().filter(|e| e.action == action).map(|e| (e.result, e.revision)).collect::<Vec<_>>();
    for action in [AuditAction::ExportWord, AuditAction::ExportPdf, AuditAction::ShareWord, AuditAction::SharePdf] {
        let found = kept(action);
        assert!(found.iter().any(|(result, revision)| *result == AuditResult::Ok && *revision == Some(2)), "{action:?} {found:?}");
        assert!(found.iter().any(|(result, revision)| *result != AuditResult::Ok && *revision == Some(1)), "{action:?} {found:?}");
    }
}

fn document_xml(docx: &[u8]) -> String {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(docx)).unwrap();
    let mut xml = String::new();
    std::io::Read::read_to_string(&mut zip.by_name("word/document.xml").unwrap(), &mut xml).unwrap();
    xml
}

#[test]
fn a_word_export_has_no_prompts_and_the_saved_draft_keeps_them() {
    let site = Site::new();
    let (_, draft) = site.draft(OWNER);
    let saved = STANDARD.decode(text(&site.good(OWNER, "documents/read", json!({"id": draft}))["docx"])).unwrap();
    assert!(document_xml(&saved).contains("prompt:"));
    assert_eq!(site.save(OWNER, &draft, 1, &docx_with_text("later")).status, 200);
    let export = |body: Value| STANDARD.decode(text(&site.good(OWNER, "documents/export", body)["docx"])).unwrap();
    let version = json!({"id": draft, "revision": 1, "version": true, "format": "word"});
    let word = export(version.clone());
    assert!(!document_xml(&word).contains("prompt:") && document_xml(&word).contains("part:"));
    // A file without a prompt leaves as it is.
    assert_eq!(export(json!({"id": draft, "revision": 2, "format": "word"})), docx_with_text("later"));
    let kept = site.good(OWNER, "documents/versions/read", json!({"id": draft, "version": 1}));
    assert_eq!(STANDARD.decode(text(&kept["docx"])).unwrap(), saved);
    site.post(OWNER, "documents/export", json!({"id": draft, "revision": 7, "version": true, "format": "word"})).is(404, "not_found");
    site.post(PERSON, "documents/export", version).is(404, "not_found");
}

#[test]
fn text_that_lost_a_conflict_becomes_a_new_draft_of_the_same_owner() {
    let site = Site::new();
    let (_, draft) = site.draft(OWNER);
    let theirs = docx_with_text("theirs");
    let mine = docx_with_text("mine");
    assert_eq!(site.save(OWNER, &draft, 1, &theirs).status, 200);
    site.save(OWNER, &draft, 1, &mine).is(409, "conflict");
    let body = json!({"id": draft, "revision": 1, "docx": STANDARD.encode(&mine)});
    site.post(PERSON, "documents/copy", body.clone()).is(404, "not_found");
    site.world().plugin = EXPIRED;
    site.post(OWNER, "documents/copy", body.clone()).is(403, "licence_inactive");
    site.clear();
    site.world().draft_links.insert((PERSON.to_owned(), OWNER.to_owned()));
    let copy = text(&site.good(PERSON, "documents/copy", body)["id"]);
    assert_eq!((site.docx(OWNER, &draft), site.docx(OWNER, &copy)), (theirs, mine));
    let read = |id: &str| site.good(OWNER, "documents/read", json!({"id": id}));
    let (first, second) = (read(&draft), read(&copy));
    for name in ["proceeding", "details", "kept"] {
        assert_eq!(first[name], second[name], "{name}");
    }
    assert_eq!((&second["document"]["owner"], &second["document"]["revision"]), (&json!(OWNER), &json!(1)));
    for revision in [0, 3] {
        let body = json!({"id": draft, "revision": revision, "docx": STANDARD.encode(good_docx())});
        site.post(OWNER, "documents/copy", body).is(404, "not_found");
    }
}

#[test]
fn a_list_names_each_draft_and_proceeding() {
    let site = Site::new();
    let (proceeding, _) = site.draft(OWNER);
    let values = proceeding_fixture();
    let first = values["first_parties"][0].as_str().unwrap();
    let documents = site.good(OWNER, "documents/list", json!({"owner": OWNER}));
    let proceedings = site.good(OWNER, "proceedings/list", json!({"owner": OWNER}));
    for entry in [&documents["documents"][0], &proceedings["proceedings"][0]] {
        assert!(text(&entry["title"]).starts_with(first), "{entry}");
        assert_eq!(entry["court_file_number"], values["court_file_number"]);
    }
    assert_eq!(documents["documents"][0]["incomplete"], json!(false));
    let mut less = values.clone();
    less.remove("court_name");
    let body = json!({"id": proceeding, "revision": 1, "values": less});
    assert_eq!(site.post(OWNER, "proceedings/save", body).status, 200);
    let body = site.create_body(OWNER, &proceeding, &site.offered[0]);
    let id = text(&site.good(OWNER, "documents/create", body)["id"]);
    assert_eq!(site.good(OWNER, "documents/read", json!({"id": id}))["document"]["incomplete"], json!(true));
}

#[test]
fn bad_files_are_refused_and_the_draft_stays() {
    // Criterion 23.
    let site = Site::new();
    let (_, draft) = site.draft(OWNER);
    let before = site.saved();
    let macros = {
        let types = String::from_utf8(CT.to_vec()).unwrap().replace(
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
            "application/vnd.ms-word.document.macroEnabled.main+xml",
        );
        zip_bytes(&[("[Content_Types].xml", types.into_bytes()), ("word/document.xml", b"<x/>".to_vec()), ("word/vbaProject.bin", vec![0; 9])])
    };
    let expanding = zip_bytes(&[("[Content_Types].xml", CT.to_vec()), ("word/document.xml", vec![b' '; 40 * 1024 * 1024])]);
    let limit = linchpin_draft_service::MAX_DOCX_BYTES;
    // The largest allowed file reaches the file check; the route limit does not cut it off.
    for (file, name) in
        [(b"%PDF-1.7".to_vec(), "pdf"), (macros, "macros"), (expanding, "expanding"), (vec![7; limit], "largest"), (vec![7; limit + 1], "over")]
    {
        let answer = site.save(OWNER, &draft, 1, &file);
        answer.is(422, "refused");
        assert!(answer.json()["error"]["reason"].is_string(), "{name}");
    }
    // One byte too many. With more, the service can answer and close while the client still sends.
    let request = |docx: &str| json!({"id": draft, "revision": 1, "kind": "manual", "docx": docx});
    let route_limit = limit.div_ceil(3) * 4 + linchpin_draft_service::MAX_SOURCES_BYTES + 1024;
    let fill = route_limit - request("").to_string().len();
    site.post(OWNER, "documents/save", request(&"A".repeat(fill + 1))).is(413, "too_large");
    assert_ne!(site.post(OWNER, "documents/save", request(&"A".repeat(fill))).status, 413);
    assert_eq!(site.saved(), before);
}

#[test]
fn damaged_content_is_reported_and_a_damaged_record_is_only_counted() {
    let site = Site::new();
    let (_, draft) = site.draft(OWNER);
    let state = site.dir.path().join("state");
    let content = std::fs::read_dir(state.join("contents")).unwrap().next().unwrap().unwrap().path();
    let good = std::fs::read(&content).unwrap();
    std::fs::write(&content, b"broken").unwrap();
    site.post(OWNER, "documents/read", json!({"id": draft})).is(500, "damaged");
    std::fs::write(&content, good).unwrap();
    std::fs::write(state.join("drafts").join(format!("{draft}.meta")), b"broken").unwrap();
    let list = site.good(OWNER2, "documents/list", json!({"owner": OWNER2}));
    assert_eq!(list, json!({"documents": [], "damaged": 1, "unavailable": 0}));
    site.post(OWNER2, "documents/read", json!({"id": draft})).is(404, "not_found");
}

/// Runs in a child process, so that everything it logs can be read.
fn marker_flow() {
    linchpin_draft_service::http::log_panics_without_text();
    let site = Site::new();
    let mut values = proceeding_fixture();
    let key = values.iter().find(|(_, value)| value.is_string()).unwrap().0.clone();
    values.insert(key, json!(MARKER));
    let proceeding = text(&site.good(OWNER, "proceedings/create", json!({"owner": OWNER, "values": values}))["id"]);
    let draft = text(&site.good(OWNER, "documents/create", site.create_body(OWNER, &proceeding, &site.offered[0]))["id"]);
    let named = zip_bytes(&[
        ("[Content_Types].xml", CT.to_vec()),
        ("word/document.xml", b"<x/>".to_vec()),
        (&format!("word/{MARKER}.bin"), MARKER.as_bytes().to_vec()),
    ]);
    let mut wrong = values.clone();
    wrong.insert(MARKER.to_owned(), json!(MARKER));
    let doc = &site.offered[0];
    let errors = [
        site.save(OWNER, &draft, 1, &named),
        site.save(OWNER, &draft, 1, MARKER.as_bytes()),
        site.save(OWNER, &draft, 7, &docx_with_text(MARKER)),
        site.post(OWNER, "proceedings/save", json!({"id": proceeding, "revision": 1, "values": wrong})),
        site.post(OWNER, "proceedings/save", json!({"id": proceeding, "revision": 1, "values": values, MARKER: MARKER})),
        site.post(OWNER, "documents/list", json!({"owner": MARKER})),
        site.post(
            OWNER,
            "documents/create",
            json!({"owner": OWNER, "proceeding": proceeding, "template": MARKER, "details": {MARKER: MARKER}, "kept": [MARKER]}),
        ),
        site.post(
            OWNER,
            "documents/apply",
            json!({"id": draft, "revision": 1, "proceeding": wrong, "details": details_for(doc), "kept": kept_for(doc)}),
        ),
    ];
    assert_eq!(site.save(OWNER, &draft, 1, &docx_with_text(MARKER)).status, 200);
    site.fault(Phase::Disclosure, Fault::Deny);
    let lost = site.save(OWNER, &draft, 2, &docx_with_text(MARKER));
    lost.is(503, "outcome_unknown");
    site.clear();
    site.world().plugin = None;
    let refused = site.save(OWNER, &draft, 3, &docx_with_text(MARKER));
    site.clear();
    for answer in errors.iter().chain([&lost, &refused]) {
        assert!(answer.status >= 400);
        for secret in [MARKER, &token(OWNER), OWNER, &draft, &proceeding] {
            assert!(!format!("{answer:?}").contains(secret), "status {}", answer.status);
        }
    }
    // File names on the disk and all bytes there, before the audit events are opened below.
    for (path, bytes) in snapshot(site.dir.path()) {
        assert!(!path.to_string_lossy().contains(MARKER));
        assert!(!bytes.windows(MARKER.len()).any(|part| part == MARKER.as_bytes()));
    }
    assert!(!format!("{:?}", site.world().calls).contains(MARKER));
    let Site { dir, _runtime, .. } = site;
    drop(_runtime);
    // The store lock ends with the server.
    let store = make_store(dir.path());
    let events = store.audit_log().unwrap();
    assert!(!events.events.is_empty());
    assert!(!format!("{events:?}").contains(MARKER));
    eprintln!("flow finished {draft} {proceeding}");
}

#[test]
fn marker_text_is_in_no_log_error_url_or_audit_event() {
    // Criterion 2.
    if std::env::var_os("DRAFT_MARKER_FLOW").is_some() {
        return marker_flow();
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "http::marker_text_is_in_no_log_error_url_or_audit_event", "--nocapture"])
        .env("DRAFT_MARKER_FLOW", "1")
        .output()
        .unwrap();
    let logged = String::from_utf8([output.stdout, output.stderr].concat()).unwrap();
    assert!(output.status.success(), "{logged}");
    // The log was captured: the fixed lines are there, and nothing of the request.
    assert!(logged.contains("the reply was not permitted") && logged.contains("the plugin service gave no valid answer"));
    let finished = logged.lines().find(|line| line.contains("flow finished")).unwrap().to_owned();
    let rest = logged.replace(&finished, "");
    let ids = finished.split_whitespace().rev().take(2);
    for secret in ids.chain([MARKER, OWNER]) {
        assert!(!rest.contains(secret), "{rest}");
    }
}

#[test]
fn waiting_uploads_are_bounded_and_do_not_stop_small_requests() {
    let site = Site::new();
    let (_, draft) = site.draft(OWNER);
    let stalled: Vec<TcpStream> = (0..MAX_LARGE_REQUESTS)
        .map(|_| {
            let mut stream = TcpStream::connect(site.address).unwrap();
            write!(
                stream,
                "POST /staff/v1/documents/save HTTP/1.1\r\nhost: x\r\nauthorization: Bearer {}\r\ncontent-type: application/json\r\ncontent-length: 5000000\r\n\r\n{{",
                token(OWNER)
            )
            .unwrap();
            stream
        })
        .collect();
    std::thread::sleep(std::time::Duration::from_millis(300));
    site.good(OWNER, "documents/list", json!({"owner": OWNER}));
    site.post(OWNER, "documents/read", json!({"id": draft})).is(503, "unavailable");
    drop(stalled);
    site.good(OWNER, "documents/read", json!({"id": draft}));
}

/// One fixed HTTP reply per connection. Returns the origin and the requests it got.
fn fixed_replies(replies: Vec<(u16, &'static str)>) -> (String, std::thread::JoinHandle<Vec<String>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let worker = std::thread::spawn(move || {
        let mut seen = Vec::new();
        for (status, body) in replies {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut part = [0u8; 4096];
            while !request.ends_with(b"}") {
                let n = stream.read(&mut part).unwrap();
                assert!(n > 0);
                request.extend_from_slice(&part[..n]);
            }
            write!(
                stream,
                "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\nlocation: /other\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            seen.push(String::from_utf8(request).unwrap());
        }
        seen
    });
    (origin, worker)
}

#[test]
fn only_an_exact_plugin_answer_gives_access() {
    let cases = [
        (200, r#"{"access":true,"licence":"active"}"#, ACTIVE),
        (200, r#"{"access":true,"licence":"expired"}"#, EXPIRED),
        (200, r#"{"access":true,"licence":"unverifiable"}"#, EXPIRED),
        (200, r#"{"access":true,"licence":"Active"}"#, EXPIRED),
        (200, r#"{"access":true,"licence":null}"#, EXPIRED),
        (200, r#"{"access":true,"licence":["active"]}"#, EXPIRED),
        (200, r#"{"access":true}"#, EXPIRED),
        (200, r#"{"access":false,"licence":"active"}"#, NO_ACCESS),
        (200, r#"{"access":"true","licence":"active"}"#, None),
        (200, r#"{"licence":"active"}"#, None),
        (200, r#"{"access":true,"licence":"active","more":1}"#, None),
        (200, "no json", None),
        (201, r#"{"access":true,"licence":"active"}"#, None),
        (302, r#"{"access":true,"licence":"active"}"#, None),
        (403, r#"{"access":true,"licence":"active"}"#, None),
        (503, r#"{"access":true,"licence":"active"}"#, None),
    ];
    let (origin, worker) = fixed_replies(cases.iter().map(|(status, body, _)| (*status, *body)).collect());
    let plugins = PluginService::new(&origin, Secret::from_string("7".repeat(64)));
    for (status, body, expected) in cases {
        assert_eq!(plugins.access(&pid(PERSON)), expected, "{status} {body}");
    }
    for request in worker.join().unwrap() {
        assert!(request.starts_with("POST /service/v1/apps/draft/access HTTP/1.1\r\n"));
        assert!(request.to_lowercase().contains(&format!("authorization: bearer {}", "7".repeat(64))));
        assert!(request.ends_with(&format!("{{\"staff\":\"{PERSON}\"}}")));
    }
    // Nothing listens there now.
    assert_eq!(plugins.access(&pid(PERSON)), None);
}

// ---- the program ----

fn program(dir: &Path, change: impl FnOnce(&mut Value)) -> std::process::Command {
    let secret = dir.join("credential");
    std::fs::write(&secret, format!("{}\n", "7".repeat(64))).unwrap();
    let mut config = json!({
        "listen": "127.0.0.1:0", "state_dir": dir.join("state"), "auth_origin": "https://127.0.0.1:1",
        "auth_installation_id": "lpa_00000000000000000000000000000001", "product_installation_id": INSTALLATION,
        "auth_credential_file": secret, "plugins_origin": "http://127.0.0.1:1", "plugins_credential_file": secret,
    });
    change(&mut config);
    let path = dir.join("config.json");
    std::fs::write(&path, config.to_string()).unwrap();
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_linchpin-draft-service"));
    command.arg(path).stderr(std::process::Stdio::piped());
    command
}

#[test]
fn the_program_refuses_a_bad_config_or_store_with_a_clear_line() {
    type Change = fn(&mut Value);
    let cases: [(Change, &str); 7] = [
        (|c| c["listen"] = json!("0.0.0.0:0"), "listen is not a loopback address"),
        (|c| c["plugins_origin"] = json!("http://192.0.2.1:80"), "plugins_origin is not a loopback origin"),
        (|c| c["plugins_origin"] = json!("http://localhost:80"), "plugins_origin is not a loopback origin"),
        (|c| c["more"] = json!(MARKER), "the file is not valid"),
        (|c| c["auth_origin"] = json!("http://127.0.0.1:1"), "auth_origin"),
        (|c| c["auth_credential_file"] = c["state_dir"].clone(), "auth_credential_file"),
        (|c| c["auth_installation_id"] = json!(MARKER), "auth settings"),
    ];
    for (change, expected) in cases {
        let dir = tempfile::tempdir().unwrap();
        let output = program(dir.path(), change).output().unwrap();
        let logged = String::from_utf8(output.stderr).unwrap();
        assert!(!output.status.success() && logged.contains(expected), "{expected}: {logged}");
        assert!(!logged.contains(MARKER) && !dir.path().join("state").exists());
    }
    // A store with records but no key.
    let dir = tempfile::tempdir().unwrap();
    make_proc(&mut make_store(dir.path()), OWNER);
    std::fs::remove_file(dir.path().join("state/key")).unwrap();
    let output = program(dir.path(), |_| {}).output().unwrap();
    assert!(!output.status.success());
    assert_eq!(String::from_utf8(output.stderr).unwrap(), "Draft service stopped: store: key missing\n");
}

#[test]
fn the_program_serves_and_refuses_when_auth_is_down() {
    let dir = tempfile::tempdir().unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut child = program(dir.path(), |c| c["listen"] = json!(format!("127.0.0.1:{port}"))).spawn().unwrap();
    let ready = (0..200).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(100));
        TcpStream::connect(("127.0.0.1", port)).is_ok()
    });
    let answer = ready.then(|| {
        let request = ureq::http::Request::post(format!("http://127.0.0.1:{port}/staff/v1/proceedings/create"))
            .header("authorization", format!("Bearer {}", token(OWNER)))
            .header("content-type", "application/json");
        send(request, &json!({"owner": OWNER, "values": {"x": MARKER}}).to_string())
    });
    child.kill().unwrap();
    let logged = String::from_utf8(child.wait_with_output().unwrap().stderr).unwrap();
    answer.expect("the program did not listen").is(503, "unavailable");
    assert_eq!(logged, "draft: auth gave no valid answer\n");
}

/// ADR 0026: the source of a citation stays with the text that has its link, and leaves with it.
#[test]
fn a_source_goes_with_its_link() {
    let site = Site::new();
    let (_, id) = site.draft(OWNER);
    let cited = |urls: &[&str]| {
        let links: String = urls
            .iter()
            .enumerate()
            .map(|(i, url)| {
                let kind = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink";
                format!("<Relationship Id=\"r{i}\" Type=\"{kind}\" Target=\"{}\" TargetMode=\"External\"/>", url.replace('&', "&amp;"))
            })
            .collect();
        let rels = format!("<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{links}</Relationships>");
        let body = b"<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body><w:p/></w:body></w:document>";
        STANDARD.encode(zip_bytes(&[
            ("[Content_Types].xml", CT.to_vec()),
            ("word/document.xml", body.to_vec()),
            ("word/_rels/document.xml.rels", rels.into_bytes()),
        ]))
    };
    let source = |url: &str| json!({"name": "Synthetic <source>", "url": url, "fetched_at": "2026-12-26T10:00:00Z"});
    let save = |revision: u64, urls: &[&str], sources: Value| json!({"id": id, "revision": revision, "kind": "manual", "docx": cited(urls), "sources": sources});
    let (one, two) = ("https://www.example.org/a?b=1&c=2", "https://www.example.org/two");
    assert_eq!(site.good(OWNER, "documents/read", json!({"id": id}))["sources"], json!([]));

    // Only a source with a link in the text is kept.
    let saved = site.good(OWNER, "documents/save", save(1, &[one], json!([source(one), source(two)])));
    assert_eq!(saved["sources"], json!([source(one)]));
    // A later save does not need to repeat it.
    let saved = site.good(OWNER, "documents/save", save(2, &[one, two], json!([source(two)])));
    assert_eq!(saved["sources"], json!([source(two), source(one)]));
    assert_eq!(site.good(OWNER, "documents/read", json!({"id": id}))["sources"], saved["sources"]);
    // Undo removes the link, and so the source.
    assert_eq!(site.good(OWNER, "documents/save", save(3, &[two], json!([source(one)])))["sources"], json!([source(two)]));
    // The earlier version keeps its own, and Restore brings it back.
    assert_eq!(site.good(OWNER, "documents/versions/read", json!({"id": id, "version": 2}))["sources"], json!([source(one)]));
    site.good(OWNER, "documents/versions/restore", json!({"id": id, "revision": 4, "version": 2}));
    assert_eq!(site.good(OWNER, "documents/read", json!({"id": id}))["sources"], json!([source(one)]));
    // A copy has the sources of its own text.
    let copy = site.good(OWNER, "documents/copy", json!({"id": id, "revision": 5, "docx": cited(&[one, two]), "sources": [source(two)]}));
    assert_eq!(site.good(OWNER, "documents/read", json!({"id": copy["id"]}))["sources"], json!([source(two), source(one)]));

    // A wrong source changes nothing.
    let long = format!("https://www.example.org/{}", "x".repeat(2048));
    for bad in ["http://www.example.org/a", "javascript:alert(1)", "", "https://www.example.org/\n", &long] {
        site.post(OWNER, "documents/save", save(5, &[one], json!([source(bad)]))).is(422, "refused");
    }
    let mut unknown = source(one);
    unknown["text"] = json!("x");
    for bad in [unknown, json!({"name": "A", "url": one, "fetched_at": "yesterday"}), json!({"name": "A", "url": one})] {
        site.post(OWNER, "documents/save", save(5, &[one], json!([bad]))).is(400, "invalid_input");
    }
    let many: Vec<String> = (0..101).map(|n| format!("https://www.example.org/{n}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    let all: Vec<Value> = many.iter().map(|url| source(url)).collect();
    site.post(OWNER, "documents/save", save(5, &many, json!(all))).is(422, "refused");
    site.good(OWNER, "documents/save", save(5, &many[..100], json!(all[..100])));
}

#[test]
fn a_document_starts_without_a_proceeding_and_gets_one_later() {
    let site = Site::new();
    let doc = &site.offered[0];
    let create = |owner: &str| json!({"owner": owner, "proceeding": null, "template": doc.template.slug, "details": {}, "kept": []});
    // Without a proceeding, only Auth's answer for the owner protects the create.
    site.post(PERSON, "documents/create", create(OWNER)).is(403, "not_authorized");
    let id = text(&site.good(OWNER, "documents/create", create(OWNER))["id"]);
    let listed = |site: &Site| site.good(OWNER, "documents/list", json!({"owner": OWNER}))["documents"][0].clone();
    assert_eq!(listed(&site)["linked_proceeding"], Value::Null);
    assert!(listed(&site)["missing"].as_u64().unwrap() > 0);

    let proceeding = site.proceeding(OWNER);
    let link = json!({"id": proceeding, "revision": 1});
    let mut apply = json!({"id": id, "revision": 1, "linked_proceeding": link, "details": {}, "kept": []});
    // With neither the values nor a proceeding, the document keeps what it has.
    let own = json!({"id": id, "revision": 1, "details": {}, "kept": []});
    apply["revision"] = json!(site.good(OWNER, "documents/apply", own)["revision"]);
    assert_eq!(listed(&site)["linked_proceeding"], Value::Null);
    let mut both = apply.clone();
    both["proceeding"] = json!(proceeding_fixture());
    site.post(OWNER, "documents/apply", both).is(400, "invalid_input");
    apply["revision"] = json!(site.good(OWNER, "documents/apply", apply.clone())["revision"]);
    assert_eq!(listed(&site)["linked_proceeding"], json!({"id": proceeding, "revision": 1, "current": 1}));

    site.good(OWNER, "proceedings/save", json!({"id": proceeding, "revision": 1, "values": proceeding_fixture()}));
    assert_eq!(listed(&site)["linked_proceeding"]["current"], 2);
    site.post(OWNER, "documents/apply", apply).is(409, "conflict");
    site.good(OWNER, "documents/keep-values", json!({"id": id, "revision": 3, "linked_proceeding": {"id": proceeding, "revision": 2}}));
    assert_eq!(listed(&site)["linked_proceeding"], json!({"id": proceeding, "revision": 2, "current": 2}));
}

#[test]
fn a_linked_person_cannot_put_a_document_in_the_proceeding_of_another_owner() {
    let site = Site::new();
    let (_, draft) = site.draft(OWNER);
    for owner in [OWNER, OWNER2] {
        site.world().draft_links.insert((PERSON.to_owned(), owner.to_owned()));
    }
    let other = json!({"id": site.proceeding(OWNER2), "revision": 1});
    let before = site.saved();
    let apply = json!({"id": draft, "revision": 1, "linked_proceeding": other, "details": {}, "kept": []});
    site.post(PERSON, "documents/apply", apply).is(404, "not_found");
    site.post(PERSON, "documents/keep-values", json!({"id": draft, "revision": 1, "linked_proceeding": other})).is(404, "not_found");
    assert_eq!(site.saved(), before);
}

#[test]
fn reviewed_proposal_appends_once_to_the_authorized_saved_revision() {
    use std::collections::BTreeMap;
    use std::io::Read;

    fn parts(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut result = BTreeMap::new();
        for index in 0..zip.len() {
            let mut entry = zip.by_index(index).unwrap();
            let name = entry.name().unwrap().into_owned();
            let mut data = Vec::new();
            entry.read_to_end(&mut data).unwrap();
            result.insert(name, data);
        }
        result
    }

    let site = Site::new();
    let (_, id) = site.draft(OWNER);
    let before = site.docx(OWNER, &id);
    let request = json!({"id": id, "revision": 1, "text": "Reviewed <proposal> & one\nSecond line"});
    site.post(PERSON, "documents/append-proposal", request.clone()).is(404, "not_found");
    let response = site.good(OWNER, "documents/append-proposal", request.clone());
    assert_eq!(response["revision"], 2);
    let after = site.docx(OWNER, &id);
    let (mut first, mut next) = (parts(&before), parts(&after));
    let original = String::from_utf8(first.remove("word/document.xml").unwrap()).unwrap();
    let updated = String::from_utf8(next.remove("word/document.xml").unwrap()).unwrap();
    assert_eq!(first, next, "every other DOCX part stays unchanged");
    let added = concat!(
        "<w:p><w:r><w:t xml:space=\"preserve\">Reviewed &lt;proposal&gt; &amp; one</w:t></w:r></w:p>",
        "<w:p><w:r><w:t xml:space=\"preserve\">Second line</w:t></w:r></w:p>"
    );
    assert!(updated.contains(added));
    assert_eq!(updated.replacen(added, "", 1), original, "original document XML stays unchanged");
    site.post(OWNER, "documents/append-proposal", request).is(409, "conflict");
    assert_eq!(site.docx(OWNER, &id), after, "a replay cannot append twice");
    let invalid = site.post(OWNER, "documents/append-proposal", json!({"id": id, "revision": 2, "text": "bad\u{0001}private-marker"}));
    invalid.is(422, "refused");
    assert!(!invalid.body.contains("private-marker"));
    assert_eq!(site.docx(OWNER, &id), after);
}
