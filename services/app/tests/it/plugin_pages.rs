//! Staff plugin pages against the real plugin service, in one process.
//! The backend is synthetic and records each request that it gets. No network.

use super::plugins::real::InProcess;
use super::plugins::{ADA, DELEGATED, Directory, Exchange, KEY, Seen, encode, hidden, logs, send};
use super::*;
use linchpin_app::plugins::{PluginExchange, PluginForward, Upstream};
use linchpin_app::router::PluginState;
use linchpin_app::share::{ForwardError, Method, Reply};
use linchpin_auth_client::admission::{Phase, PluginOperation};
use linchpin_auth_client::entitlement::ModuleId;
use linchpin_plugin_contract::sha256_hex;
use linchpin_plugins_service::{Boundary, Failure, Outcome};
use serde_json::{Value, json};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

const PACKAGE: &str = "firm.demo";
pub(super) const PAGE: &str = "/app/plugins/firm.demo";
pub(super) const ADMIN: &str = "/app/admin/plugins/packages/firm.demo";
pub(super) const DESTINATION: &str = "https://demo.internal.example/v1/action";
/// The staff token is not the management token, so a mix-up fails.
const STAFF: &str = "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd";
const PRIVATE: &str = "synthetic-private-input";

pub(super) fn manifest() -> Value {
    let court = json!([{"id": "onca", "label": "Court <i>of Appeal</i>"}, {"id": "onsc", "label": "Superior Court"}]);
    json!({
        "schema": 2, "id": PACKAGE, "version": "1.0.0", "label": "Demo <b>plugin</b>", "apps": ["plugins"], "service": "firm-demo",
        "pane": [
            {"type": "text", "id": "query", "label": "Query <u>text</u>"},
            {"type": "choice", "id": "court", "label": "Court", "options": court},
            {"type": "rows", "id": "parties", "label": "Parties", "max_rows": 3, "fields": [
                {"type": "text", "id": "name", "label": "Name"}, {"type": "choice", "id": "court", "label": "Party court", "options": court}]},
            {"type": "button", "label": "Find", "action": "find"},
            {"type": "status", "label": "Find result", "action": "find"},
            {"type": "button", "label": "File", "action": "file"}
        ],
        "actions": [
            {"id": "find", "operation": "demo.find", "inputs": ["query"], "effect": "read", "result": "card/v1"},
            {"id": "file", "operation": "demo.file", "inputs": ["query", "court", "parties"], "effect": "write", "result": "status/v1"}
        ],
        "backend": {"type": "existing", "secrets": [{"id": "api_key", "label": "Demo key", "required": true}]},
        "link_hosts": ["www.example.org"]
    })
}

fn card() -> Value {
    json!({"version": 2, "result": {
        "type": "card/v1", "title": "Title <script>alert(1)</script>",
        "fields": [{"label": "Court <b>", "value": "<img src=x onerror=alert(1)>"}],
        "sections": [{"label": "Cases <b>", "truncated": true, "items": [
            {"text": "Approved & good", "url": "https://www.example.org/case?a=1&b=\"2"},
            {"text": "<a href=\"https://evil.example\">markup</a>"},
            {"text": "wrong host", "url": "https://evil.example/one"},
            {"text": "not https", "url": "http://www.example.org/two"},
            {"text": "script", "url": "javascript:alert(3)"},
            {"text": "userinfo", "url": "https://www.example.org@evil.example/four"},
            {"text": "suffix", "url": "https://www.example.org.evil.example/five"}
        ]}],
        "source": {"name": "Demo <i>source</i>", "operation": "demo.find", "fetched_at": "2026-12-23T10:00:00Z"}
    }})
}

fn accepted() -> Value {
    json!({"version": 2, "result": {"type": "status/v1", "status": "accepted"}})
}

pub(super) struct Backend {
    /// Auth accepts the administrator for changes, not only for reads.
    manage: AtomicBool,
    active: AtomicBool,
    pub(super) destination: Mutex<Option<&'static str>>,
    /// `None` is a lost answer.
    reply: Mutex<Option<(u16, String)>>,
    requests: Mutex<Vec<String>>,
}

impl Backend {
    pub(super) fn answer(&self, status: u16, body: &Value) {
        *self.reply.lock().unwrap() = Some((status, body.to_string()));
    }
    pub(super) fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}

struct Firm(Arc<Backend>, Option<Arc<linchpin_plugins_service::receipt::ReceiptFile>>);
impl Boundary for Firm {
    fn authenticate(&self, bearer: &str, operation: PluginOperation, _: Phase) -> Outcome<String> {
        match (operation, bearer) {
            (PluginOperation::Manage, DELEGATED) if !self.0.manage.load(SeqCst) => Err(Failure::Denied),
            (PluginOperation::Manage | PluginOperation::Inspect, DELEGATED) => Ok("administrator".into()),
            (PluginOperation::List | PluginOperation::Run, STAFF) => Ok(ADA.into()),
            _ => Err(Failure::Denied),
        }
    }
    fn install_receipt(&self, _: ModuleId, raw: &str) -> Outcome<()> {
        self.1.as_ref().ok_or(Failure::Unavailable)?.install(raw)
    }
    fn require_active_module(&self, _: ModuleId) -> Outcome<()> {
        if let Some(receipt) = &self.1 {
            return receipt.require_active();
        }
        if self.0.active.load(SeqCst) { Ok(()) } else { Err(Failure::Inactive) }
    }
    fn destination(&self, package: &str) -> Option<&str> {
        match package {
            PACKAGE | "firm.canlii" | "firm.legalx" => *self.0.destination.lock().unwrap(),
            _ => None,
        }
    }
    fn healthy(&self, _: &str) -> Outcome<()> {
        Ok(())
    }
    fn post(&self, package: &str, body: &[u8]) -> Outcome<(u16, Vec<u8>)> {
        self.0.requests.lock().unwrap().push(String::from_utf8(body.to_vec()).unwrap());
        if matches!(package, "firm.canlii" | "firm.legalx") {
            let request: Value = serde_json::from_slice(body).unwrap();
            let mut answer = super::draft::research_card();
            let card = &mut answer["result"];
            card["source"]["operation"] = request["operation"].clone();
            card["sections"][0]["items"][0]["url"] = json!("https://www.canlii.org/en/synthetic");
            card["sections"][1]["truncated"] = json!(true);
            return Ok((200, answer.to_string().into_bytes()));
        }
        self.0.reply.lock().unwrap().clone().map(|(status, body)| (status, body.into_bytes())).ok_or(Failure::Unavailable)
    }
}

struct StaffExchange;
impl PluginExchange for StaffExchange {
    fn delegate(&self, session: Secret) -> AuthResult<Secret> {
        assert_eq!(session.expose(), SESSION);
        Ok(Secret::from_string(STAFF.into()))
    }
}

/// What happens to an action's reply between the service and the app.
type Tamper = fn(Reply) -> Result<Reply, ForwardError>;
type ReplyHook = Box<dyn Fn(Reply) -> Result<Reply, ForwardError> + Send>;

