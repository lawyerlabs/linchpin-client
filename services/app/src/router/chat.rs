//! Temporary chat over an immutable set of synthetic passages.
use super::{
    AppDestination, AppState, AppTool, Button, Message, Shell, exact_origin, host_ok, html, html_escape, identity, navigation, page, session_cookie,
    session_tag,
};
use crate::assistant::{AssistantMode, AssistantState, assistant_entitled};
use axum::{
    Extension, Form, Router,
    extract::{DefaultBodyLimit, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode as Code, header},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::get,
};
mod samples;
mod saved;
#[cfg(test)]
mod tools;
use super::ui::chat_message;
use linchpin_assistant::Skill;
use linchpin_auth_client::Secret;
use linchpin_chat::{Attempt, Outcome as RunOutcome, Phase, Session, Stop, TokenBudget, Turn};
use linchpin_guard::Pipeline;
use linchpin_html::conversation::{artifact, composer, generation};
use samples::{AGREEMENT, SAMPLES, Sample};
use saved::{Action, Archive, Outcome};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub(super) fn sample_options() -> impl Iterator<Item = (&'static str, &'static str)> {
    SAMPLES.iter().map(|sample| (sample.id, sample.label))
}

pub(super) fn sample_passages(id: &str) -> Option<&'static [(&'static str, &'static str)]> {
    Sample::resolve(id).map(|sample| sample.passages)
}

const HOME: &str = "/app/chat";
const PANEL: &str = "/app/chat/panel";
const TTL: Duration = Duration::from_secs(900);
const MAX_SESSIONS: usize = 64;
const MAX_REQUESTS: usize = 32;
static WORKERS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
const MAX_INPUT: usize = 2048;
const BUDGET: usize = 32768;
const TOOL: AppTool = AppTool {
    id: "assistant",
    label: "Assistant",
    glyph: r#"<path d="M3 4h18v13H9l-6 4zM7 9h10M7 12h6"/>"#,
    status: "",
    phone_bar: false,
    panel: r#"<section class="tool-panel" id="tool-assistant" data-tool="assistant" aria-label="Assistant" hidden>
<div class="product-panel-heading"><h2 tabindex="-1">Assistant</h2></div>
<iframe title="Temporary chat" loading="lazy" width="100%" height="730" src="/app/chat/panel"></iframe></section>"#,
};

tokio::task_local! {static AVAILABLE:String;}

pub(super) fn placements(original: &Shell, current: &str) -> Option<Shell> {
    let tag = AVAILABLE.try_with(Clone::clone).ok()?;
    if original.tag.is_none() && current != "draft-item" {
        return None;
    }
    let mut shell = original.clone();
    shell.tag = Some(tag);
    shell.app_destinations.push(AppDestination { id: "chat", label: "Chat", href: HOME });
    shell.app_tools.push(TOOL);
    Some(shell)
}

pub(super) async fn menu(State(s): State<AppState>, request: Request, next: Next) -> Response {
    let path = request.uri().path();
    if path.starts_with("/app/")
        && !path.contains('.')
        && !path.contains("/api/")
        && !path.starts_with(HOME)
        && configured(&s)
        && host_ok(request.headers(), &s.expected_hostname)
        && let Ok(Ok(key)) = tokio::time::timeout(Duration::from_secs(2), authorize(&s, request.headers())).await
    {
        return AVAILABLE.scope(key.0, next.run(request)).await;
    }
    next.run(request).await
}

type Key = (String, String);
#[derive(Clone)]
struct Store {
    threads: Arc<Mutex<HashMap<Key, Thread>>>,
    archive: Option<Archive>,
    archive_slot: Arc<tokio::sync::Semaphore>,
    models: Arc<Vec<Arc<AssistantState>>>,
}
impl Store {
    fn discard(&self, key: &Key, id: &str) {
        if let Ok(mut all) = self.threads.lock()
            && all.get(key).is_some_and(|thread| thread.id == id)
        {
            all.remove(key);
        }
    }
}

fn configured(s: &AppState) -> bool {
    matches!(s.assistant.as_ref().map(|a| &a.mode), Some(AssistantMode::Loopback { .. }))
}

async fn authorize(s: &AppState, headers: &HeaderMap) -> Result<Key, Code> {
    let (token, actor, _) = identity(s, headers).await.map_err(|r| r.status())?;
    let Some(a) = s.assistant.as_ref().filter(|_| configured(s)) else { return Err(Code::FORBIDDEN) };
    if token.trim().is_empty() || actor.trim().is_empty() || s.auth_installation_id.trim().is_empty() {
        return Err(Code::FORBIDDEN);
    }
    let tag = session_tag(&token);
    if !assistant_entitled(s, a, Secret::from_string(token)).await {
        return Err(Code::FORBIDDEN);
    }
    Ok((tag, actor))
}

