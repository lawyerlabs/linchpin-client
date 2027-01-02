//! Staff gateway for the optional, first-party Assistant right panel.
use super::ui::chat_message;
use super::{AppState, AppTool, Button, Shell, exact_origin, host_ok, html, html_escape, identity, plugins, session_tag};
use crate::{
    config::AssistantPluginConfig,
    share::{HttpForward, Method, ShareForward, Upstream, is_loopback_origin},
};
use axum::{
    Extension, Form, Router,
    extract::{DefaultBodyLimit, Request, State, rejection::FormRejection},
    http::{HeaderMap, HeaderValue, Method as HttpMethod, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::get,
};
use linchpin_auth_client::Secret;
use linchpin_html::conversation::composer;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
mod assistant_copies;
mod context;
mod matter;
pub(super) mod mcp;
mod personal;
mod tasks;
#[cfg(any(test, feature = "catalog"))]
pub(super) use personal::example as personal_example;
mod proposal;
pub(super) mod synthesis;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::Mutex as AsyncMutex;

const PANEL: &str = "/app/assistant/panel";
const ACCESS: &str = "/staff/v1/apps/assistant";
const ANSWER_READY: &str = "Answer ready. Check the source before relying on it.";
const MAX_QUESTION: usize = 2048;
const MAX_ANSWER: usize = 8192;
const MAX_TURNS: usize = 8;
const MAX_SESSIONS: usize = 64;
const TTL: Duration = Duration::from_secs(900);
const TOOL: AppTool = AppTool {
    id: "assistant",
    label: "Assistant",
    glyph: r#"<path d="M3 4h18v13H9l-6 4zM7 9h10M7 12h6"/>"#,
    status: "",
    phone_bar: false,
    panel: r#"<section class="tool-panel" id="tool-assistant" data-tool="assistant" aria-label="Assistant" hidden>
<div class="product-panel-heading"><h2 tabindex="-1">Assistant</h2></div>
<iframe name="assistant-panel" title="Assistant chat" loading="lazy" width="100%" class="assistant-frame" src="/app/assistant/panel"></iframe></section>"#,
};

tokio::task_local! { static AVAILABLE: String; }
tokio::task_local! { static PERSONAL_SETTINGS: (String, &'static str); }

type Sessions = Mutex<HashMap<String, (Instant, String, u64, Arc<AsyncMutex<Thread>>)>>;

pub struct AssistantGateway {
    runtime: HttpForward,
    probe: ureq::Agent,
    health_url: String,
    credential_file: PathBuf,
    saved_copies: bool,
    register: Option<Arc<matter::Register>>,
    research: Option<Arc<mcp::Module>>,
    sessions: Sessions,
    selections: synthesis::Selections,
    personal_pending: Mutex<HashMap<String, personal::Pending>>,
    generations: Mutex<HashMap<String, u64>>,
    workers: tokio::sync::Semaphore,
}

impl AssistantGateway {
    pub fn configured(config: AssistantPluginConfig) -> Result<Arc<Self>, &'static str> {
        if !is_loopback_origin(&config.origin) {
            return Err("Assistant runtime origin must be loopback HTTP");
        }
        if !config.credential_file.is_absolute() || credential(&config.credential_file).is_none() {
            return Err("Assistant gateway credential missing or invalid");
        }
        let probe = ureq::Agent::config_builder().proxy(None).max_redirects(0).timeout_global(Some(Duration::from_millis(250))).build();
        Ok(Arc::new(Self {
            // The shared transport permits 120s for a turn, including the runtime's model read.
            runtime: HttpForward::with_limit(&config.origin, if config.saved_copies { 400 * 1024 } else { (MAX_ANSWER * 6 + 1024) as u64 }),
            probe: probe.into(),
            health_url: format!("{}/healthz", config.origin.trim_end_matches('/')),
            credential_file: config.credential_file,
            saved_copies: config.saved_copies,
            register: None,
            research: mcp::configured(),
            sessions: Mutex::default(),
            selections: Default::default(),
            personal_pending: Mutex::default(),
            generations: Mutex::default(),
            workers: tokio::sync::Semaphore::new(4),
        }))
    }

    pub fn with_register(
        mut self: Arc<Self>,
        server: linchpin_auth_client::Server,
        trust: &linchpin_auth_client::Trust,
        firm: &str,
    ) -> Result<Arc<Self>, &'static str> {
        if std::env::var_os("LINCHPIN_CHAT_REGISTER_ORIGIN").is_some() || std::env::var_os("LINCHPIN_CHAT_REGISTER_CREDENTIAL_FILE").is_some() {
            let register = matter::Register::configured(server, trust, firm).ok_or("Invalid Assistant Register connection")?;
            Arc::get_mut(&mut self).ok_or("Assistant gateway already started")?.register = Some(register);
        }
        Ok(self)
    }

    fn invalidate_actor(&self, actor: &str) -> Result<(), StatusCode> {
        self.selections.forget(actor)?;
        let mut generations = self.generations.lock().map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        let generation = generations.entry(actor.to_owned()).or_default();
        *generation = generation.checked_add(1).ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
        let mut sessions = self.sessions.lock().map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        sessions.retain(|_, (_, owner, _, _)| owner != actor);
        let mut pending = self.personal_pending.lock().map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        pending.retain(|_, value| value.actor != actor);
        Ok(())
    }

    fn thread(self: &Arc<Self>, staff: &Staff, create: bool) -> Result<Arc<AsyncMutex<Thread>>, StatusCode> {
        let session = &staff.session;
        let generations = self.generations.lock().map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        if generations.get(&staff.actor).copied().unwrap_or(0) != staff.generation {
            return Err(StatusCode::FORBIDDEN);
        }
        let mut sessions = self.sessions.lock().map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        let now = Instant::now();
        sessions.retain(|_, (expiry, _, _, _)| *expiry > now);
        if let Some((_, _, _, thread)) = sessions.get(session) {
            return Ok(Arc::clone(thread));
        }
        if !create {
            return Err(StatusCode::GONE);
        }
        if sessions.len() >= MAX_SESSIONS {
            return Err(StatusCode::SERVICE_UNAVAILABLE);
        }
        let thread = Arc::new(AsyncMutex::new(Thread::new(None)?));
        let expires = now + TTL;
        sessions.insert(session.to_owned(), (expires, staff.actor.clone(), staff.generation, Arc::clone(&thread)));
        let gateway = Arc::downgrade(self);
        let session = session.to_owned();
        tokio::spawn(async move {
            tokio::time::sleep_until(expires.into()).await;
            if let Some(gateway) = gateway.upgrade()
                && let Ok(mut sessions) = gateway.sessions.lock()
                && sessions.get(&session).is_some_and(|(expiry, _, _, _)| *expiry == expires)
            {
                sessions.remove(&session);
            }
        });
        Ok(thread)
    }
}

pub(super) fn credential(path: &Path) -> Option<Secret> {
    use std::io::Read as _;
    let file = std::fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    let entry = std::fs::symlink_metadata(path).ok()?;
    if !entry.is_file() {
        return None;
    }
    if !meta.is_file() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
        if meta.dev() != entry.dev() || meta.ino() != entry.ino() || meta.permissions().mode() & 0o077 != 0 {
            return None;
        }
    }
    let mut bytes = zeroize::Zeroizing::new(Vec::with_capacity(66));
    file.take(66).read_to_end(&mut bytes).ok()?;
    let value = std::str::from_utf8(&bytes).ok()?;
    let value = value.strip_suffix('\n').unwrap_or(value);
    (value.len() == 64 && value.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))).then(|| Secret::from_string(value.into()))
}