/// Records the app's requests to the service, and can change a reply to a POST below `/actions/`.
pub(super) struct Wire {
    service: InProcess,
    calls: Mutex<Vec<(Method, String)>>,
    tamper: Mutex<Option<ReplyHook>>,
    /// The page's manifest request gets this old answer.
    old_view: Mutex<Option<Vec<u8>>>,
}
impl PluginForward for Wire {
    fn forward(&self, request: Upstream) -> Result<Reply, ForwardError> {
        self.calls.lock().unwrap().push((request.method, request.path.clone()));
        let action = request.path.contains("/actions/");
        if let Some(body) = self.old_view.lock().unwrap().clone().filter(|_| request.path == "/staff/v1/plugins/firm.demo") {
            return Ok(Reply { status: 200, body });
        }
        let reply = self.service.forward(request)?;
        match self.tamper.lock().unwrap().as_ref() {
            Some(tamper) if action => tamper(reply),
            _ => Ok(reply),
        }
    }
}

pub(super) struct Desk {
    _dir: tempfile::TempDir,
    pub(super) backend: Arc<Backend>,
    pub(super) wire: Arc<Wire>,
}

impl Desk {
    /// A firm with the demo plugin installed by its administrator, a saved key and access for the staff member.
    async fn ready() -> Self {
        Self::ready_with(&manifest()).await
    }

    pub(super) async fn ready_with(manifest: &Value) -> Self {
        let desk = Self::empty();
        desk.enable(PACKAGE, &manifest.to_string()).await;
        desk
    }

    pub(super) async fn enable(&self, package: &str, raw: &str) {
        let admin = format!("/app/admin/plugins/packages/{package}");
        self.install_raw(&admin, raw).await;
        assert_eq!(self.admin(&format!("{admin}/keys/api_key"), &format!("value={KEY}")).await.status, StatusCode::OK);
        assert_eq!(self.admin(&format!("{admin}/access"), &format!("staff={ADA}&allow=true")).await.status, StatusCode::OK);
    }

    pub(super) fn empty() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let backend = Arc::new(Backend {
            active: AtomicBool::new(true),
            manage: AtomicBool::new(true),
            destination: Mutex::new(Some(DESTINATION)),
            reply: Mutex::new(Some((200, card().to_string()))),
            requests: Mutex::default(),
        });
        let service = linchpin_plugins_service::Service::open(&dir.path().join("plugins.sqlite"), Firm(backend.clone(), None)).unwrap();
        let service = InProcess(linchpin_plugins_service::routes(Arc::new(service)), tokio::runtime::Handle::current());
        Self { _dir: dir, backend, wire: Arc::new(Wire { service, calls: Mutex::default(), tamper: Mutex::default(), old_view: Mutex::default() }) }
    }

    pub(super) fn state(&self, mut state: AppState) -> AppState {
        state.plugins = Some(Arc::new(PluginState {
            catalogue: None,
            not_activated: Default::default(),
            exchange: Arc::new(Exchange),
            staff: Some(Arc::new(StaffExchange)),
            forward: self.wire.clone(),
        }));
        state.members = Some(Arc::new(Directory));
        state
    }

    async fn install(&self, manifest: &Value) {
        self.install_raw(ADMIN, &manifest.to_string()).await;
    }

    async fn install_raw(&self, admin: &str, raw: &str) {
        let version = format!("{admin}/versions/{}", sha256_hex(raw.as_bytes()));
        assert_eq!(self.admin("/app/admin/plugins/upload", &format!("manifest={}", encode(raw))).await.status, StatusCode::SEE_OTHER);
        let review = send(self.state(make_state(true)), "GET", &version, "", None).await.body;
        let form = format!("confirm={}&destination={}", encode(&hidden(&review, "confirm")), encode(DESTINATION));
        assert_eq!(self.admin(&format!("{version}/install"), &form).await.status, StatusCode::OK);
    }

    pub(super) async fn admin(&self, uri: &str, body: &str) -> Seen {
        send(self.state(make_state(true)), "POST", uri, body, Some(&format!("https://{HOST}"))).await
    }

    async fn get(&self, uri: &str) -> Seen {
        send(self.state(make_staff_state()), "GET", uri, "", None).await
    }

    async fn post(&self, body: &str) -> Seen {
        send(self.state(make_staff_state()), "POST", PAGE, body, Some(&format!("https://{HOST}"))).await
    }

    /// Submits the form of the open plugin page with these fields.
    async fn submit(&self, fields: &[(&str, &str)]) -> Seen {
        let revision = hidden(&self.get(PAGE).await.body, "revision");
        self.post(&form(&[&[("revision", revision.as_str())], fields].concat())).await
    }

    pub(super) fn action_count(&self) -> usize {
        self.wire.calls.lock().unwrap().iter().filter(|(_, path)| path.contains("/actions/")).count()
    }

    pub(super) fn tamper(&self, tamper: impl Fn(Reply) -> Result<Reply, ForwardError> + Send + 'static) {
        *self.wire.tamper.lock().unwrap() = Some(Box::new(tamper));
    }
}

fn form(fields: &[(&str, &str)]) -> String {
    fields.iter().map(|(name, value)| format!("{}={}", encode(name), encode(value))).collect::<Vec<_>>().join("&")
}

const FIND: [(&str, &str); 2] = [("f:query", PRIVATE), ("run", "find")];
const FILE: [(&str, &str); 9] = [
    ("f:query", "  two  spaces <b>&\" é"),
    ("f:court", "onsc"),
    ("n:parties", "3"),
    ("r:parties:0:name", "Ada"),
    ("r:parties:0:court", "onca"),
    ("r:parties:1:name", ""),
    ("r:parties:1:court", ""),
    ("r:parties:2:name", "Bo"),
    ("r:parties:2:court", "onsc"),
];

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&")
}

/// The hidden fields of the confirmation page, as a browser sends them.
fn hidden_fields(body: &str) -> Vec<(String, String)> {
    body.split("<input type=\"hidden\" name=\"")
        .skip(1)
        .map(|rest| {
            let (name, rest) = rest.split_once("\" value=\"").unwrap();
            (unescape(name), unescape(rest.split_once('"').unwrap().0))
        })
        .collect()
}

fn submit_body(fields: &[(String, String)], button: (&str, &str)) -> String {
    let fields = fields.iter().map(|(name, value)| (name.as_str(), value.as_str())).chain([button]).collect::<Vec<_>>();
    form(&fields)
}

fn write_fields() -> Vec<(&'static str, &'static str)> {
    [&FILE[..], &[("run", "file")]].concat()
}

#[tokio::test]
async fn opening_and_typing_send_nothing_to_the_backend() {
    let desk = Desk::ready().await;
    let list = desk.get("/app/plugins").await;
    assert_eq!(list.status, StatusCode::OK);
    assert!(list.body.contains("<a href=\"/app/plugins/firm.demo\">Demo &lt;b&gt;plugin&lt;/b&gt;</a>"), "{}", list.body);
    let page = desk.get(PAGE).await;
    assert_eq!(page.status, StatusCode::OK);
    // Typing cannot send: the page has only the shell's script, and only submit buttons can send its form.
    assert_eq!(page.body.matches("<script").count(), 1);
    for absent in [" oninput", " onchange", " onkey", " formaction", "http-equiv", "<iframe", "style=\""] {
        assert!(!page.body.contains(absent), "{absent}");
    }
    let (_, rest) = page.body.split_once("<main").unwrap();
    let (main, tools) = rest.split_once("</main>").unwrap();
    for button in main.split("<button ").skip(1) {
        let start = button.split('>').next().unwrap();
        assert!(start.starts_with("type=\"submit\"") && start.contains(" name=\""), "{start}");
    }
    // The shell's tools after the page cannot send a form.
    assert_eq!(tools.matches("<button").count(), tools.matches("<button type=\"button\"").count());
    assert!(!tools.contains("<form") && !tools.contains(" form=\""));
    // The destination is next to both action buttons.
    assert_eq!(main.matches(&format!("<code>{DESTINATION}</code>")).count(), 2);
    assert!(main.contains("No result on this page."));
    // A new row and an unconfirmed write do not send either.
    assert_eq!(desk.submit(&[("f:query", PRIVATE), ("add", "parties")]).await.status, StatusCode::OK);
    assert_eq!(desk.submit(&write_fields()).await.status, StatusCode::OK);
    assert_eq!(desk.backend.requests(), Vec::<String>::new());

    assert_eq!(desk.submit(&FIND).await.status, StatusCode::OK);
    assert_eq!(desk.backend.requests(), [json!({"version": 2, "operation": "demo.find", "inputs": {"query": PRIVATE}}).to_string()]);
}