struct Active {
    question: String,
    run: u64,
}
struct Thread {
    model: usize,
    sample: &'static Sample,
    expires: Instant,
    id: String,
    nonce: String,
    history: Session,
    requests: HashSet<String>,
    active: Option<Active>,
    status: Status,
    feedback: Option<&'static str>,
    reuse_notice: bool,
    input_bytes: usize,
    answer_bytes: usize,
    last_usage: Option<linchpin_llm::Usage>,
    searches: usize,
    matches: Option<Vec<usize>>,
    draft: String,
    omitted: u64,
}
#[derive(Clone, Copy)]
enum Status {
    Empty,
    Pending,
    Complete,
    Cancelled,
    Invalid,
    Timeout,
    Failed,
}

fn nonce() -> Result<String, Code> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
impl Thread {
    fn new() -> Result<Self, Code> {
        Ok(Self {
            model: 0,
            sample: &AGREEMENT,
            expires: Instant::now() + TTL,
            id: nonce()?,
            nonce: nonce()?,
            history: Session::new(8, BUDGET, MAX_REQUESTS),
            requests: HashSet::new(),
            active: None,
            status: Status::Empty,
            feedback: None,
            reuse_notice: false,
            input_bytes: 0,
            answer_bytes: 0,
            last_usage: None,
            searches: 0,
            matches: None,
            draft: String::new(),
            omitted: 0,
        })
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SendForm {
    version: u8,
    thread: String,
    revision: u64,
    request: String,
    action: String,
    #[serde(default)]
    question: String,
    #[serde(default)]
    source: String,
}

// One immutable registry per router. Only ordinals cross the browser boundary.
fn local_models(default: Arc<AssistantState>, config: &str) -> Option<Vec<Arc<AssistantState>>> {
    let entries: Vec<crate::config::AssistantLoopbackConfig> = serde_json::from_str(config).ok()?;
    let mut models = vec![default];
    for entry in entries {
        let state = AssistantState::loopback(&entry.base_url, &entry.model)?;
        if state.label() != entry.model || models.iter().any(|m| m.label().eq_ignore_ascii_case(state.label())) {
            return None;
        }
        models.push(state);
    }
    Some(models)
}

pub(super) fn routes(state: &AppState) -> Router<AppState> {
    let models = state
        .assistant
        .clone()
        .filter(|_| configured(state))
        .and_then(|default| {
            let config = match std::env::var("LINCHPIN_CHAT_LOCAL_MODELS") {
                Ok(config) => config,
                Err(std::env::VarError::NotPresent) => "[]".to_owned(),
                Err(_) => return None,
            };
            local_models(default, &config)
        })
        .unwrap_or_default();
    let store = Store {
        threads: Arc::default(),
        archive: Archive::configured(),
        archive_slot: Arc::new(tokio::sync::Semaphore::new(1)),
        models: Arc::new(models),
    };
    Router::new()
        .route(HOME, get(open_home).post(change))
        .route(PANEL, get(open).post(change))
        .route("/app/assistant/api/v1/chat", axum::routing::post(change))
        .layer(DefaultBodyLimit::max(12288))
        .layer(Extension(store))
}
async fn open_home(State(s): State<AppState>, Extension(store): Extension<Store>, headers: HeaderMap) -> Response {
    let key = match admitted_key(&s, &store, &headers, false).await {
        Ok(key) => key,
        Err(response) => return *response,
    };
    let launch = Button::main("Open Assistant").attr("data-open-tool", "assistant").attr("aria-controls", "tool-assistant");
    chat_page(&s, &headers, &key, &format!("<h1>Chat</h1><p>Use invented text only in this pilot.</p>{launch}")).await
}

async fn chat_page(s: &AppState, headers: &HeaderMap, key: &Key, body: &str) -> Response {
    let shell = Shell::read(s).await.signed_in(&session_cookie(headers).unwrap_or_default());
    AVAILABLE.scope(key.0.clone(), async { navigation(page(Code::OK, "Chat", "chat", &shell, body), headers, &key.0) }).await
}

async fn open(State(s): State<AppState>, Extension(store): Extension<Store>, headers: HeaderMap) -> Response {
    handle(s, store, headers, None).await
}
async fn change(
    State(s): State<AppState>,
    Extension(store): Extension<Store>,
    headers: HeaderMap,
    uri: axum::http::Uri,
    Form(input): Form<SendForm>,
) -> Response {
    if !exact_origin(&headers, &s.expected_hostname) || uri.query().is_some() {
        return Code::FORBIDDEN.into_response();
    }
    if uri.path() == HOME
        && let Some((kind @ ("view" | "review"), number)) = input.action.split_once('-')
    {
        let key = match admitted_key(&s, &store, &headers, false).await {
            Ok(key) => key,
            Err(response) => return *response,
        };
        let Some(index) = number.parse::<usize>().ok().and_then(|n| n.checked_sub(1)) else {
            return Code::BAD_REQUEST.into_response();
        };
        let body = {
            let Ok(all) = store.threads.lock() else { return Code::SERVICE_UNAVAILABLE.into_response() };
            let Some(thread) = all.get(&key).filter(|t| t.expires > Instant::now() && t.id == input.thread) else {
                return Code::GONE.into_response();
            };
            if input.version != 1 || input.source != thread.sample.id || !input.question.is_empty() {
                return Code::BAD_REQUEST.into_response();
            }
            if input.request != thread.nonce || input.revision != thread.history.revision() {
                return Code::CONFLICT.into_response();
            }
            if kind == "review" {
                let Some(turn) = thread.history.turns().nth(index) else { return Code::BAD_REQUEST.into_response() };
                let mut body = format!(
                    r#"<h1>Review answer {}</h1><p>Generated text. Check against the selected excerpts before copying. No document has changed.</p>
                    <label>Answer to copy<textarea readonly rows="10">{}</textarea></label><h2>Synthetic evidence</h2>"#,
                    index + 1,
                    html_escape(&turn.answer)
                );
                for (i, (title, text)) in thread.sample.passages.iter().enumerate() {
                    body.push_str(&format!("<h3>[{}] {}</h3><blockquote>{}</blockquote>", i + 1, html_escape(title), html_escape(text)));
                }
                body
            } else {
                let Some((title, text)) = thread.sample.passages.get(index) else { return Code::BAD_REQUEST.into_response() };
                format!(
                    "<h1>{}</h1><p>Synthetic source</p><blockquote>{}</blockquote><p>Close this tab to return to your question.</p>",
                    html_escape(title),
                    html_escape(text)
                )
            }
        };
        return chat_page(&s, &headers, &key, &body).await;
    }
    handle(s, store, headers, Some(input)).await
}

fn forget(store: &Store, headers: &HeaderMap) {
    if let Some(token) = session_cookie(headers)
        && let Ok(mut all) = store.threads.lock()
    {
        let tag = session_tag(&token);
        all.retain(|(session, _), _| session != &tag);
    }
}

async fn admitted_key(s: &AppState, store: &Store, headers: &HeaderMap, panel: bool) -> Result<Key, Box<Response>> {
    if !host_ok(headers, &s.expected_hostname) {
        return Err(Box::new(Code::MISDIRECTED_REQUEST.into_response()));
    }
    match authorize(s, headers).await {
        Ok(key) => {
            let mut all = store.threads.lock().map_err(|_| Box::new(Code::SERVICE_UNAVAILABLE.into_response()))?;
            let now = Instant::now();
            all.retain(|k, t| t.expires > now && (k.0 != key.0 || k.1 == key.1));
            Ok(key)
        }
        Err(code) => {
            forget(store, headers);
            Err(Box::new(refusal(panel, code, "<h1>Chat unavailable</h1><p>Check your session and Chat access.</p>")))
        }
    }
}

async fn handle(s: AppState, store: Store, headers: HeaderMap, form: Option<SendForm>) -> Response {
    let key = match admitted_key(&s, &store, &headers, true).await {
        Ok(key) => key,
        Err(response) => return *response,
    };
    if store.models.is_empty() {
        return refusal(true, Code::SERVICE_UNAVAILABLE, "<h1>Chat unavailable</h1><p>Check the configured local models.</p>");
    }
    let action = |all: &mut HashMap<Key, Thread>| -> Result<_, Code> {
        let fresh = !all.contains_key(&key);
        if fresh {
            if form.is_some() {
                return Err(Code::GONE);
            }
            if all.len() >= MAX_SESSIONS {
                return Err(Code::TOO_MANY_REQUESTS);
            }
            all.insert(key.clone(), Thread::new()?);
        }
        let thread = all.get_mut(&key).ok_or(Code::GONE)?;
        let before = thread.id.clone();
        // Reserve before changing the thread. A dropped HTTP request cannot reorder database writes.
        let slot = if form.as_ref().is_some_and(|input| matches!(input.action.as_str(), "save" | "copies") || Action::is_management(&input.action)) {
            if store.archive.is_none() {
                return Err(Code::FORBIDDEN);
            }
            Some(store.archive_slot.clone().try_acquire_owned().map_err(|_| Code::TOO_MANY_REQUESTS)?)
        } else {
            None
        };
        let mut private = None;
        let work = if let Some(input) = form { thread.apply(input, &mut private, &store.models)? } else { None };
        if private.is_some() {
            thread.nonce = nonce()?;
        }
        let reset = fresh || before != thread.id;
        Ok((
            thread.id.clone(),
            if private.is_none() { thread.render(&store.models, store.archive.as_ref(), "") } else { String::new() },
            work,
            reset,
            private.zip(slot).map(|op| {
                (op, thread.nonce.clone(), format!(r#"{}<input type="hidden" name="source" value="{}">"#, thread.controls(), thread.sample.id))
            }),
        ))
    };
    let result = match store.threads.lock() {
        Ok(mut all) => action(&mut all),
        Err(_) => return Code::SERVICE_UNAVAILABLE.into_response(),
    };
    let (mut id, mut body, work, mut reset, private) = match result {
        Ok(result) => result,
        Err(code) => {
            return refusal(
                true,
                code,
                match code {
                    Code::CONFLICT => {
                        "<h1>Chat changed</h1><p>Review the latest answer before sending again.</p><a href=\"/app/chat/panel\">Reopen chat</a>"
                    }
                    Code::UNPROCESSABLE_ENTITY => {
                        "<h1>Different evidence needed</h1><p>Use Documents for comparisons or Research for a memo. Nothing was sent.</p>"
                    }
                    Code::GONE => "<h1>Chat expired</h1><a href=\"/app/chat/panel\">Start again</a>",
                    _ => "<h1>Request refused</h1><p>Check the question and source. Start a new chat if the temporary limit has been reached.</p>",
                },
            );
        }
    };
    if let Some(((op, permit), nonce, controls)) = private {
        let Some(db) = store.archive.clone() else { return Code::FORBIDDEN.into_response() };
        let firm = s.auth_installation_id.clone();
        let owner = key.1.clone();
        let result = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            db.perform(&firm, &owner, op, &controls)
        })
        .await;
        if authorize(&s, &headers).await.as_ref() != Ok(&key) {
            store.discard(&key, &id);
            return Code::FORBIDDEN.into_response();
        }
        let Ok(Ok(outcome)) = result else {
            return refusal(true, Code::SERVICE_UNAVAILABLE, "<h1>Private copies unavailable</h1><a href='/app/chat/panel'>Return to Chat</a>");
        };
        let Ok(mut all) = store.threads.lock() else { return Code::SERVICE_UNAVAILABLE.into_response() };
        let Some(thread) = all.get_mut(&key).filter(|t| t.id == id && t.nonce == nonce && t.expires > Instant::now()) else {
            return Code::CONFLICT.into_response();
        };
        let fragment = match outcome {
            Outcome::Fragment(html) => html,
            Outcome::Resume { sample, transcript } => {
                let Ok(mut fresh) = Thread::new() else { return Code::SERVICE_UNAVAILABLE.into_response() };
                fresh.sample = sample;
                fresh.model = thread.model;
                *thread = fresh;
                id = thread.id.clone();
                reset = true;
                transcript
            }
        };
        body = thread.render(&store.models, store.archive.as_ref(), &fragment);
    }
    if reset {
        schedule_expiry(&store, &key, &id);
    }
    if let Some(job) = work {
        tokio::spawn(dispatch(s, headers.clone(), store, key.clone(), id, job));
    }
    framed(html(
        Code::OK,
        format!(
            "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>Assistant</title><link rel=\"stylesheet\" href=\"/app/shell.css\"></head><body><main>{body}</main></body></html>"
        ),
    ))
}

fn refusal(panel: bool, code: Code, message: &str) -> Response {
    let response = super::bare(code, "Chat", message);
    if panel { framed(response) } else { response }
}
fn framed(mut response: Response) -> Response {
    response.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'self'; script-src 'none'; frame-ancestors 'self'; base-uri 'none'; form-action 'self'"),
    );
    response
}

fn schedule_expiry(store: &Store, key: &Key, id: &str) {
    let (weak, key, id) = (Arc::downgrade(&store.threads), key.clone(), id.to_owned());
    tokio::spawn(async move {
        tokio::time::sleep(TTL).await;
        if let Some(threads) = weak.upgrade()
            && let Ok(mut all) = threads.lock()
            && all.get(&key).is_some_and(|t| t.id == id && t.expires <= Instant::now())
        {
            all.remove(&key);
        }
    });
}

// Synthetic template only. Count UTF-8 bytes plus delimiters, never bill these as model tokens.
fn pilot_count(_: &str, messages: &[linchpin_guard::Message]) -> Option<usize> {
    messages.iter().try_fold(1usize, |sum, m| sum.checked_add(m.text.len())?.checked_add(1))
}

struct Job {
    model: usize,
    skill: Skill,
    sample: &'static Sample,
    permit: tokio::sync::SemaphorePermit<'static>,
    request: linchpin_chat::Request,
    cancel: Stop,
}
impl Thread {
    fn apply(&mut self, mut input: SendForm, private: &mut Option<Action>, models: &[Arc<AssistantState>]) -> Result<Option<Job>, Code> {
        if input.version != 1
            || (input.source != self.sample.id && !matches!(input.action.as_str(), "new" | "stop" | "reset"))
            || input.question.len() > MAX_INPUT
        {
            return Err(Code::BAD_REQUEST);
        }
        input.question = input.question.trim().to_owned();
        if input.thread != self.id {
            return Err(Code::GONE);
        }
        let replay = input.action == "send" && self.requests.contains(&input.request);
        if matches!(input.action.as_str(), "refresh" | "keep") && input.request == self.nonce && input.revision <= self.history.revision() {
            self.matches = None;
            self.reuse_notice = false;
            self.draft = input.question;
            return Ok(None);
        }
        if !replay && (input.revision != self.history.revision() || input.request != self.nonce) {
            return Err(Code::CONFLICT);
        }
        self.matches = None;
        self.reuse_notice = false;
        match input.action.as_str() {
            action if action.starts_with("reuse-") && self.active.is_none() => {
                let index =
                    action.strip_prefix("reuse-").and_then(|n| n.parse::<usize>().ok()).and_then(|n| n.checked_sub(1)).ok_or(Code::BAD_REQUEST)?;
                let earlier = self.history.turns().nth(index).ok_or(Code::BAD_REQUEST)?.question.clone();
                if input.question.is_empty() {
                    self.draft = earlier;
                } else {
                    self.draft = input.question;
                    self.reuse_notice = true;
                }
            }
            "save" => {
                *private = Some(Action::save(self)?);
                self.draft = input.question;
            }
            "copies" => {
                *private = Some(Action::List);
                self.draft = input.question;
            }
            action if Action::is_management(action) => *private = Some(Action::from_form(action, input.question)?),
            "find" if !input.question.is_empty() && input.question.len() <= 128 => {
                let term = input.question.to_lowercase();
                self.matches = Some(
                    self.sample
                        .passages
                        .iter()
                        .enumerate()
                        .filter(|(_, (_, text))| text.to_lowercase().contains(&term))
                        .map(|(i, _)| i + 1)
                        .take(10)
                        .collect(),
                );
                self.searches = self.searches.saturating_add(1);
                self.draft = input.question;
            }
            "useful" | "citation" | "incomplete" if self.active.is_none() && self.history.revision() > 0 => {
                self.feedback = Some(match input.action.as_str() {
                    "useful" => "Helpful",
                    "citation" => "Citation needs checking",
                    _ => "Incomplete",
                });
                self.draft = input.question;
            }
            action if action.starts_with("switch-") => {
                let index = action[7..].parse::<usize>().map_err(|_| Code::BAD_REQUEST)?;
                if models.get(index).is_none() || index == self.model {
                    return Err(Code::BAD_REQUEST);
                }
                *self = Self::new()?;
                self.model = index;
            }
            "new" => {
                let sample = Sample::resolve(&input.source).ok_or(Code::BAD_REQUEST)?;
                *self = Self { model: self.model, sample, ..Self::new()? };
            }
            "reset" => *self = Self { model: self.model, ..Self::new()? },

            "stop" => {
                let active = self.active.take().ok_or(Code::CONFLICT)?;
                self.history.finish(active.run, RunOutcome::Cancelled).map_err(|_| Code::CONFLICT)?;
                self.status = Status::Cancelled;
                self.draft = if input.question.is_empty() { active.question } else { input.question };
            }
            "send" => {
                if !replay && self.active.is_some() {
                    return Err(Code::CONFLICT);
                }
                if !replay && self.requests.len() >= MAX_REQUESTS {
                    return Err(Code::TOO_MANY_REQUESTS);
                }
                let skill = Skill::from_question(&input.question).map_err(|_| Code::BAD_REQUEST)?;
                let instructions = self.sample.instructions(skill).ok_or(Code::UNPROCESSABLE_ENTITY)?;
                let evidence = self.sample.evidence();
                let guard = Pipeline::builder().max_len(BUDGET).build();
                let turn = Turn {
                    id: &input.request,
                    expected: input.revision,
                    scope: &self.id,
                    options: &Skill::VERSION.to_string(),
                    instructions: &instructions,
                    question: &input.question,
                    evidence: &evidence,
                    budget: TokenBudget { model: models[self.model].label(), context: BUDGET, reserve_output: 8192, count: &pilot_count },
                };
                let permit = (!replay).then(|| WORKERS.try_acquire()).transpose().map_err(|_| Code::TOO_MANY_REQUESTS)?;
                let next = nonce()?;
                let Attempt::Dispatch { request, stop: cancel, .. } = self.history.begin(&turn, &guard).map_err(|err| match err {
                    linchpin_chat::Error::Busy | linchpin_chat::Error::Conflict | linchpin_chat::Error::Stale => Code::CONFLICT,
                    _ => Code::BAD_REQUEST,
                })?
                else {
                    return Ok(None);
                };
                let permit = permit.ok_or(Code::CONFLICT)?;
                use linchpin_llm::Message as Role;
                self.input_bytes += request
                    .messages
                    .iter()
                    .map(|m| match m {
                        Role::System(text) | Role::User(text) | Role::Assistant(text) | Role::Tool { text, .. } => text.len(),
                    })
                    .sum::<usize>();
                self.active = Some(Active { question: input.question.clone(), run: request.run });
                self.omitted = request.omitted;
                self.status = Status::Pending;
                self.last_usage = None;
                self.requests.insert(input.request);
                self.nonce = next;
                self.draft.clear();
                return Ok(Some(Job { model: self.model, permit, request, cancel, skill, sample: self.sample }));
            }
            _ => return Err(Code::BAD_REQUEST),
        }
        Ok(None)
    }