fn opaque_id() -> Result<String, StatusCode> {
    linchpin_sealed_store::new_id().map_err(|_| StatusCode::SERVICE_UNAVAILABLE)
}

#[derive(PartialEq, Eq)]
struct Staff {
    actor: String,
    session: String,
    shell_tag: String,
    generation: u64,
}

pub(super) fn firm_id(value: &str) -> bool {
    value.strip_prefix("lpa_").is_some_and(|id| linchpin_sealed_store::check_id(id).is_ok())
}

async fn admit(state: &AppState, headers: &HeaderMap) -> Result<Staff, StatusCode> {
    let (token, actor, _) = identity(state, headers).await.map_err(|response| response.status())?;
    if !firm_id(&state.auth_installation_id) || actor.is_empty() {
        return Err(StatusCode::FORBIDDEN);
    }
    package_active(state, &token).await?;
    let session = session_tag(&format!("assistant-gateway\0{}\0{actor}\0{token}", state.auth_installation_id));
    Ok(Staff { actor, session, shell_tag: session_tag(&token), generation: 0 })
}
async fn admit_current(state: &AppState, headers: &HeaderMap, gateway: &AssistantGateway) -> Result<Staff, StatusCode> {
    let mut staff = admit(state, headers).await?;
    staff.generation = *gateway.generations.lock().map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?.get(&staff.actor).unwrap_or(&0);
    Ok(staff)
}