/// Generic plugin actions must still require a native, explicit submission.
#[test]
fn the_shell_script_never_submits_a_plugin_action() {
    let script = include_str!("../../assets/shell.js");
    for absent in [".submit(", "requestSubmit", "sendBeacon", "XMLHttpRequest"] {
        assert!(!script.contains(absent), "{absent}");
    }
    // Keep the complete list of requests. Only scoped records, lists and drafts may use the new handlers.
    let targets: Vec<_> = script.split("fetch(").skip(1).map(|call| call.split_once(',').unwrap().0).collect();
    assert_eq!(
        targets,
        ["url", "listURL", "draftURL", "address", "'/app/research/synthesis'", "back.hidden ? '/app/research' : assisted", "assisted", "path"]
    );
    assert!(script.contains("var assisted = '/app/research/assisted';"));
    assert_eq!(script.matches("'POST'").count(), 7);
    for guard in [
        "options ? url !== path",
        "listURL.origin !== location.origin",
        "draftURL.origin !== location.origin",
        "next?.[1] !== route[1]",
        "!form.elements.draft_scope?.value",
    ] {
        assert!(script.contains(guard), "{guard}");
    }
    assert_eq!(script.matches("{method: query ? 'POST' : 'GET', body: query,").count(), 1);
    assert_eq!(script.matches("if (form) { Object.assign(request, {method: 'POST',").count(), 1);
    let sends = "fillTool(panel, form.getAttribute('action'), true, form, event.submitter);";
    let (_, handler) = script.split_once("panel.addEventListener('submit', function (event) {").unwrap();
    assert!(handler.split_once("\n      });").unwrap().0.contains(sends));
    // The definition, that call, a link of the tool, the first reading and an activity refresh.
    assert_eq!(script.matches("fillTool(").count(), 5);
    assert_eq!(script.matches(sends).count(), 1);
    assert!(!script.contains("/app/plugins"));
}

#[tokio::test]
async fn a_result_is_plain_text_with_only_approved_links_and_its_source() {
    let desk = Desk::ready().await;
    let seen = desk.submit(&FIND).await;
    assert_eq!(seen.status, StatusCode::OK);
    let main = seen.body.split_once("<main").unwrap().1;
    for shown in [
        "<h3>Title &lt;script&gt;alert(1)&lt;/script&gt;</h3>",
        "<dt>Court &lt;b&gt;</dt><dd>&lt;img src=x onerror=alert(1)&gt;</dd>",
        "<h4>Cases &lt;b&gt;</h4>",
        "<li>&lt;a href=&quot;https://evil.example&quot;&gt;markup&lt;/a&gt;</li>",
        "<li>wrong host</li>",
        "<li>not https</li>",
        "<li>script</li>",
        "<li>userinfo</li>",
        "<li>suffix</li>",
        "This list is not complete.",
        "Source: Demo &lt;i&gt;source&lt;/i&gt;. Operation: demo.find. Time: <time datetime=\"2026-12-23T10:00:00Z\">2026-12-23T10:00:00Z</time>.",
        "tabindex=\"-1\" autofocus",
    ] {
        assert!(main.contains(shown), "{shown}: {main}");
    }
    assert!(
        main.contains("<a href=\"https://www.example.org/case?a=1&amp;b=&quot;2\" target=\"_blank\" rel=\"noopener noreferrer\">Approved &amp; good")
    );
    assert_eq!(main.matches("href=\"http").count(), 1);
    for absent in ["<script>alert", "<img", "href=\"javascript", "evil.example/"] {
        assert!(!main.contains(absent), "{absent}");
    }
    // The typed value stays in the form. The result is in the status control of its action.
    assert!(main.contains(&format!("value=\"{PRIVATE}\"")));
    assert!(main.find("Find result</h2>").unwrap() < main.find("<h3>Title").unwrap());
}