    fn controls(&self) -> String {
        format!(
            r#"<input type="hidden" name="version" value="1"><input type="hidden" name="thread" value="{}">
            <input type="hidden" name="revision" value="{}"><input type="hidden" name="request" value="{}">"#,
            self.id,
            self.history.revision(),
            self.nonce
        )
    }

    fn render(&self, models: &[Arc<AssistantState>], archive: Option<&Archive>, saved: &str) -> String {
        let mut turns = String::new();
        let mut compared = false;
        for (position, turn) in self.history.turns().enumerate() {
            turns.push_str(&chat_message("You", &turn.question));
            let answer = chat_message("Assistant", &turn.answer);
            match Skill::from_question(&turn.question) {
                Ok(Skill::Compare) => {
                    compared = true;
                    turns.push_str(&answer);
                }
                Ok(Skill::Draft | Skill::Redact) => {
                    turns.push_str(&artifact("Proposal for review", &turn.answer));
                    turns.push_str("<p>No document was changed. Check the text before copying it.</p>");
                }
                _ => turns.push_str(&answer),
            }
            let number = position + 1;
            let reuse = Button::quiet(&format!("Reuse question {number}"))
                .sends("action", &format!("reuse-{number}"))
                .attr("form", "chat-question")
                .attr("formnovalidate", "");
            turns.push_str(&reuse.to_string());
            let review = Button::quiet(&format!("Review answer {number} in new tab")).sends("action", &format!("review-{number}"));
            turns.push_str(&format!(r#"<form method="post" action="{HOME}" target="_blank" rel="noopener">{}<input type="hidden" name="source" value="{}">{review}</form>"#, self.controls(), self.sample.id));
            for (index, (title, _)) in self.sample.passages.iter().enumerate() {
                let number = index + 1;
                if turn.answer.contains(&format!("[{number}]")) {
                    turns.push_str(&format!(r##"<p><a href="#passage-{number}">[{number}] {title}</a></p>"##));
                }
            }
        }
        if compared && let [(first, before), (second, after)] = self.sample.passages {
            use super::ui::{Column, table};
            turns.push_str(r#"<h3 id="comparison">Compare original wording</h3>"#);
            turns.push_str(&table("comparison", &[Column::Name(first), Column::Detail(second)], [vec![html_escape(before), html_escape(after)]]));
        }
        if let Some(active) = &self.active {
            turns.push_str(&chat_message("You", &active.question));
        }
        let status = match self.status {
            Status::Empty if self.sample.id == AGREEMENT.id => Message::info("Try asking “How much notice is required?”").to_string(),
            Status::Empty => Message::info("Review the selected sample before sending a question.").to_string(),
            Status::Pending => generation("Generating answer", "Waiting for the model. Check for an answer or stop."),
            Status::Complete => Message::good("Answer ready. Check the cited passage before relying on it.").to_string(),
            Status::Cancelled => Message::info("Stopped. The interrupted exchange is excluded.").to_string(),
            Status::Invalid => Message::warn("The answer or citation was invalid. Nothing was added.").to_string(),
            Status::Failed => Message::bad("The model could not complete the request.").to_string(),
            Status::Timeout => Message::warn("The model did not answer in time.").to_string(),
        };
        let reuse_notice = if self.reuse_notice {
            Message::warn("Clear the current question before reusing an earlier one.").focused().to_string()
        } else {
            String::new()
        };
        let label = html_escape(models[self.model].label());
        let buttons = if self.active.is_some() {
            format!(
                "{} {}",
                Button::main("Check answer").sends("action", "refresh"),
                Button::soft("Stop").sends("action", "stop").attr("formnovalidate", "")
            )
        } else {
            Button::main("Send").sends("action", "send").to_string()
        };
        let keep = Button::soft("Keep question").sends("action", "keep");
        let reset = Button::quiet("Clear chat").sends("action", "reset").attr("formnovalidate", "");
        let field = composer("question", "Question", &self.draft, MAX_INPUT, 3);
        let title = self.sample.label;
        let source = self.sample.id;
        let version = Skill::VERSION;
        let controls = self.controls();
        let mut passages = String::new();
        let mut options = String::new();
        for sample in SAMPLES {
            let selected = if sample.id == source { " selected" } else { "" };
            options.push_str(&format!(r#"<option value="{}"{selected}>{}</option>"#, sample.id, sample.label));
        }
        for (index, (name, text)) in self.sample.passages.iter().enumerate() {
            let number = index + 1;
            let view = Button::quiet(&format!("Open source {number} in new tab")).sends("action", &format!("view-{number}"));
            passages.push_str(&format!(
                r#"<details open id="passage-{number}" tabindex="-1"><summary>[{number}] {name}</summary><blockquote>{text}</blockquote>
                <form method="post" action="{HOME}" target="_blank" rel="noopener">{controls}<input type="hidden" name="source" value="{source}">{view}</form></details>"#
            ));
        }
        let scope =
            format!("<p>Synthetic only · Local runtime · {label}</p><p>{title}. No skipped pages, live modules, model tools or open Draft text.</p>");
        let private = archive.map(|db| db.controls(self.active.is_none() && self.history.turns().next().is_some())).unwrap_or_default();
        let mut switch = String::new();
        if models.len() > 1 {
            switch.push_str(&format!(r#"<form method="post" action="{PANEL}">{controls}<input type="hidden" name="source" value="{source}"><p>Switching starts a fresh chat with the default sample. Your temporary messages and unsent question will be cleared. Nothing is sent until you review and send.</p>"#));
            for (index, model) in models.iter().enumerate().filter(|(i, _)| *i != self.model) {
                switch.push_str(&Button::quiet(&format!("Switch to {}", model.label())).sends("action", &format!("switch-{index}")).to_string());
            }
            switch.push_str("</form>");
        }
        let choose = format!(
            r#"<form method="post" action="{PANEL}">{controls}<label>Sample for new chat<select name="source">{options}</select></label>
            <p>Starting over clears the current chat and unsent question.</p>{}</form>"#,
            Button::soft("Start new chat").sends("action", "new")
        );
        let skills = format!(
            "<details><summary>Skills · v{version}</summary><p>Start your question with /summarize, /chronology, /review, /draft, /explain or /redact. Use /compare with Documents and /research with the fictional decisions. Review every proposal. Redaction suggestions cannot guarantee anonymity.</p></details>"
        );
        let feedback = if self.active.is_none() && self.history.revision() > 0 {
            let reason = self.feedback.unwrap_or("No feedback yet");
            format!(
                "<details><summary>Last answer · {reason}</summary><p>Feedback expires with this chat and stays out of model requests.</p><div class=\"product-actions\">{} {} {}</div></details>",
                Button::quiet("Helpful").sends("action", "useful"),
                Button::quiet("Citation needs checking").sends("action", "citation"),
                Button::quiet("Incomplete").sends("action", "incomplete")
            )
        } else {
            String::new()
        };
        let usage = match self.last_usage {
            Some(report) => {
                format!("Last request · provider reported {} input tokens and {} output tokens.", report.input_tokens, report.output_tokens)
            }
            None => "No provider token report for the current request.".to_owned(),
        };
        let history = format!(
            "<p>{} completed · {} omitted on the last send</p><details><summary>Temporary usage</summary><p>{} of {MAX_REQUESTS} sends reserved · {} input bytes prepared · {} answer bytes accepted · Sample searches · {}. {usage} No price estimate.</p></details>",
            self.history.turns().count(),
            self.omitted,
            self.requests.len(),
            self.input_bytes,
            self.answer_bytes,
            self.searches
        );
        let find = Button::soft("Find in sample").sends("action", "find");
        let mut results = String::new();
        if let Some(matches) = &self.matches {
            results.push_str("<p role=\"status\">Sample search only. No model call.");
            if matches.is_empty() {
                results.push_str(" No match.");
            }
            for n in matches {
                results.push_str(&format!(r##" <a href="#passage-{n}">Open match [{n}]</a>"##));
            }
            results.push_str("</p>");
        }
        format!(
            r#"{status}{reuse_notice}{saved}{turns}{passages}
        {scope}{history}{skills}<form id="chat-question" action="{PANEL}" method="post" autocomplete="off">
        {controls}<label><input type="checkbox" name="source" value="{source}" checked required> Include the selected sample</label>
        {field}<div class="product-actions">{buttons} {keep} {reset}</div><p>{find} Search the question text locally, up to 128 bytes.</p>{results}{feedback}{private}</form><p>This temporary chat expires after 15 minutes. Clearing it removes the conversation and any unsent question.</p>{choose}{switch}"#
        )
    }
}

async fn dispatch(s: AppState, headers: HeaderMap, store: Store, key: Key, id: String, job: Job) {
    let Some(AssistantMode::Loopback { client, .. }) = store.models.get(job.model).map(|a| &a.mode) else { return };
    let client = client.clone();
    let (skill, sample) = (job.skill, job.sample);
    let run = job.request.run;
    let cancel = job.cancel.clone();
    if job.cancel.requested() {
        return;
    }
    if authorize(&s, &headers).await.as_ref() != Ok(&key) {
        store.discard(&key, &id);
        return;
    }
    if job.cancel.requested() {
        return;
    }
    let worker = tokio::task::spawn_blocking(move || {
        let _permit = job.permit;
        if cancel.requested() {
            return None;
        }
        let mut bytes = 0usize;
        let result = client.complete_with_usage(&job.request.messages, &mut |chunk| {
            bytes = bytes.saturating_add(chunk.len());
            if bytes > 8192 || cancel.requested() { std::ops::ControlFlow::Break(()) } else { std::ops::ControlFlow::Continue(()) }
        });
        if bytes > 8192 {
            return Some(Ok(linchpin_llm::Completion { text: String::new(), usage: None }));
        }
        Some(result)
    });
    let (status, reply) = match tokio::time::timeout(Duration::from_secs(60), worker).await {
        Err(_) => (Status::Timeout, None),
        Ok(Ok(Some(Ok(reply)))) => match skill.review(reply.text, &sample.sources()) {
            Ok(checked) => (Status::Complete, Some(linchpin_llm::Completion { text: checked.text, usage: reply.usage })),
            Err(_) => (Status::Invalid, None),
        },
        Ok(Ok(Some(Err(e)))) if e.kind == linchpin_llm::ProviderErrorKind::Timeout => (Status::Timeout, None),
        _ => (Status::Failed, None),
    };
    if authorize(&s, &headers).await.as_ref() != Ok(&key) {
        store.discard(&key, &id);
        return;
    }
    if let Ok(mut all) = store.threads.lock()
        && let Some(thread) = all.get_mut(&key)
        && thread.id == id
        && thread.expires > Instant::now()
        && thread.active.as_ref().is_some_and(|a| a.run == run)
    {
        if let Some(active) = thread.active.take()
            && reply.is_none()
            && thread.draft.is_empty()
        {
            thread.draft = active.question;
        }
        let accepted = reply.as_ref().map_or(0, |reply| reply.text.len());
        let reported = reply.as_ref().and_then(|reply| reply.usage);
        thread.status = if thread
            .history
            .finish(
                run,
                match reply {
                    Some(reply) => RunOutcome::Completed(reply),
                    None if matches!(status, Status::Invalid) => RunOutcome::Refused,
                    None => RunOutcome::Failed,
                },
            )
            .is_ok_and(|e| e.phase != Phase::Refused)
        {
            status
        } else {
            Status::Invalid
        };
        if matches!(thread.status, Status::Complete) {
            thread.answer_bytes += accepted;
            thread.last_usage = reported;
            thread.feedback = None;
        }
    }
}

#[cfg(test)]
#[test]
fn switching_requires_a_registered_local_model_and_discards_prior_context() {
    let default = AssistantState::loopback("http://127.0.0.1:1", "sample").unwrap();
    for bad in [
        r#"[{"base_url":"https://example.invalid","model":"other"}]"#,
        r#"[{"base_url":"http://127.0.0.1:2","model":"SAMPLE"}]"#,
        r#"[{"base_url":"http://127.0.0.1:2","model":"/hidden/path"}]"#,
    ] {
        assert!(local_models(default.clone(), bad).is_none());
    }
    let models = local_models(default, r#"[{"base_url":"http://127.0.0.1:2","model":"alternate"}]"#).unwrap();
    let mut thread = Thread::new().unwrap();
    thread.sample = &SAMPLES[1];
    thread.draft = "private draft".into();
    let id = thread.id.clone();
    let form = |action: &str| SendForm {
        version: 1,
        thread: id.clone(),
        request: thread.nonce.clone(),
        action: action.into(),
        question: String::new(),
        revision: 0,
        source: thread.sample.id.into(),
    };
    let good = form("switch-1");
    let bad = form("switch-9");
    assert!(thread.apply(bad, &mut None, &models).is_err());
    assert!(thread.apply(good, &mut None, &models).unwrap().is_none());
    assert_ne!(thread.id, id);
    assert_eq!(thread.sample.id, AGREEMENT.id);
    assert_eq!(thread.model, 1);
    let html = thread.render(&models, None, "");
    assert!(html.contains("alternate") && !html.contains("private draft") && !html.contains("127.0.0.1"));
}