pub(super) async fn package_active(state: &AppState, token: &str) -> Result<(), StatusCode> {
    let plugins = state.plugins.as_ref().ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let staff = plugins.staff.as_ref().ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let request = Upstream {
        method: Method::Get,
        path: ACCESS.to_owned(),
        content_type: "application/json",
        bearer: String::new(),
        headers: vec![],
        body: Default::default(),
    };
    let reply = plugins::deliver(staff, &plugins.forward, token, request).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    match reply.status {
        204 if reply.body.is_empty() => Ok(()),
        403 | 404 => Err(StatusCode::FORBIDDEN),
        _ => Err(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn confirm_access(state: &AppState, headers: &HeaderMap, gateway: &AssistantGateway, staff: &Staff) -> Result<(), StatusCode> {
    if admit_current(state, headers, gateway).await.as_ref() == Ok(staff) {
        return Ok(());
    }
    if let Ok(mut sessions) = gateway.sessions.lock()
        && sessions.get(&staff.session).is_some_and(|(_, _, generation, _)| *generation == staff.generation)
    {
        sessions.remove(&staff.session);
    }
    Err(StatusCode::FORBIDDEN)
}

pub(super) fn routes(gateway: Arc<AssistantGateway>) -> Router<AppState> {
    let app = Router::new()
        .route(PANEL, get(open).post(send))
        .route("/app/research/synthesis", axum::routing::post(synthesis::submit))
        .merge(super::research::assisted_routes())
        .merge(mcp::routes(gateway.research.clone()))
        .merge(personal::routes());
    let app = if context::enabled() { app.route(DRAFT_CONTEXT, axum::routing::post(select_field)) } else { app };
    let app = if gateway.saved_copies { app.route(assistant_copies::PATH, get(assistant_copies::open).post(assistant_copies::change)) } else { app };
    app.layer(DefaultBodyLimit::max(3 * 8192 + 1024)).layer(Extension(gateway))
}

pub(super) fn personal_settings_status(token: &str) -> Option<&'static str> {
    PERSONAL_SETTINGS.try_with(|(tag, status)| (*tag == session_tag(token)).then_some(*status)).ok().flatten()
}

pub(super) fn placement(shell: &mut Shell, current: &str) {
    let Ok(tag) = AVAILABLE.try_with(Clone::clone) else { return };
    if (shell.tag.as_ref() == Some(&tag) || current == "draft-item" && shell.tag.is_none()) && !shell.app_tools.iter().any(|tool| tool.id == TOOL.id)
    {
        shell.tag = Some(tag);
        shell.app_tools.push(TOOL);
    }
}

pub(super) async fn menu(State((state, gateway)): State<(AppState, Arc<AssistantGateway>)>, request: Request, next: Next) -> Response {
    let path = request.uri().path();
    let headers = request.headers();
    let editor = request.method() == HttpMethod::POST
        && matches!(path, "/app/draft/open" | "/app/draft/new" | "/app/draft/version")
        && exact_origin(headers, &state.expected_hostname);
    let page = request.method() == HttpMethod::GET
        && path.starts_with("/app/")
        && !path.contains('.')
        && !path.contains("/api/")
        && !path.starts_with(PANEL)
        && !path.starts_with("/app/research");
    if (page || editor) && host_ok(headers, &state.expected_hostname) {
        let deadline = tokio::time::Instant::now() + Duration::from_millis(750);
        if let Ok(Ok(staff)) = tokio::time::timeout_at(deadline, admit_current(&state, headers, &gateway)).await {
            let health = gateway.clone();
            let healthy = matches!(tokio::time::timeout_at(deadline, tokio::task::spawn_blocking(move || ready(&health))).await, Ok(Ok(true)));
            // A service outage after admission must not hide the route to retry or enable the chat panel.
            let status = if !matches!(path, "/app/settings" | "/app/admin") {
                None
            } else if !healthy {
                Some("Unavailable · Retry")
            } else {
                match tokio::time::timeout_at(deadline, personal::available(&state, &gateway, headers, &staff)).await {
                    Ok(Ok(true)) => Some("Models and spending"),
                    Ok(Ok(false) | Err(StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED)) => None,
                    _ => Some("Unavailable · Retry"),
                }
            };
            let render = async { if healthy { AVAILABLE.scope(staff.shell_tag.clone(), next.run(request)).await } else { next.run(request).await } };
            return match status {
                Some(status) => PERSONAL_SETTINGS.scope((staff.shell_tag.clone(), status), render).await,
                None => render.await,
            };
        }
    }
    next.run(request).await
}

fn ready(gateway: &AssistantGateway) -> bool {
    credential(&gateway.credential_file).is_some() && gateway.probe.get(&gateway.health_url).call().is_ok_and(|reply| reply.status().as_u16() == 204)
}

fn upstream(method: Method, path: &str, bearer: String, body: Vec<u8>) -> Upstream {
    Upstream { method, path: path.to_owned(), content_type: "application/json", bearer, headers: vec![], body: body.into() }
}

struct Thread {
    pin: Option<tasks::Pin>,
    tasks: Option<tasks::Options>,
    parked: Vec<Thread>,
    profile_id: Option<String>,
    profiles: Vec<personal::PanelProfile>,
    personal_settings: bool,
    profiles_known: bool,
    profiles_unavailable_seen: bool,
    context: Option<Arc<context::DraftContext>>,
    proposal: Option<proposal::Pending>,
    matter: Option<matter::Selection>,
    id: String,
    request: String,
    revision: u64,
    turns: Vec<(String, String)>,
    pending: Option<(Question, String)>,
    source: Option<String>,
    copy: Option<assistant_copies::Saved>,
    copy_id: String,
    delete: Option<assistant_copies::Deletion>,
    draft: Option<String>,
    /// The Assistant service refuses more questions in this chat.
    closed: bool,
    deadline: Option<i64>,
}

const CHAT_CLOSED: &str = "Assistant can no longer continue this chat. Start a new one.";
const STILL_UNCONFIRMED: &str =
    "Assistant still cannot confirm the outcome. Your question may have been sent. Check your AI connection, then try the same question again.";

impl Thread {
    /// A chat that the service closed gives its unsent question and sample to the next chat. A question
    /// with an unknown result stays behind: a new request could send it two times.
    fn carry_refused_question(&mut self, next: &mut Self) {
        if self.closed && self.pending.is_none() {
            next.draft = self.draft.take();
            next.source = self.source.take().filter(|_| self.context.is_none());
        }
    }

    fn new(source: Option<String>) -> Result<Self, StatusCode> {
        Ok(Self {
            pin: None,
            tasks: None,
            parked: Vec::new(),
            profile_id: None,
            profiles: Vec::new(),
            personal_settings: false,
            profiles_known: false,
            profiles_unavailable_seen: false,
            matter: None,
            context: None,
            proposal: None,
            id: opaque_id()?,
            request: opaque_id()?,
            revision: 0,
            turns: Vec::new(),
            pending: None,
            source,
            copy: None,
            copy_id: opaque_id()?,
            delete: None,
            draft: None,
            closed: false,
            deadline: None,
        })
    }
    fn carry_profiles(&self, target: &mut Self) {
        target.pin.clone_from(&self.pin);
        target.tasks.clone_from(&self.tasks);
        target.profile_id.clone_from(&self.profile_id);
        target.profiles.clone_from(&self.profiles);
        target.personal_settings = self.personal_settings;
        target.profiles_known = self.profiles_known;
        target.profiles_unavailable_seen = self.profiles_unavailable_seen;
    }
    async fn refresh_profiles(
        &mut self,
        state: &AppState,
        gateway: &Arc<AssistantGateway>,
        headers: &HeaderMap,
        staff: &Staff,
    ) -> Result<bool, StatusCode> {
        match personal::panel_options(state, gateway, headers, staff).await {
            Ok((profiles, active, personal_settings, tasks)) => {
                let changed = (self.profiles_known || self.profiles_unavailable_seen) && self.profile_id != active;
                if changed {
                    let matter = self.matter.take();
                    let context = self.context.take();
                    *self = Self::new(None)?;
                    self.matter = matter;
                    self.context = context;
                    if self.context.is_some() {
                        self.source = Some(context::SOURCE.into());
                    }
                }
                let task_changed = self.update_tasks(tasks)?;
                self.profile_id = active;
                self.profiles = profiles;
                self.personal_settings = personal_settings;
                self.profiles_known = true;
                self.profiles_unavailable_seen = false;
                Ok(changed || task_changed)
            }
            Err(StatusCode::SERVICE_UNAVAILABLE) if !self.profiles_known => {
                self.profiles_unavailable_seen = true;
                Ok(false)
            }
            Err(code) => Err(code),
        }
    }
    async fn check_context(&mut self, state: &AppState, headers: &HeaderMap, staff: &Staff) -> Result<(), StatusCode> {
        if let Some(field) = &self.context
            && let Err(code) = field.recheck(state, headers, &staff.actor).await
        {
            *self = Self::new(None)?;
            return Err(code);
        }
        Ok(())
    }
    async fn check_matter(&mut self, gateway: &AssistantGateway, headers: &HeaderMap, staff: &Staff) -> Result<(), StatusCode> {
        if let Some(selection) = &self.matter
            && selection.verify(gateway, headers, &staff.actor).await.is_err()
        {
            *self = Self::new(None)?;
            return Err(StatusCode::FORBIDDEN);
        }
        Ok(())
    }

    fn ensure_current(&mut self) -> Result<(), StatusCode> {
        if self.deadline.is_some_and(|deadline| deadline <= chrono::Utc::now().timestamp()) {
            *self = Self::new(None)?;
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Submission {
    thread: String,
    request: String,
    revision: u64,
    source: String,
    question: String,
    action: Option<String>,
    company: Option<String>,
    matter: Option<String>,
    choice: Option<usize>,
}

#[derive(PartialEq, Eq, Clone, Serialize)]
struct Question {
    source: String,
    question: String,
}

#[derive(Serialize)]
struct Run<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    pin: Option<&'a tasks::Pin>,
    #[serde(skip_serializing_if = "Option::is_none")]
    profile_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    draft: Option<context::Evidence<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<&'a str>,
    firm: &'a str,
    staff: &'a str,
    session: &'a str,
    thread: &'a str,
    request: &'a str,
    revision: u64,
    #[serde(flatten)]
    question: &'a Question,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TurnReply {
    revision: u64,
    answer: Option<String>,
    status: TurnStatus,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum TurnStatus {
    Complete,
    Insufficient,
    Invalid,
    Failed,
}

async fn open(State(state): State<AppState>, Extension(gateway): Extension<Arc<AssistantGateway>>, headers: HeaderMap) -> Response {
    let result = async {
        let staff = admit_current(&state, &headers, &gateway).await?;
        let thread = gateway.thread(&staff, true)?;
        let mut thread = thread.try_lock().map_err(|_| StatusCode::CONFLICT)?;
        thread.ensure_current()?;
        thread.refresh_profiles(&state, &gateway, &headers, &staff).await?;
        thread.check_matter(&gateway, &headers, &staff).await?;
        thread.check_context(&state, &headers, &staff).await?;
        confirm_access(&state, &headers, &gateway, &staff).await?;
        Ok(render(&thread, "", &gateway))
    }
    .await;
    result.unwrap_or_else(refusal)
}

async fn send(
    State(state): State<AppState>,
    Extension(gateway): Extension<Arc<AssistantGateway>>,
    headers: HeaderMap,
    form: Result<Form<Submission>, FormRejection>,
) -> Response {
    let result = async {
        if !exact_origin(&headers, &state.expected_hostname) {
            return Err(StatusCode::FORBIDDEN);
        }
        let staff = admit_current(&state, &headers, &gateway).await?;
        let Form(form) = form.map_err(|_| StatusCode::BAD_REQUEST)?;
        let thread = gateway.thread(&staff, false)?;
        let mut thread = thread.try_lock().map_err(|_| StatusCode::CONFLICT)?;
        thread.ensure_current()?;
        if form.thread != thread.id || form.request != thread.request || form.revision != thread.revision {
            return Err(StatusCode::CONFLICT);
        }
        if thread.refresh_profiles(&state, &gateway, &headers, &staff).await? {
            return Err(StatusCode::CONFLICT);
        }
        if form.action.as_deref() == Some("switch_task") {
            thread.check_matter(&gateway, &headers, &staff).await?;
            thread.check_context(&state, &headers, &staff).await?;
            thread.switch_task(form.choice.ok_or(StatusCode::BAD_REQUEST)?)?;
            thread.check_matter(&gateway, &headers, &staff).await?;
            thread.check_context(&state, &headers, &staff).await?;
            confirm_access(&state, &headers, &gateway, &staff).await?;
            return Ok(render(&thread, "Task selected. No question was sent.", &gateway));
        }
        if !thread.allowed_task() && form.action.as_deref() != Some("clear") {
            return Err(StatusCode::FORBIDDEN);
        }
        if !thread.profiles.is_empty() && thread.profile_id.is_none() && matches!(form.action.as_deref(), None | Some("send")) {
            return Err(StatusCode::FORBIDDEN);
        }
        if matches!(form.action.as_deref(), Some("preview" | "append")) {
            return proposal::handle(&state, &headers, &gateway, &staff, &mut thread, form).await;
        }
        thread.proposal = None;
        let notice = turn(&state, &gateway, &headers, &staff, &mut thread, form).await?;
        Ok(render(&thread, notice, &gateway))
    }
    .await;
    result.unwrap_or_else(refusal)
}

async fn turn(
    state: &AppState,
    gateway: &Arc<AssistantGateway>,
    headers: &HeaderMap,
    staff: &Staff,
    thread: &mut Thread,
    form: Submission,
) -> Result<&'static str, StatusCode> {
    match form.action.as_deref() {
        Some("clear") => {
            let mut next = Thread::new(None)?;
            thread.carry_profiles(&mut next);
            next.pin = None;
            next.update_tasks(thread.tasks.clone())?;
            thread.carry_refused_question(&mut next);
            *thread = next;
            return Ok("Started a new temporary chat.");
        }
        Some("matter") => {
            let selection = matter::Selection::select(
                gateway,
                headers,
                &staff.actor,
                form.company.ok_or(StatusCode::BAD_REQUEST)?,
                form.matter.ok_or(StatusCode::BAD_REQUEST)?,
            )
            .await?;
            confirm_access(state, headers, gateway, staff).await?;
            let mut next = Thread::new(None)?;
            thread.carry_profiles(&mut next);
            next.pin = None;
            next.update_tasks(thread.tasks.clone())?;
            thread.carry_refused_question(&mut next);
            *thread = next;
            thread.matter = Some(selection);
            return Ok("Started a temporary matter chat.");
        }
        Some("send") | None => {}
        Some(_) => return Err(StatusCode::BAD_REQUEST),
    }
    thread.check_matter(gateway, headers, staff).await?;
    thread.check_context(state, headers, staff).await?;
    if thread.closed {
        return Ok(CHAT_CLOSED);
    }
    let question = Question { source: form.source, question: form.question.trim().to_owned() };
    let valid_source = if thread.context.is_some() { question.source == context::SOURCE } else { sources().any(|(id, _)| id == question.source) };
    if !valid_source {
        return Err(StatusCode::BAD_REQUEST);
    }
    if thread.turns.len() >= MAX_TURNS {
        return Err(StatusCode::GONE);
    }
    if question.question.is_empty() {
        return Ok("Enter a question before sending.");
    }
    if question.question.len() > MAX_QUESTION {
        // HTML maxlength counts UTF-16 units. Keep a browser-sized draft for correction.
        if question.question.encode_utf16().count() > MAX_QUESTION {
            return Err(StatusCode::BAD_REQUEST);
        }
        thread.draft = Some(question.question);
        return Ok("Shorten your question. Some characters take more than one byte of the 2,048-byte limit.");
    }
    if thread.pending.as_ref().is_some_and(|(pending, _)| pending != &question) {
        return Err(StatusCode::CONFLICT);
    }
    if thread.source.as_ref().is_some_and(|source| source != &question.source) {
        let mut next = Thread::new(Some(question.source.clone()))?;
        thread.carry_profiles(&mut next);
        next.parked = std::mem::take(&mut thread.parked);
        next.matter = thread.matter.take();
        *thread = next;
    } else {
        thread.source = Some(question.source.clone());
    }
    let next_request = opaque_id()?;
    let body = serde_json::to_vec(&Run {
        pin: thread.pin.as_ref(),
        profile_id: thread.profile_id.as_deref(),
        draft: thread.context.as_deref().map(context::DraftContext::evidence),
        project: thread.matter.as_ref().map(|m| m.project.as_str()),
        firm: &state.auth_installation_id,
        staff: &staff.actor,
        session: &staff.session,
        thread: &thread.id,
        request: thread.pending.as_ref().map_or(&thread.request, |(_, id)| id),
        revision: thread.revision,
        question: &question,
    })
    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    // An earlier try had an unknown result. A refusal of this try does not say that the question was not sent.
    let unconfirmed = thread.pending.is_some();
    thread.pending.get_or_insert_with(|| (question.clone(), thread.request.clone()));
    thread.draft = None;
    let remote = Arc::clone(gateway);
    let reply = tokio::task::spawn_blocking(move || forward_json::<TurnReply>(&remote, "/v1/turn", body))
        .await
        .unwrap_or(Err(StatusCode::SERVICE_UNAVAILABLE));
    confirm_access(state, headers, gateway, staff).await?;
    thread.check_matter(gateway, headers, staff).await?;
    thread.check_context(state, headers, staff).await?;
    if thread.deadline.is_some_and(|deadline| deadline <= chrono::Utc::now().timestamp()) {
        thread.ensure_current()?;
        return Err(StatusCode::GONE);
    }
    let reply = match reply {
        Ok(reply) => reply,
        Err(StatusCode::SERVICE_UNAVAILABLE) => {
            thread.draft = Some(question.question);
            return Ok("Assistant could not confirm the outcome. Try the same question again.");
        }
        Err(StatusCode::TOO_MANY_REQUESTS | StatusCode::FORBIDDEN) if unconfirmed => {
            thread.draft = Some(question.question);
            return Ok(STILL_UNCONFIRMED);
        }
        Err(StatusCode::TOO_MANY_REQUESTS) => {
            thread.pending = None;
            thread.request = next_request;
            thread.draft = Some(question.question);
            return Ok(
                "Your question was not sent to the AI provider. The spending limit or request capacity was reached. Check your AI connection settings.",
            );
        }
        Err(StatusCode::FORBIDDEN) => {
            thread.pending = None;
            thread.request = next_request;
            thread.draft = Some(question.question);
            return Ok("Your question was not sent. Check your session and AI connection access.");
        }
        Err(StatusCode::CONFLICT) => {
            if !unconfirmed {
                thread.pending = None;
            }
            thread.request = next_request;
            thread.draft = Some(question.question);
            thread.closed = true;
            return Ok(CHAT_CLOSED);
        }
        Err(status) => return Err(status),
    };
    let notice = match (reply.status, reply.answer) {
        (TurnStatus::Complete, Some(answer))
            if Some(reply.revision) == thread.revision.checked_add(1)
                && !answer.trim().is_empty()
                && answer.len() <= MAX_ANSWER
                && !answer.contains(&staff.session) =>
        {
            thread.turns.push((question.question, answer));
            ANSWER_READY
        }
        (TurnStatus::Insufficient, None) if reply.revision == thread.revision => "The selected sample does not support an answer.",
        (TurnStatus::Invalid, None) if reply.revision == thread.revision => "Assistant could not verify the answer.",
        (TurnStatus::Failed, None) if reply.revision == thread.revision => "Assistant could not complete the request.",
        _ => return Err(StatusCode::BAD_GATEWAY),
    };
    thread.pending = None;
    thread.request = next_request;
    thread.revision = reply.revision;
    Ok(notice)
}

fn forward_json<T: DeserializeOwned>(gateway: &AssistantGateway, path: &str, body: Vec<u8>) -> Result<T, StatusCode> {
    let _worker = gateway.workers.try_acquire().map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let key = credential(&gateway.credential_file).ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let reply = gateway.runtime.forward(upstream(Method::Post, path, key.expose().to_owned(), body)).map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    match reply.status {
        200 => {
            let reply: serde_json::Value = serde_json::from_slice(&reply.body).map_err(|_| StatusCode::BAD_GATEWAY)?;
            if reply.to_string().contains(key.expose()) {
                return Err(StatusCode::BAD_GATEWAY);
            }
            serde_json::from_value(reply).map_err(|_| StatusCode::BAD_GATEWAY)
        }
        400 => Err(StatusCode::BAD_REQUEST),
        403 => Err(StatusCode::FORBIDDEN),
        409 => Err(StatusCode::CONFLICT),
        429 => Err(StatusCode::TOO_MANY_REQUESTS),
        _ => Err(StatusCode::SERVICE_UNAVAILABLE),
    }
}

fn sources() -> impl Iterator<Item = (&'static str, &'static str)> {
    super::chat::sample_options()
}

// Only the host's numbered excerpts can supply a link. Keep all model text inert.
fn cited_answer(answer: &str, passages: &[(&str, &str)]) -> String {
    let mut html = chat_message("Assistant", answer);
    for (index, (label, _)) in passages.iter().enumerate() {
        let number = index + 1;
        if answer.contains(&format!("[{number}]")) {
            html.push_str(&format!(r##"<a class="assistant-citation" href="#assistant-source-{number}">[{number}] {}</a>"##, html_escape(label)));
        }
    }
    html
}

#[test]
fn citations_link_only_to_known_excerpts_once_per_answer() {
    let html = cited_answer("<a href='/fake'>[2]</a> [2] [3]", &[("First", ""), ("Second & last", "")]);
    assert_eq!(html.matches("<a ").count(), 1);
    assert!(html.contains(r##"href="#assistant-source-2">[2] Second &amp; last</a>"##));
    assert!(html.contains("&lt;a"));
}

fn render(thread: &Thread, notice: &str, gateway: &AssistantGateway) -> Response {
    let draft_passage = thread.context.as_ref().map(|field| [field.passage()]);
    let passages = draft_passage
        .as_ref()
        .map(|passage| passage.as_slice())
        .or_else(|| thread.source.as_deref().and_then(super::chat::sample_passages))
        .unwrap_or_default();
    let mut turns = String::new();
    for (index, (question, answer)) in thread.turns.iter().enumerate() {
        turns.push_str(&chat_message("You", question));
        let response = cited_answer(answer, passages);
        if notice == ANSWER_READY && index + 1 == thread.turns.len() {
            turns.push_str(&format!(r#"<div id="assistant-latest" tabindex="-1">{response}</div>"#));
        } else {
            turns.push_str(&response);
        }
    }
    let target = if notice == ANSWER_READY { "" } else { r#" id="assistant-latest" tabindex="-1""# };
    let notice = if notice.is_empty() { String::new() } else { format!(r#"<p role="status"{target}>{}</p>"#, html_escape(notice)) };
    let clear = Button::quiet("Start new chat").sends("action", "clear").attr("formnovalidate", "");
    let fields = format!(
        "<input type=\"hidden\" name=\"thread\" value=\"{}\"><input type=\"hidden\" name=\"request\" value=\"{}\">\
         <input type=\"hidden\" name=\"revision\" value=\"{}\">",
        thread.id, thread.request, thread.revision
    );
    // A closed chat sends nothing, so the way to the next chat stays when its task is not available.
    let controls = if thread.closed {
        let question = html_escape(thread.draft.as_deref().unwrap_or(""));
        let result = if thread.pending.is_some() {
            "Assistant could not confirm the outcome of this question. It may have been sent, so it does not go to the new chat."
        } else {
            "This question was not answered. It goes with you to the new chat."
        };
        format!(
            "<p>{result}</p><blockquote>{question}</blockquote>\
             <input type=\"hidden\" name=\"source\" value=\"\"><input type=\"hidden\" name=\"question\" value=\"\">{clear}"
        )
    } else if !thread.allowed_task() {
        String::new()
    } else if thread.turns.len() == MAX_TURNS {
        format!(
            "<p>This temporary chat is full.</p><input type=\"hidden\" name=\"source\" value=\"\"><input type=\"hidden\" name=\"question\" value=\"\">{clear}"
        )
    } else {
        let selected = thread.source.as_deref();
        let options: String = sources()
            .map(|(id, label)| {
                format!("<option value=\"{id}\"{}>{}</option>", if selected == Some(id) { " selected" } else { "" }, html_escape(label))
            })
            .collect();
        let draft = thread.pending.as_ref().map(|(question, _)| question.question.as_str()).or(thread.draft.as_deref()).unwrap_or("");
        let input = composer("question", "Question", draft, MAX_QUESTION, 2);
        let send = Button::main("Send").sends("action", "send").attr("formaction", &format!("{PANEL}#assistant-latest"));
        if thread.context.is_some() {
            format!(r#"<input type="hidden" name="source" value="{}">{input}{send}{clear}"#, context::SOURCE)
        } else {
            format!(
                "<label for=\"assistant-source\">Sample source</label><select id=\"assistant-source\" name=\"source\">{options}</select>\
             <p>Changing the sample starts a new chat.</p>{input}{send}{clear}"
            )
        }
    };
    let connections = if thread.personal_settings {
        r#"<a href="/app/settings/ai" target="_blank" rel="noopener" aria-label="My AI connections (opens in a new tab)">My AI connections</a>"#
    } else {
        ""
    };
    let profile = if thread.tasks.is_some() {
        thread.task_picker(&fields) + connections
    } else {
        let active = thread
            .profiles
            .iter()
            .find(|p| p.available && Some(&p.id) == thread.profile_id.as_ref())
            .map(|p| format!("<p>{}</p>", html_escape(&p.label)))
            .unwrap_or_default();
        active + connections
    };
    let form = format!("<form method=\"post\" action=\"{PANEL}\">{fields}{controls}</form>");
    let excerpts = if let Some([(title, text)]) = draft_passage {
        format!(r#"<p id="assistant-source-1" tabindex="-1">{title} [1]</p><blockquote>{}</blockquote>"#, html_escape(text))
    } else if passages.is_empty() {
        String::new()
    } else {
        let rows: String = passages
            .iter()
            .enumerate()
            .map(|(index, (label, text))| {
                let number = index + 1;
                format!(r#"<dt id="assistant-source-{number}" tabindex="-1">[{number}] {}</dt><dd>{}</dd>"#, html_escape(label), html_escape(text))
            })
            .collect();
        format!("<details><summary>Review sample excerpts</summary><dl>{rows}</dl></details>")
    };
    let legacy = if gateway.research.is_some() { format!(r#"<a href="{}">Search Research</a>"#, mcp::SEARCH) } else { String::new() };
    let research = format!(
        r#"<div data-research-legacy>{legacy}</div>
        <details data-research-proposal hidden><summary>Propose a lookup</summary>
        <p>Enter only the terms you want to review. No chat or document text is included.</p>
        <div class="field"><label for="assistant-lookup">Provider and action</label><select id="assistant-lookup"></select></div>
        <div data-research-inputs></div>{}</details>"#,
        Button::soft("Review in Research")
    );
    let matter = if gateway.register.is_some() { matter::controls(thread.matter.as_ref(), &fields) } else { String::new() };
    let proposal = proposal::controls(thread);
    let copies = if gateway.saved_copies && thread.context.is_none() { assistant_copies::controls(thread) } else { String::new() };
    let expiry = if thread.deadline.is_some() {
        "This temporary chat expires after 15 minutes or when its saved copy expires, whichever comes first."
    } else {
        "This temporary chat expires after 15 minutes."
    };
    frame(
        StatusCode::OK,
        &format!(
            r#"<div class="assistant-conversation">
            <section class="assistant-transcript" aria-label="Conversation" tabindex="0"><p>Use invented text only. {expiry}</p>{profile}{matter}{turns}{notice}{excerpts}</section>
            <div class="assistant-compose">{form}{proposal}{copies}{research}</div></div>"#
        ),
    )
}

fn refusal(status: StatusCode) -> Response {
    let message = match status {
        StatusCode::CONFLICT => "The chat changed or is busy. Reopen it before sending again.",
        StatusCode::GONE => "The chat expired. Reopen Assistant to start again.",
        StatusCode::BAD_REQUEST => "Choose a sample and enter a question.",
        StatusCode::TOO_MANY_REQUESTS => "The spending limit or request capacity was reached. Check your AI connection settings.",
        _ => "Check your session and Assistant access.",
    };
    frame(status, &format!("<h1>Assistant unavailable</h1><p>{message}</p><p><a href=\"{PANEL}\">Reopen Assistant</a></p>"))
}

fn frame(status: StatusCode, content: &str) -> Response {
    let mut response = html(
        status,
        format!(
            "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
             <title>Assistant</title><link rel=\"stylesheet\" href=\"/app/shell.css\"></head><body><main>{content}</main></body></html>"
        ),
    )
    .into_response();
    response.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'self'; script-src 'none'; frame-ancestors 'self'; base-uri 'none'; form-action 'self'"),
    );
    response
}

#[cfg(all(unix, test))]
#[test]
fn credentials_require_private_regular_files() {
    use std::os::unix::fs::{PermissionsExt as _, symlink};
    let dir = tempfile::tempdir().unwrap();
    let file = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
    std::fs::write(file.path(), "a".repeat(64)).unwrap();
    assert!(credential(file.path()).is_some());
    let link = dir.path().join("link");
    symlink(file.path(), &link).unwrap();
    assert!(credential(&link).is_none());
    file.as_file().set_permissions(std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(credential(file.path()).is_none());
}

pub(super) const DRAFT_CONTEXT: &str = "/app/assistant/panel/draft";
pub(super) fn draft_context_picker(document: &str, revision: u64, details: &serde_json::Map<String, serde_json::Value>) -> String {
    if !context::enabled() || AVAILABLE.try_with(|_| ()).is_err() {
        return String::new();
    }
    let fields = context::choices(details);
    if fields.is_empty() {
        return String::new();
    }
    let options: String = fields
        .into_iter()
        .map(|field| {
            let value = html_escape(field);
            let label = html_escape(&field.replace('_', " "));
            format!(r#"<option value="{value}">{label}</option>"#)
        })
        .collect();
    let document = html_escape(document);
    let review = Button::soft("Review saved field in Assistant").submit().attr("form", "draft-assistant-field");
    format!(
        r#"<details><summary>Assistant context</summary>
        <input type="hidden" form="draft-assistant-field" name="document" value="{document}"><input type="hidden" form="draft-assistant-field" name="revision" value="{revision}">
        <label>Saved text field <select form="draft-assistant-field" name="field">{options}</select></label>
        <p>Open Assistant in the right panel to review. This starts a fresh temporary chat and clears the previous chat and unsent question. The field is sent only after review and Send.</p>{review}</details>"#
    )
}

async fn select_field(
    State(state): State<AppState>,
    Extension(gateway): Extension<Arc<AssistantGateway>>,
    headers: HeaderMap,
    Form(selection): Form<context::Selection>,
) -> Response {
    let result = async {
        if !exact_origin(&headers, &state.expected_hostname) {
            return Err(StatusCode::FORBIDDEN);
        }
        let staff = admit_current(&state, &headers, &gateway).await?;
        let thread = gateway.thread(&staff, true)?;
        let mut thread = thread.try_lock().map_err(|_| StatusCode::CONFLICT)?;
        let context = context::DraftContext::open(&state, &headers, &staff.actor, selection).await?;
        confirm_access(&state, &headers, &gateway, &staff).await?;
        let mut next = Thread::new(Some(context::SOURCE.into()))?;
        thread.carry_profiles(&mut next);
        next.context = Some(Arc::new(context));
        *thread = next;
        Ok(render(&thread, "Review the saved field before sending.", &gateway))
    }
    .await;
    result.unwrap_or_else(refusal)
}

#[tokio::test]
async fn assistant_and_time_keep_independent_placements() {
    use super::{TIME_TOOL, page};
    let mut shell = Shell::guest().signed_in("synthetic");
    shell.time = true;
    shell.app_tools.push(TIME_TOOL);
    for (token, present) in [("synthetic", true), ("another-session", false)] {
        let response = AVAILABLE.scope(session_tag(token), async { page(StatusCode::OK, "Home", "home", &shell, "<h1>Home</h1>") }).await;
        let body = axum::body::to_bytes(response.into_body(), 128_000).await.unwrap();
        let html = std::str::from_utf8(&body).unwrap();
        assert_eq!(html.matches(r#"id="tool-assistant""#).count(), usize::from(present));
        assert_eq!(html.matches(r#"id="tool-time""#).count(), 1);
        assert!(html.contains(r#"href="/app/time""#));
    }
}