#[tokio::test]
async fn the_app_checks_links_and_source_again() {
    // A service that failed to strip a link.
    let desk = Desk::ready().await;
    desk.tamper(|reply| Ok(Reply { status: reply.status, body: card().to_string().into_bytes() }));
    let seen = desk.submit(&FIND).await;
    assert_eq!(seen.status, StatusCode::OK);
    assert_eq!(seen.body.split_once("<main").unwrap().1.matches("href=\"http").count(), 1);
    // Each of these is not a usable result.
    for tamper in [
        (|_| Ok(Reply { status: 200, body: card().to_string().replace("demo.find", "demo.other").into_bytes() })) as Tamper,
        |_| Ok(Reply { status: 200, body: card().to_string().replace("2026-12-23T10:00:00Z", "today").into_bytes() }),
        |_| Ok(Reply { status: 200, body: accepted().to_string().into_bytes() }),
        |_| Ok(Reply { status: 200, body: b"<html>".to_vec() }),
        |_| Ok(Reply { status: 500, body: b"<html>".to_vec() }),
        |_| Err(ForwardError::Unknown),
        |_| Err(ForwardError::TooLarge),
    ] {
        desk.tamper(tamper);
        let seen = desk.submit(&FIND).await;
        assert_eq!(seen.status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(seen.body.contains("No result. The plugin did not return a usable answer. You can try again."), "{}", seen.body);
        assert!(!seen.body.contains("<h3>"));
    }
}

#[tokio::test]
async fn a_write_shows_exact_values_and_then_sends_them_once() {
    let desk = Desk::ready().await;
    desk.backend.answer(200, &accepted());
    let asked = desk.submit(&write_fields()).await;
    assert_eq!(asked.status, StatusCode::OK);
    let main = asked.body.split_once("<main").unwrap().1;
    for shown in [
        "Confirm: File",
        "Nothing was sent yet.",
        "<dt>Query &lt;u&gt;text&lt;/u&gt;</dt><dd><span class=\"plugin-value\">  two  spaces &lt;b&gt;&amp;&quot; é</span></dd>",
        "<dt>Court</dt><dd>Superior Court (onsc)</dd>",
        "<dt>Parties, row 1, Name</dt><dd><span class=\"plugin-value\">Ada</span></dd>",
        "<dt>Parties, row 1, Party court</dt><dd>Court &lt;i&gt;of Appeal&lt;/i&gt; (onca)</dd>",
        "<dt>Parties, row 2, Name</dt><dd><span class=\"plugin-value\">Bo</span></dd>",
        DESTINATION,
        "Confirm and send: File",
    ] {
        assert!(main.contains(shown), "{shown}: {main}");
    }
    assert!(!main.contains("Parties, row 3"));
    let fields = hidden_fields(main);

    // Any changed value needs a new confirmation.
    for (name, value) in [("f:query", "other"), ("f:court", "onca"), ("r:parties:1:name", "Cy"), ("r:parties:2:name", "Bob")] {
        let mut changed = fields.clone();
        changed.iter_mut().find(|(field, _)| field == name).unwrap().1 = value.into();
        if name == "r:parties:1:name" {
            changed.iter_mut().find(|(field, _)| field == "r:parties:1:court").unwrap().1 = "onsc".into();
        }
        let seen = desk.post(&submit_body(&changed, ("confirm", "file"))).await;
        assert_eq!(seen.status, StatusCode::CONFLICT, "{name}: {}", seen.body);
    }
    for token in ["", "short", "bad token\r\nx: y"] {
        let mut changed = fields.clone();
        changed.iter_mut().find(|(field, _)| field == "confirmation").unwrap().1 = token.into();
        let seen = desk.post(&submit_body(&changed, ("confirm", "file"))).await;
        assert_eq!(seen.status, StatusCode::CONFLICT);
        assert!(seen.body.contains("The confirmation is not valid. Nothing was sent."));
    }
    assert!(desk.backend.requests().is_empty());

    // "Change the values" gives the form back with the same values.
    let back = desk.post(&submit_body(&fields, ("change", "1"))).await;
    assert_eq!(back.status, StatusCode::OK);
    assert!(back.body.contains("value=\"  two  spaces &lt;b&gt;&amp;&quot; é\"") && back.body.contains("<option value=\"onsc\" selected>"));

    // A wrong attempt does not use up the confirmation of the exact request.
    let seen = desk.post(&submit_body(&fields, ("confirm", "file"))).await;
    assert_eq!(seen.status, StatusCode::OK, "{}", seen.body);
    assert!(seen.body.contains("The plugin accepted the action."));
    let sent = json!({"version": 2, "operation": "demo.file", "inputs": {
        "query": "  two  spaces <b>&\" é", "court": "onsc",
        "parties": [{"name": "Ada", "court": "onca"}, {"name": "Bo", "court": "onsc"}]}});
    assert_eq!(desk.backend.requests().iter().map(|raw| serde_json::from_str::<Value>(raw).unwrap()).collect::<Vec<_>>(), [sent]);

    let again = desk.post(&submit_body(&fields, ("confirm", "file"))).await;
    assert_eq!(again.status, StatusCode::CONFLICT);
    assert!(again.body.contains("the first request can be complete"));
    assert_eq!(desk.backend.requests().len(), 1);
}

#[tokio::test]
async fn a_lost_write_is_an_unknown_outcome_and_is_never_repeated() {
    let confirmed = async |desk: &Desk| {
        let fields = hidden_fields(desk.submit(&write_fields()).await.body.split_once("<main").unwrap().1);
        submit_body(&fields, ("confirm", "file"))
    };
    let desk = Desk::ready().await;
    // The backend's answer is lost.
    *desk.backend.reply.lock().unwrap() = None;
    let body = confirmed(&desk).await;
    let seen = desk.post(&body).await;
    assert_eq!(seen.status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(seen.body.contains("Outcome unknown.") && seen.body.contains("Do not send the action again before you check."), "{}", seen.body);
    assert_eq!(desk.backend.requests().len(), 1);
    // The backend's answer is malformed.
    desk.backend.answer(200, &card());
    let body = confirmed(&desk).await;
    assert!(desk.post(&body).await.body.contains("Outcome unknown."));
    assert_eq!(desk.backend.requests().len(), 2);
    // The service's answer is lost or malformed.
    desk.backend.answer(200, &accepted());
    for tamper in [
        (|_| Err(ForwardError::Unknown)) as Tamper,
        |_| Err(ForwardError::TooLarge),
        |_| Ok(Reply { status: 200, body: vec![] }),
        |_| Ok(Reply { status: 502, body: vec![] }),
        |_| Ok(Reply { status: 502, body: br#"{"version":1,"error":{"code":"unavailable"}}"#.to_vec() }),
        |_| Ok(Reply { status: 503, body: br#"{"version":1,"error":{"code":"unavailable"}}"#.to_vec() }),
        |_| Ok(Reply { status: 502, body: br#"{"version":2,"error":{"code":"unavailable"}}"#.to_vec() }),
        |_| Ok(Reply { status: 503, body: br#"{"version":2,"error":{"code":"unavailable","x":1}}"#.to_vec() }),
        |_| Ok(Reply { status: 503, body: br#"{"version":2,"error":{"code":"new_code"}}"#.to_vec() }),
    ] {
        *desk.wire.tamper.lock().unwrap() = None;
        let body = confirmed(&desk).await;
        let before = desk.backend.requests().len();
        desk.tamper(tamper);
        assert!(desk.post(&body).await.body.contains("Outcome unknown."));
        assert_eq!(desk.backend.requests().len(), before + 1);
    }
    // A request that never left is not an unknown outcome.
    *desk.wire.tamper.lock().unwrap() = None;
    let body = confirmed(&desk).await;
    desk.tamper(|_| Err(ForwardError::NotSent));
    let seen = desk.post(&body).await;
    assert!(seen.body.contains("Nothing was sent.") && !seen.body.contains("Outcome unknown"));
}

#[tokio::test]
async fn each_backend_error_has_its_own_message() {
    let logged = logs();
    let desk = Desk::ready().await;
    for (status, code, message) in [
        (400, "invalid_input", "The plugin did not accept these values."),
        (403, "not_authorized", "The action was refused."),
        (404, "not_found", "Nothing was found for these values."),
        (404, "operation_unavailable", "This action is not available now."),
        (409, "rejected", "The plugin rejected this request."),
        (503, "unavailable", "No result."),
        (503, "setup_required", "Key missing."),
    ] {
        desk.backend.answer(status, &json!({"version": 2, "error": {"code": code}}));
        let seen = desk.submit(&FIND).await;
        assert_eq!(seen.status.as_u16(), status, "{code}");
        assert!(crate::message(&seen.body, "bad", message), "{code}: {}", seen.body);
        assert!(!seen.headers.contains(PRIVATE));
    }
    log::info!("log capture works");
    let text = logged.lock().unwrap().clone();
    assert!(text.contains("log capture works") && !text.contains(PRIVATE) && !text.contains(STAFF));
}

#[tokio::test]
async fn invalid_values_stop_before_the_service() {
    let desk = Desk::ready().await;
    let long = "é".repeat(2049);
    let with = |changes: &[(&'static str, &str)]| {
        let mut fields = write_fields().into_iter().map(|(name, value)| (name.to_owned(), value.to_owned())).collect::<Vec<_>>();
        for (name, value) in changes {
            fields.iter_mut().find(|(field, _)| field == name).unwrap().1 = (*value).to_owned();
        }
        fields
    };
    for (fields, message) in [
        (with(&[("f:query", &long)]), "&quot;Query &lt;u&gt;text&lt;/u&gt;&quot; is too long."),
        (with(&[("f:court", "")]), "Choose an option for &quot;Court&quot;."),
        (with(&[("f:court", "<x>")]), "Choose an option for &quot;Court&quot;."),
        (with(&[("r:parties:0:court", "")]), "Choose an option for &quot;Parties, row 1, Party court&quot;."),
    ] {
        let fields = fields.iter().map(|(name, value)| (name.as_str(), value.as_str())).collect::<Vec<_>>();
        let seen = desk.submit(&fields).await;
        assert_eq!(seen.status, StatusCode::BAD_REQUEST);
        assert!(seen.body.contains(message) && seen.body.contains("Nothing was sent."), "{message}: {}", seen.body);
        assert!(seen.body.contains("value=\"Ada\""), "values stay in the form");
    }
    let revision = hidden(&desk.get(PAGE).await.body, "revision");
    let revision = format!("revision={revision}");
    for (body, status) in [
        (String::new(), StatusCode::BAD_REQUEST),
        (revision.clone(), StatusCode::BAD_REQUEST),
        (format!("{revision}&run=other"), StatusCode::BAD_REQUEST),
        (format!("{revision}&run=find&add=parties"), StatusCode::BAD_REQUEST),
        (format!("{revision}&add=query"), StatusCode::BAD_REQUEST),
        (format!("{revision}&confirm=find"), StatusCode::BAD_REQUEST),
        (format!("{revision}&run=find&f%3Aquery=a&f%3Aquery=b"), StatusCode::BAD_REQUEST),
        (format!("{revision}&run=find&f%3Aquery={}", "a".repeat(256 * 1024)), StatusCode::PAYLOAD_TOO_LARGE),
        ("revision=old&run=find&f%3Aquery=a".to_owned(), StatusCode::CONFLICT),
    ] {
        assert_eq!(desk.post(&body).await.status, status, "{}", &body[..body.len().min(120)]);
    }
    assert!(!desk.wire.calls.lock().unwrap().iter().any(|(_, path)| path.contains("/actions/")));
}

#[tokio::test]
async fn rows_grow_to_their_maximum_without_a_script_and_keep_values() {
    let desk = Desk::ready().await;
    let first = desk.get(PAGE).await.body;
    assert!(first.contains("<legend>Parties, row 1</legend>") && !first.contains("Parties, row 2"));
    let seen = desk.submit(&[("n:parties", "1"), ("r:parties:0:name", "Ada <b>"), ("r:parties:0:court", "onsc"), ("add", "parties")]).await.body;
    assert!(seen.contains("value=\"Ada &lt;b&gt;\"") && seen.contains("<option value=\"onsc\" selected>"));
    // Focus goes to the new row.
    let added = seen.find("id=\"r:parties:1:name\"").unwrap();
    assert!(seen[added..].split_once('>').unwrap().0.contains("autofocus") && seen.matches("autofocus").count() == 1);
    let full = desk.submit(&[("n:parties", "2"), ("add", "parties")]).await.body;
    assert!(full.contains("Parties, row 3") && !full.contains("name=\"add\"") && full.contains("This is the maximum of 3 rows."));
    let more = desk.submit(&[("n:parties", "99999999999"), ("add", "parties")]).await.body;
    assert!(!more.contains("Parties, row 4"));
    // A single row has no remove button. Enter uses the first, hidden submit button, not a row action.
    assert!(!first.contains("name=\"remove\""));
    let two = seen;
    assert!(
        two.contains("name=\"remove\" value=\"parties:0\"")
            && two.contains("aria-label=\"Remove Parties, row 1\"")
            && two.contains("title=\"Remove Parties, row 1\"")
    );
    assert!(two.contains("name=\"remove\" value=\"parties:1\""));
    assert!(two.find("name=\"do\" value=\"refresh\"").unwrap() < two.find("name=\"remove\"").unwrap());
    let refreshed = desk
        .submit(&[
            ("f:query", PRIVATE),
            ("n:parties", "2"),
            ("r:parties:0:name", "Ada"),
            ("r:parties:0:court", "onca"),
            ("r:parties:1:name", "Bo"),
            ("r:parties:1:court", "onsc"),
            ("do", "refresh"),
        ])
        .await;
    assert_eq!(refreshed.status, StatusCode::OK);
    assert!(refreshed.body.contains("value=\"Ada\"") && refreshed.body.contains("Parties, row 2"));
    // Removing the middle row compacts the rows below it and keeps every other value.
    let removed = desk
        .submit(&[
            ("f:query", PRIVATE),
            ("f:court", "onsc"),
            ("n:parties", "3"),
            ("r:parties:0:name", "Ada"),
            ("r:parties:0:court", "onca"),
            ("r:parties:1:name", "Bo"),
            ("r:parties:1:court", "onsc"),
            ("r:parties:2:name", "Cy"),
            ("r:parties:2:court", "onca"),
            ("remove", "parties:1"),
        ])
        .await;
    assert_eq!(removed.status, StatusCode::OK, "{}", removed.body);
    assert!(removed.body.contains("name=\"n:parties\" value=\"2\"") && !removed.body.contains("Parties, row 3"));
    assert!(removed.body.contains("value=\"Ada\"") && removed.body.contains("id=\"r:parties:1:name\""));
    let cy = removed.body.find("id=\"r:parties:1:name\"").unwrap();
    assert!(removed.body[cy..].split_once('>').unwrap().0.contains("value=\"Cy\""));
    assert!(removed.body.contains(&format!("value=\"{PRIVATE}\"")) && removed.body.contains("<option value=\"onsc\" selected>"));
    assert!(desk.backend.requests().is_empty() && desk.action_count() == 0);
    // Removing the first row shifts the remaining rows up.
    let first_removed = desk
        .submit(&[
            ("n:parties", "2"),
            ("r:parties:0:name", "Ada"),
            ("r:parties:0:court", "onca"),
            ("r:parties:1:name", "Bo"),
            ("r:parties:1:court", "onsc"),
            ("remove", "parties:0"),
        ])
        .await
        .body;
    assert!(first_removed.contains("name=\"n:parties\" value=\"1\"") && !first_removed.contains("name=\"remove\""));
    let bo = first_removed.find("id=\"r:parties:0:name\"").unwrap();
    assert!(first_removed[bo..].split_once('>').unwrap().0.contains("value=\"Bo\""));
    // Malformed, out-of-scope and sole-row removals are refused and send nothing.
    for fields in [
        &[("n:parties", "1"), ("remove", "parties:0")][..],
        &[("n:parties", "2"), ("remove", "query:0")][..],
        &[("n:parties", "2"), ("remove", "parties:2")][..],
        &[("n:parties", "2"), ("remove", "parties:01")][..],
        &[("n:parties", "2"), ("remove", "parties:-1")][..],
        &[("n:parties", "2"), ("remove", "parties:0:extra")][..],
        &[("n:parties", "2"), ("remove", "parties:")][..],
        &[("n:parties", "2"), ("remove", "parties:0"), ("run", "find")][..],
        &[("do", "other")][..],
    ] {
        assert_eq!(desk.submit(fields).await.status, StatusCode::BAD_REQUEST, "{fields:?}");
    }
    assert!(desk.backend.requests().is_empty() && desk.action_count() == 0);
}

#[tokio::test]
async fn a_changed_version_needs_a_new_look() {
    let desk = Desk::ready().await;
    let revision = hidden(&desk.get(PAGE).await.body, "revision");
    let asked = hidden_fields(desk.submit(&write_fields()).await.body.split_once("<main").unwrap().1);
    let mut next = manifest();
    next["version"] = "1.0.1".into();
    desk.install(&next).await;
    for body in [form(&[("revision", &revision), ("f:query", PRIVATE), ("run", "find")]), submit_body(&asked, ("confirm", "file"))] {
        let seen = desk.post(&body).await;
        assert_eq!(seen.status, StatusCode::CONFLICT);
        assert!(seen.body.contains("The plugin or its destination changed") && seen.body.contains("version 1.0.1"), "{}", seen.body);
    }
    assert!(desk.backend.requests().is_empty());
}

/// The version changes after the app reads the page and before it sends the action.
#[tokio::test]
async fn a_version_that_changes_during_the_submission_gets_nothing() {
    let desk = Desk::ready().await;
    let request = |path: &str, headers| Upstream {
        method: if path.contains("/actions/") { Method::Post } else { Method::Get },
        path: path.into(),
        content_type: "application/json",
        bearer: STAFF.into(),
        headers,
        body: json!({"version": 2, "operation": "demo.find", "inputs": {"query": "a"}}).to_string().into(),
    };
    let wire = desk.wire.clone();
    let forward = async |request: Upstream| {
        let wire = wire.clone();
        tokio::task::spawn_blocking(move || wire.forward(request)).await.unwrap().unwrap()
    };
    let old = forward(request("/staff/v1/plugins/firm.demo", vec![])).await.body;
    let revision = serde_json::from_slice::<Value>(&old).unwrap()["revision"].as_str().unwrap().to_owned();
    let asked = hidden_fields(desk.submit(&write_fields()).await.body.split_once("<main").unwrap().1);
    let mut next = manifest();
    next["version"] = "1.0.1".into();
    desk.install(&next).await;
    *desk.wire.old_view.lock().unwrap() = Some(old);
    for body in [
        form(&[("revision", &revision), ("f:query", PRIVATE), ("run", "find")]),
        form(&[&[("revision", revision.as_str())], &write_fields()[..]].concat()),
        submit_body(&asked, ("confirm", "file")),
    ] {
        let seen = desk.post(&body).await;
        assert_eq!(seen.status, StatusCode::CONFLICT, "{}", seen.body);
        assert!(seen.body.contains("The plugin or its destination changed after you opened this page. Nothing was sent."), "{}", seen.body);
    }
    // The service itself refuses an action without exactly one current revision.
    *desk.wire.old_view.lock().unwrap() = None;
    let now = forward(request("/staff/v1/plugins/firm.demo", vec![])).await.body;
    let now = serde_json::from_slice::<Value>(&now).unwrap()["revision"].as_str().unwrap().to_owned();
    for path in ["find", "file", "file/confirm"] {
        for headers in [vec![], vec![""], vec![revision.as_str()], vec![now.as_str(), now.as_str()]] {
            let headers = headers.into_iter().map(|value| ("linchpin-plugin-revision", value.to_owned())).collect();
            let reply = forward(request(&format!("/staff/v1/plugins/firm.demo/actions/{path}"), headers)).await;
            assert_eq!(reply.status, 409, "{path}");
            assert!(String::from_utf8(reply.body).unwrap().contains("plugin_changed"), "{path}");
        }
    }
    assert!(desk.backend.requests().is_empty());
}

#[tokio::test]
async fn staff_see_the_specific_state() {
    let desk = Desk::empty();
    assert!(desk.get("/app/plugins").await.body.contains("You cannot use any plugins yet."));
    desk.install(&manifest()).await;
    // Unknown, bad and not permitted plugins.
    for (path, status) in [("firm.demo", StatusCode::FORBIDDEN), ("firm.other", StatusCode::FORBIDDEN), ("..%2Fx", StatusCode::NOT_FOUND)] {
        assert_eq!(desk.get(&format!("/app/plugins/{path}")).await.status, status, "{path}");
    }
    assert_eq!(desk.admin(&format!("{ADMIN}/access"), &format!("staff={ADA}&allow=true")).await.status, StatusCode::OK);
    let page = desk.get(PAGE).await.body;
    assert!(page.contains("<strong>Key missing.</strong>"));
    assert_eq!(page.matches(" disabled>").count(), 2);
    let seen = desk.submit(&FIND).await;
    assert_eq!(seen.status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(crate::message(&seen.body, "bad", "Key missing."));

    desk.backend.active.store(false, SeqCst);
    for path in ["/app/plugins", PAGE] {
        let seen = desk.get(path).await;
        assert_eq!(seen.status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(seen.body.contains("Plugins are paused. Contact your administrator."), "{}", seen.body);
    }
    desk.backend.active.store(true, SeqCst);
    *desk.backend.destination.lock().unwrap() = None;
    assert!(desk.get("/app/plugins").await.body.contains("You cannot use any plugins yet."));
    assert_eq!(desk.get(PAGE).await.status, StatusCode::FORBIDDEN);
    assert!(desk.backend.requests().is_empty());
}

#[tokio::test]
async fn submissions_need_a_session_and_the_exact_origin() {
    let desk = Desk::ready().await;
    let before = desk.wire.calls.lock().unwrap().len();
    for origin in [None, Some("https://evil.invalid"), Some("null")] {
        let seen = send(desk.state(make_staff_state()), "POST", PAGE, "run=find", origin).await;
        assert_eq!(seen.status, StatusCode::FORBIDDEN, "{origin:?}");
        assert!(seen.body.contains("Cross-origin requests are not accepted"));
    }
    for (method, path) in [("GET", "/app/plugins"), ("GET", PAGE), ("POST", PAGE)] {
        let request = Request::builder().method(method).uri(path).header(header::HOST, HOST).header(header::ORIGIN, format!("https://{HOST}"));
        let response = routes(desk.state(make_staff_state())).oneshot(request.body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{method} {path}");
    }
    assert_eq!(desk.wire.calls.lock().unwrap().len(), before);
}

#[tokio::test]
async fn navigation_shows_plugins_only_when_staff_pages_are_configured() {
    let desk = Desk::ready().await;
    let mut admin_only = desk.state(make_staff_state());
    admin_only.plugins = Some(Arc::new(PluginState {
        catalogue: None,
        not_activated: Default::default(),
        exchange: Arc::new(Exchange),
        staff: None,
        forward: desk.wire.clone() as Arc<dyn PluginForward>,
    }));
    for (state, links) in [(make_staff_state(), 0), (admin_only.clone(), 0), (desk.state(make_staff_state()), 1)] {
        for path in ["/app/", "/app/profile", "/app/settings"] {
            let seen = send(state.clone(), "GET", path, "", None).await;
            assert_eq!(seen.body.matches("href=\"/app/plugins\"").count(), links, "{path}");
        }
    }
    for state in [make_staff_state(), admin_only] {
        assert_eq!(send(state, "GET", "/app/plugins", "", None).await.status, StatusCode::NOT_FOUND);
    }
    assert!(desk.get("/app/plugins").await.body.contains("href=\"/app/plugins\" aria-current=\"page\""));
}

#[tokio::test]
async fn only_an_administrator_gets_the_link_to_manage_plugins() {
    let desk = Desk::ready().await;
    for (state, shown) in [(make_state(true), true), (make_staff_state(), false)] {
        let seen = send(desk.state(state), "GET", "/app/plugins", "", None).await;
        assert_eq!(seen.status, StatusCode::OK);
        assert_eq!(seen.body.contains("<a href=\"/app/admin/plugins\">Manage plugins</a>"), shown);
    }
}

// ── entries in Sign and Share (criterion 23) ─────────────────────────────────

const PLACES: [(&str, &str, &str); 2] = [("/app/sign", "/app/plugins?app=sign", "Sign"), ("/app/share", "/app/plugins?app=share", "Share")];

fn declaring(apps: &[&str]) -> Value {
    let mut manifest = manifest();
    manifest["apps"] = json!(apps);
    manifest
}

/// A staff member's server with Sign and Share.
fn workspaces() -> AppState {
    let mut state = sign_relay::state(Err(linchpin_app::firm_sign::FirmError::Unknown)).0;
    state.share = share_state(None, Err(ForwardError::NotSent), true).0.share;
    state.bridge = make_staff_state().bridge;
    state
}

/// The Plugins section of a Sign or Share page.
const APPS: &str = "/app/plugins/api/apps";

fn entry(body: &str) -> Option<&str> {
    let (_, tools) = body.split_once("product-tools\"")?;
    let (_, section) = tools.split_once("<details data-product-tab data-plugin-app=\"")?;
    let (_, section) = section.split_once("\"><summary>Plugins</summary>")?;
    section.split_once("</details>").map(|(section, _)| section)
}

/// Records everything that the app sends to the plugin service.
struct Record(Arc<Wire>, Mutex<Vec<String>>);
impl PluginForward for Record {
    fn forward(&self, request: Upstream) -> Result<Reply, ForwardError> {
        let body = String::from_utf8_lossy(&request.body).into_owned();
        self.1.lock().unwrap().push(format!("{:?} {} {:?} {body}", request.method, request.path, request.headers));
        self.0.forward(request)
    }
}

/// The plugin service cannot be reached.
struct Down;
impl PluginForward for Down {
    fn forward(&self, _: Upstream) -> Result<Reply, ForwardError> {
        Err(ForwardError::NotSent)
    }
}

fn with_forward(forward: Arc<dyn PluginForward>) -> AppState {
    let mut state = workspaces();
    state.plugins = Some(Arc::new(PluginState {
        catalogue: None,
        not_activated: Default::default(),
        exchange: Arc::new(Exchange),
        staff: Some(Arc::new(StaffExchange)),
        forward,
    }));
    state
}

#[tokio::test]
async fn an_app_lists_only_the_plugins_that_declare_it() {
    for (apps, sign, share) in [
        (&["plugins"][..], false, false),
        (&["sign"], true, false),
        (&["share"], false, true),
        (&["plugins", "sign", "share"], true, true),
        (&["draft"], false, false),
    ] {
        let desk = Desk::ready_with(&declaring(apps)).await;
        for ((page, list, name), declared) in PLACES.into_iter().zip([sign, share]) {
            let opened = send(desk.state(workspaces()), "GET", page, "", None).await;
            assert_eq!(opened.status, StatusCode::OK);
            assert!(entry(&opened.body).unwrap().contains(&format!("href=\"{list}\"")), "{page}");
            let seen = desk.get(list).await;
            assert_eq!(seen.status, StatusCode::OK);
            assert!(seen.body.contains(&format!("<h1>Plugins for {name}</h1>")));
            // The entry opens the same plugin page as the Plugins place.
            assert_eq!(seen.body.contains(&format!("<a href=\"{PAGE}\">")), declared, "{apps:?} {name}");
            assert_eq!(seen.body.contains(&format!("You cannot use any plugins for {name} yet.")), !declared, "{apps:?} {name}");
        }
        // The shell script shows the entry only for these apps.
        let mut declared: Vec<_> = apps.to_vec();
        declared.sort_unstable();
        assert_eq!(serde_json::from_str::<Vec<String>>(&desk.get(APPS).await.body).unwrap(), declared);
        assert!(desk.get("/app/plugins").await.body.contains(&format!("<a href=\"{PAGE}\">")), "{apps:?}");
        assert!(desk.backend.requests().is_empty());
    }
}

#[tokio::test]
async fn staff_without_access_do_not_see_the_plugin_in_an_app() {
    let desk = Desk::empty();
    desk.install(&declaring(&["sign", "share"])).await;
    for (page, list, name) in PLACES {
        for path in [page, list] {
            let seen = send(desk.state(workspaces()), "GET", path, "", None).await;
            assert_eq!(seen.status, StatusCode::OK);
            assert!(!seen.body.contains(PACKAGE) && !seen.body.contains("Demo &lt;b&gt;"), "{path}");
        }
        assert!(desk.get(list).await.body.contains(&format!("You cannot use any plugins for {name} yet.")));
    }
    assert_eq!(desk.get(APPS).await.body, "[]");
    // A fault is not an empty list.
    assert_eq!(send(with_forward(Arc::new(Down)), "GET", APPS, "", None).await.status, StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn an_inactive_module_does_not_change_sign_or_share() {
    let desk = Desk::ready_with(&declaring(&["sign", "share"])).await;
    desk.backend.active.store(false, SeqCst);
    for (page, list, _) in PLACES {
        let state = desk.state(workspaces());
        let seen = send(state.clone(), "GET", list, "", None).await;
        assert_eq!(seen.status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(seen.body.contains("Plugins are paused.") && !seen.body.contains(PACKAGE));
        assert_eq!(send(state, "GET", page, "", None).await.status, StatusCode::OK);
    }
}

/// The module was never activated: after the first reply that says so, the entry goes away.
#[tokio::test]
async fn a_module_that_is_not_activated_removes_the_entry() {
    struct NotActivated;
    impl PluginForward for NotActivated {
        fn forward(&self, _: Upstream) -> Result<Reply, ForwardError> {
            Ok(Reply { status: 503, body: br#"{"version":2,"error":{"code":"module_not_activated"}}"#.to_vec() })
        }
    }
    for (page, list, _) in PLACES {
        let state = with_forward(Arc::new(NotActivated));
        assert_eq!(send(state.clone(), "GET", list, "", None).await.status, StatusCode::NOT_FOUND);
        let seen = send(state, "GET", page, "", None).await;
        assert_eq!(seen.status, StatusCode::OK);
        assert!(entry(&seen.body).is_none(), "{page}");
        // Without plugin pages there is no entry either.
        assert!(entry(&send(workspaces(), "GET", page, "", None).await.body).is_none(), "{page}");
    }
}

#[tokio::test]
async fn sign_and_share_do_not_wait_for_the_plugin_service() {
    let desk = Desk::ready_with(&declaring(&["sign", "share"])).await;
    let before = desk.wire.calls.lock().unwrap().len();
    for (page, list, _) in PLACES {
        let up = send(desk.state(workspaces()), "GET", page, "", None).await;
        let down = send(with_forward(Arc::new(Down)), "GET", page, "", None).await;
        assert_eq!((up.status, down.status), (StatusCode::OK, StatusCode::OK));
        assert_eq!(up.body, down.body, "{page}");
        let seen = send(with_forward(Arc::new(Down)), "GET", list, "", None).await;
        assert_eq!(seen.status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(seen.body.contains("The plugin service cannot be reached. Try again later."));
    }
    // To open Sign or Share makes no call to the plugin service, so a slow one cannot delay them.
    assert_eq!(desk.wire.calls.lock().unwrap().len(), before);
}

/// The browser half (no Referer, no opener) is also in `scripts/test-workspace-browser.py`.
#[tokio::test]
async fn an_entry_sends_nothing_about_the_open_document() {
    const DOCUMENT: &str = "synthetic-document-id";
    let desk = Desk::ready_with(&declaring(&["sign", "share"])).await;
    let record = Arc::new(Record(desk.wire.clone(), Mutex::default()));
    let state = with_forward(record.clone());
    for (page, list, name) in PLACES {
        let body = send(state.clone(), "GET", page, "", None).await.body;
        // One fixed link: no form, no script and no value from the page. The browser sends no Referer for it.
        assert_eq!(
            entry(&body).unwrap(),
            format!(
                "<p><a href=\"{list}\" target=\"_blank\" rel=\"noopener noreferrer\">Plugins for {name} (opens in a new tab)</a></p>\
                 <p>Linchpin sends nothing from this page to a plugin.</p>"
            )
        );
        // Even if a client sends the address of the open document, the app does not show it or pass it on.
        for path in [list, PAGE] {
            let request = Request::builder()
                .uri(path)
                .header(header::HOST, HOST)
                .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
                .header(header::REFERER, format!("https://{HOST}{page}?draft={DOCUMENT}"));
            let (status, body) = super::send(state.clone(), request.body(Body::empty()).unwrap()).await;
            assert_eq!(status, StatusCode::OK, "{path}");
            assert!(!body.contains(DOCUMENT), "{path}");
        }
    }
    let list = "Get /staff/v1/plugins [] ";
    let view = "Get /staff/v1/plugins/firm.demo [] ";
    assert_eq!(*record.1.lock().unwrap(), [list, view, list, view]);
    // An action sends only what the staff member typed.
    assert!(desk.backend.requests().is_empty());
    assert_eq!(desk.submit(&FIND).await.status, StatusCode::OK);
    assert_eq!(desk.backend.requests(), [json!({"version": 2, "operation": "demo.find", "inputs": {"query": PRIVATE}}).to_string()]);
}

#[path = "plugin_activation.rs"]
mod activation;

#[path = "plugin_draft.rs"]
mod draft;

#[path = "plugin_full_run.rs"]
mod full_run;

async fn shared_research(desk: &Desk, search: Option<&Value>) -> (StatusCode, String) {
    let req = Request::builder()
        .method(if search.is_none() { "GET" } else { "POST" })
        .uri("/app/research")
        .header(header::HOST, HOST)
        .header(header::ORIGIN, format!("https://{HOST}"))
        .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
        .header("x-linchpin-session-tag", sha256_hex(SESSION.as_bytes()))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(search.map(Value::to_string).unwrap_or_default()))
        .unwrap();
    super::send(desk.state(make_staff_state()), req).await
}

#[tokio::test]
async fn shared_research_requires_the_approved_bytes_and_only_visible_fields() {
    let desk = Desk::empty();
    assert_eq!(shared_research(&desk, None).await.0, StatusCode::NO_CONTENT);
    let raw = linchpin_canlii_plugin::MANIFEST;
    desk.enable("firm.canlii", &raw.replace("0.4.1", "0.4.0")).await;
    assert_eq!(shared_research(&desk, None).await.0, StatusCode::NO_CONTENT);
    desk.enable("firm.canlii", raw).await;
    let (code, html) = shared_research(&desk, None).await;
    assert_eq!(code, StatusCode::OK, "{html}");
    assert!(html.contains("f:database_id,f:case_id") && html.contains(DESTINATION));
    let revision = html.split_once("data-revision=\"").unwrap().1.split('"').next().unwrap();
    let mut search = json!({"package":"firm.canlii","action":"research_case","revision":revision,
    "values":{"f:database_id":"onsc","f:case_id":"example","f:statute_id":"hidden"}});
    assert!(shared_research(&desk, Some(&search)).await.1.contains("Nothing was sent"));
    assert!(desk.backend.requests().is_empty());
    search["values"].as_object_mut().unwrap().remove("f:statute_id");
    let (_, reply) = shared_research(&desk, Some(&search)).await;
    assert!(reply.contains("Retrieved, not verified") && !reply.contains("Insert citation"), "{reply}");
    assert_eq!(desk.backend.requests().len(), 1);
}

#[tokio::test]
async fn shared_research_rechecks_access_and_distinguishes_no_match_from_unavailable() {
    let desk = Desk::empty();
    let admin = "/app/admin/plugins/packages/firm.canlii";
    desk.install_raw(admin, linchpin_canlii_plugin::MANIFEST).await;
    let grant = async |allow| desk.admin(&format!("{admin}/access"), &format!("staff={ADA}&allow={allow}")).await.status;
    assert_eq!(grant(true).await, StatusCode::OK);
    let (_, html) = shared_research(&desk, None).await;
    assert!(html.contains("Key missing.") && html.contains(" disabled>"), "{html}");
    let revision = html.split_once("data-revision=\"").unwrap().1.split('"').next().unwrap();
    let mut search = json!({"package":"firm.canlii","action":"research_case","revision":revision,
        "values":{"f:database_id":"onsc","f:case_id":"example"}});
    let refused = async |body: &Value| {
        let (status, reply) = shared_research(&desk, Some(body)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(reply.contains("Nothing was sent"), "{reply}");
        assert_eq!(desk.action_count(), 0);
        assert!(desk.backend.requests().is_empty());
    };
    refused(&search).await;
    assert_eq!(desk.admin(&format!("{admin}/keys/api_key"), &format!("value={KEY}")).await.status, StatusCode::OK);
    search["action"] = json!("unknown");
    refused(&search).await;
    search["action"] = json!("research_case");
    desk.backend.active.store(false, SeqCst);
    assert_eq!(shared_research(&desk, None).await.0, StatusCode::SERVICE_UNAVAILABLE);
    refused(&search).await;
    desk.backend.active.store(true, SeqCst);
    assert_eq!(grant(false).await, StatusCode::OK);
    assert_eq!(shared_research(&desk, None).await.0, StatusCode::NO_CONTENT);
    refused(&search).await;
    assert_eq!(grant(true).await, StatusCode::OK);
    for (status, code, message) in [(404, "not_found", "Nothing was found for these values."), (503, "unavailable", "No result.")] {
        desk.tamper(move |_| Ok(Reply { status, body: json!({"version":2,"error":{"code":code}}).to_string().into_bytes() }));
        let (_, reply) = shared_research(&desk, Some(&search)).await;
        assert!(reply.contains(message) && !reply.contains("Demo source"), "{reply}");
    }
    assert_eq!(desk.backend.requests().len(), 2);
}

#[tokio::test]
#[ignore = "requires the release manifest via LINCHPIN_TEST_LEGALX_MANIFEST"]
async fn hosted_legalx_review_requires_current_version_and_explicit_destination_approval() {
    let desk = Desk::empty();
    let url = "https://plugins.linchpinpractice.com/legalx/v2/action";
    *desk.backend.destination.lock().unwrap() = Some(url);
    let raw = std::fs::read_to_string(std::env::var("LINCHPIN_TEST_LEGALX_MANIFEST").unwrap()).unwrap();
    for (manifest, current) in [(format!("{raw} "), false), (raw, true)] {
        let version = format!("/app/admin/plugins/packages/firm.legalx/versions/{}", sha256_hex(manifest.as_bytes()));
        assert_eq!(desk.admin("/app/admin/plugins/upload", &format!("manifest={}", encode(&manifest))).await.status, StatusCode::SEE_OTHER);
        let review = send(desk.state(make_state(true)), "GET", &version, "", None).await.body;
        assert!(review.contains("Runs on") && review.contains("LegalX server") && review.contains(url), "{review}");
        assert_eq!(review.contains("Approve and install"), current);
        if current {
            assert!(review.contains("lxf_"));
            let form = format!("confirm={}&destination={}", encode(&hidden(&review, "confirm")), encode(url));
            assert_eq!(desk.admin(&format!("{version}/install"), &form).await.status, StatusCode::OK);
        }
    }
}
