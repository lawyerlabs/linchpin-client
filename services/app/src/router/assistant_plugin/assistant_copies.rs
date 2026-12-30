//! Staff-facing saved copies. The private runtime owns history, storage and expiry.
use super::{
    AppState, AssistantGateway, Button, MAX_ANSWER, MAX_QUESTION, MAX_TURNS, PANEL, Staff, Thread, admit_current as admit, confirm_access,
    exact_origin, forward_json, frame, html_escape, opaque_id, refusal, render, sources,
};
use axum::{
    Extension, Form,
    extract::{State, rejection::FormRejection},
    http::{HeaderMap, StatusCode as Code},
    response::Response,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{collections::BTreeMap, sync::Arc};

pub(super) const PATH: &str = "/app/assistant/panel/copies";
const SERVICE: &str = "/v1/copies";

pub(super) struct Saved {
    id: String,
    revision: i64,
    thread_revision: u64,
}

pub(super) struct Deletion {
    id: String,
    revision: i64,
    source: String,
    confirmation: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Copy {
    id: String,
    revision: i64,
    saved: i64,
    expires: i64,
    title: String,
    folder: Option<String>,
    source: String,
}

impl Copy {
    fn valid(&self) -> bool {
        valid_id(&self.id)
            && self.revision > 0
            && self.saved >= 0
            && self.expires > self.saved
            && valid_label(&self.title)
            && self.folder.as_deref().is_none_or(valid_label)
            && sources().any(|(id, _)| id == self.source)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Restored {
    turns: Vec<Exchange>,
    question: Option<String>,
    revision: u64,
    expires: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Exchange {
    question: String,
    answer: String,
}

#[derive(Serialize)]
struct Request<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    pin: Option<&'a super::tasks::Pin>,
    #[serde(skip_serializing_if = "Option::is_none")]
    profile_id: Option<&'a str>,
    firm: &'a str,
    staff: &'a str,
    session: &'a str,
    thread: &'a str,
    source: &'a str,
    project: Option<&'a str>,
    action: Action<'a>,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Action<'a> {
    Browse {
        query: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        folder: Option<&'a str>,
    },
    Rename {
        id: &'a str,
        revision: i64,
        title: &'a str,
    },
    Organize {
        id: &'a str,
        revision: i64,
        folder: Option<&'a str>,
    },
    Save {
        id: &'a str,
        expected: Option<i64>,
        revision: u64,
    },
    Delete {
        id: &'a str,
        revision: i64,
    },
    Restore {
        id: &'a str,
        revision: i64,
        mode: Mode,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Mode {
    Resume,
    Branch(usize),
    Regenerate(usize),
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Command {
    List,
    Search,
    Rename,
    Organize,
    Save,
    ConfirmDelete,
    Delete,
    Resume,
    Branch,
    Regenerate,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Submission {
    command: Command,
    source: String,
    query: Option<String>,
    id: Option<String>,
    revision: Option<i64>,
    turn: Option<usize>,
    thread: Option<String>,
    thread_revision: Option<u64>,
    confirmation: Option<String>,
    title: Option<String>,
    folder: Option<String>,
}

struct Access<'a> {
    state: &'a AppState,
    gateway: &'a Arc<AssistantGateway>,
    headers: &'a HeaderMap,
    staff: Staff,
    matter: Option<super::matter::Selection>,
    pin: Option<super::tasks::Pin>,
    profile_id: Option<String>,
}

impl Access<'_> {
    async fn call<T: DeserializeOwned + Send + 'static>(&self, thread: &str, source: &str, action: Action<'_>) -> Result<T, Code> {
        let body = serde_json::to_vec(&Request {
            pin: self.pin.as_ref(),
            profile_id: self.profile_id.as_deref(),
            firm: &self.state.auth_installation_id,
            staff: &self.staff.actor,
            session: &self.staff.session,
            thread,
            source,
            project: self.matter.as_ref().map(|m| m.project.as_str()),
            action,
        })
        .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
        let gateway = Arc::clone(self.gateway);
        let result = tokio::task::spawn_blocking(move || forward_json(&gateway, SERVICE, body)).await.unwrap_or(Err(Code::SERVICE_UNAVAILABLE));
        confirm_access(self.state, self.headers, self.gateway, &self.staff).await?;
        if let Some(m) = &self.matter {
            m.verify(self.gateway, self.headers, &self.staff.actor).await?;
        }
        result
    }

    async fn list(&self, thread: &Thread, source: &str, query: &str, folder: Option<&str>) -> Result<Vec<Copy>, Code> {
        let action = Action::Browse { query, folder };
        let copies: Vec<Copy> = self.call(&thread.id, source, action).await?;
        if copies.len() > 512 || copies.iter().any(|copy| !copy.valid() || folder.is_some_and(|f| copy.folder.as_deref().unwrap_or("") != f)) {
            return Err(Code::BAD_GATEWAY);
        }
        Ok(copies)
    }
}

fn valid_label(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 120 && !value.chars().any(char::is_control)
}

fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

pub(super) async fn open(State(state): State<AppState>, Extension(gateway): Extension<Arc<AssistantGateway>>, headers: HeaderMap) -> Response {
    let result = async {
        let staff = admit(&state, &headers, &gateway).await?;
        let thread = gateway.thread(&staff, true)?;
        let mut thread = thread.try_lock().map_err(|_| Code::CONFLICT)?;
        thread.ensure_current()?;
        thread.refresh_profiles(&state, &gateway, &headers, &staff).await?;
        if thread.context.is_some() {
            return Err(Code::FORBIDDEN);
        }
        thread.check_matter(&gateway, &headers, &staff).await?;
        let access = Access {
            state: &state,
            gateway: &gateway,
            headers: &headers,
            staff,
            matter: thread.matter.clone(),
            pin: thread.pin.clone(),
            profile_id: thread.profile_id.clone(),
        };
        let source = thread.source.as_deref().or_else(|| sources().next().map(|(id, _)| id)).ok_or(Code::SERVICE_UNAVAILABLE)?;
        let copies = access.list(&thread, source, "", None).await?;
        Ok(collection(source, "", None, &copies, ""))
    }
    .await;
    result.unwrap_or_else(unavailable)
}

pub(super) async fn change(
    State(state): State<AppState>,
    Extension(gateway): Extension<Arc<AssistantGateway>>,
    headers: HeaderMap,
    form: Result<Form<Submission>, FormRejection>,
) -> Response {
    let result = async {
        if !exact_origin(&headers, &state.expected_hostname) {
            return Err(Code::FORBIDDEN);
        }
        let staff = admit(&state, &headers, &gateway).await?;
        let Form(form) = form.map_err(|_| Code::BAD_REQUEST)?;
        if !sources().any(|(id, _)| id == form.source) {
            return Err(Code::BAD_REQUEST);
        }
        let thread = gateway.thread(&staff, false)?;
        let mut thread = thread.try_lock().map_err(|_| Code::CONFLICT)?;
        thread.ensure_current()?;
        if thread.refresh_profiles(&state, &gateway, &headers, &staff).await? {
            return Err(Code::CONFLICT);
        }
        if thread.context.is_some() {
            return Err(Code::FORBIDDEN);
        }
        thread.check_matter(&gateway, &headers, &staff).await?;
        let access = Access {
            state: &state,
            gateway: &gateway,
            headers: &headers,
            staff,
            matter: thread.matter.clone(),
            pin: thread.pin.clone(),
            profile_id: thread.profile_id.clone(),
        };
        apply(&access, &mut thread, form).await
    }
    .await;
    result.unwrap_or_else(unavailable)
}

async fn apply(access: &Access<'_>, thread: &mut Thread, form: Submission) -> Result<Response, Code> {
    let source = &form.source;
    match form.command {
        Command::List | Command::Search => {
            let query = if matches!(form.command, Command::Search) { form.query.as_deref().unwrap_or("").trim() } else { "" };
            if query.len() > 128 || query.chars().any(char::is_control) {
                return Err(Code::BAD_REQUEST);
            }
            let folder = if matches!(form.command, Command::Search) { form.folder.as_deref() } else { None };
            if folder.is_some_and(|f| !f.is_empty() && !valid_label(f)) {
                return Err(Code::BAD_REQUEST);
            }
            Ok(collection(source, query, folder, &access.list(thread, source, query, folder).await?, ""))
        }
        Command::Rename | Command::Organize => {
            let (id, revision) = copy_ref(&form)?;
            let updated: Copy = if matches!(form.command, Command::Rename) {
                let title = form.title.as_deref().map(str::trim).filter(|title| valid_label(title)).ok_or(Code::BAD_REQUEST)?;
                access.call(&thread.id, source, Action::Rename { id, revision, title }).await?
            } else {
                let folder = form.folder.as_deref().unwrap_or("").trim();
                if !folder.is_empty() && !valid_label(folder) {
                    return Err(Code::BAD_REQUEST);
                }
                access.call(&thread.id, source, Action::Organize { id, revision, folder: (!folder.is_empty()).then_some(folder) }).await?
            };
            if !updated.valid() || updated.id != id || updated.source != *source || Some(updated.revision) != revision.checked_add(1) {
                return Err(Code::BAD_GATEWAY);
            }
            if let Some(copy) = thread.copy.as_mut().filter(|copy| copy.id == id && copy.revision == revision) {
                copy.revision = updated.revision;
            }
            Ok(collection(source, "", None, &access.list(thread, source, "", None).await?, "Conversation updated."))
        }
        Command::Save => save(access, thread, &form).await,
        Command::ConfirmDelete | Command::Delete => {
            let (id, revision) = copy_ref(&form)?;
            if matches!(form.command, Command::ConfirmDelete) {
                let copies = access.list(thread, source, "", None).await?;
                let copy = copies.iter().find(|copy| copy.id == id && copy.revision == revision).ok_or(Code::CONFLICT)?;
                let confirmation = opaque_id()?;
                let response = confirm_delete(source, copy, &confirmation);
                thread.delete = Some(Deletion { id: id.to_owned(), revision, source: source.clone(), confirmation });
                return Ok(response);
            }
            if !thread.delete.as_ref().is_some_and(|intent| {
                intent.id == id
                    && intent.revision == revision
                    && intent.source == *source
                    && Some(intent.confirmation.as_str()) == form.confirmation.as_deref()
            }) {
                return Err(Code::CONFLICT);
            }
            let replacement = (thread.copy_id == id).then(opaque_id).transpose()?;
            thread.delete = None;
            access.call::<()>(&thread.id, source, Action::Delete { id, revision }).await?;
            if thread.copy.as_ref().is_some_and(|copy| copy.id == id) {
                thread.copy = None;
            }
            if let Some(replacement) = replacement {
                thread.copy_id = replacement;
            }
            Ok(collection(source, "", None, &access.list(thread, source, "", None).await?, "Saved copy deleted."))
        }
        Command::Resume | Command::Branch | Command::Regenerate => restore(access, thread, &form).await,
    }
}

fn copy_ref(form: &Submission) -> Result<(&str, i64), Code> {
    let id = form.id.as_deref().filter(|id| valid_id(id)).ok_or(Code::BAD_REQUEST)?;
    let revision = form.revision.filter(|revision| *revision > 0).ok_or(Code::BAD_REQUEST)?;
    Ok((id, revision))
}

async fn save(access: &Access<'_>, thread: &mut Thread, form: &Submission) -> Result<Response, Code> {
    if thread.pending.is_some()
        || thread.revision == 0
        || thread.source.as_deref() != Some(form.source.as_str())
        || form.thread.as_deref() != Some(thread.id.as_str())
        || form.thread_revision != Some(thread.revision)
    {
        return Err(Code::CONFLICT);
    }
    if thread.copy.as_ref().is_some_and(|copy| copy.thread_revision == thread.revision) {
        return Ok(render(thread, "This conversation is already saved.", access.gateway));
    }
    let (id, expected) = if let Some(copy) = &thread.copy {
        (copy.id.as_str(), Some(copy.revision))
    } else {
        // Stable within this thread even if the service writes a copy but its reply is lost.
        (thread.copy_id.as_str(), None)
    };
    let saved: Copy = access.call(&thread.id, &form.source, Action::Save { id, expected, revision: thread.revision }).await?;
    if !saved.valid() || saved.id != id || Some(saved.revision) != expected.unwrap_or(0).checked_add(1) {
        return Err(Code::BAD_GATEWAY);
    }
    thread.copy = Some(Saved { id: saved.id, revision: saved.revision, thread_revision: thread.revision });
    Ok(render(thread, "Saved a private copy.", access.gateway))
}

async fn restore(access: &Access<'_>, thread: &mut Thread, form: &Submission) -> Result<Response, Code> {
    let (id, revision) = copy_ref(form)?;
    let number = || form.turn.filter(|turn| (1..=MAX_TURNS).contains(turn)).ok_or(Code::BAD_REQUEST);
    let (mode, notice) = match form.command {
        Command::Resume => (Mode::Resume, "Resumed from the saved copy."),
        Command::Branch => (Mode::Branch(number()?), "Started a branch from the selected turn."),
        Command::Regenerate => (Mode::Regenerate(number()?), "The selected question is ready to send in a new branch."),
        _ => return Err(Code::BAD_REQUEST),
    };
    let mut next = Thread::new(Some(form.source.clone()))?;
    thread.carry_profiles(&mut next);
    let restored: Restored = access.call(&next.id, &form.source, Action::Restore { id, revision, mode }).await?;
    let allowed = |text: &str, byte_limit: usize| !text.trim().is_empty() && text.len() <= byte_limit && !text.contains(&access.staff.session);
    if restored.expires <= chrono::Utc::now().timestamp()
        || restored.turns.len() > MAX_TURNS
        || restored.revision != restored.turns.len() as u64
        || restored.turns.iter().any(|turn| !allowed(&turn.question, MAX_QUESTION) || !allowed(&turn.answer, MAX_ANSWER))
        || restored.question.as_ref().is_some_and(|question| !allowed(question, MAX_QUESTION))
    {
        return Err(Code::BAD_GATEWAY);
    }
    next.matter = access.matter.clone();
    next.turns = restored.turns.into_iter().map(|turn| (turn.question, turn.answer)).collect();
    next.revision = restored.revision;
    next.draft = restored.question;
    next.deadline = Some(restored.expires);
    if matches!(form.command, Command::Resume) {
        next.copy = Some(Saved { id: id.to_owned(), revision, thread_revision: next.revision });
    }
    *thread = next;
    Ok(render(thread, notice, access.gateway))
}

pub(super) fn controls(thread: &Thread) -> String {
    let save = match thread.source.as_deref() {
        Some(source) if thread.revision > 0 && thread.pending.is_none() => {
            let label = if thread.copy.is_some() { "Update private copy" } else { "Save private copy" };
            let unchanged = thread.copy.as_ref().is_some_and(|copy| copy.thread_revision == thread.revision);
            form(
                &format!("{}{}{}", hidden("source", source), hidden("thread", &thread.id), hidden("thread_revision", &thread.revision.to_string())),
                &Button::quiet(label).sends("command", "save").disabled(unchanged).to_string(),
            )
        }
        _ => String::new(),
    };
    format!("<section aria-label=\"Private copies\">{save}<p><a href=\"{PATH}\">Saved conversations</a></p></section>")
}

fn collection(source: &str, query: &str, folder: Option<&str>, copies: &[Copy], notice: &str) -> Response {
    let search = Button::main("Search conversations").sends("command", "search");
    let list = Button::soft("Show all conversations").sends("command", "list");
    let fields = format!(
        "{}<label>Search conversations <input type=\"search\" name=\"query\" value=\"{}\" maxlength=\"128\"></label>",
        hidden("source", source),
        html_escape(query)
    );
    let fields = match folder {
        Some(value) => {
            let label = if value.is_empty() { "No folder" } else { value };
            format!("<p>Searching in {}</p>{fields}{}", html_escape(label), hidden("folder", value))
        }
        None => fields,
    };
    let contents = if copies.is_empty() {
        if query.is_empty() && folder.is_none() {
            "<p>No saved conversations in this space.</p>".to_owned()
        } else {
            "<p>No matching conversations.</p>".to_owned()
        }
    } else {
        let mut groups: BTreeMap<&str, Vec<&Copy>> = BTreeMap::new();
        for copy in copies {
            groups.entry(copy.folder.as_deref().unwrap_or("")).or_default().push(copy);
        }
        groups
            .into_iter()
            .map(|(group, copies)| {
                let name = if group.is_empty() { "No folder" } else { group };
                let filter = if folder.is_none() {
                    let fields = hidden("source", source) + &hidden("folder", group) + &hidden("query", query);
                    form(&fields, &Button::quiet("Filter to this folder").sends("command", "search").to_string())
                } else {
                    String::new()
                };
                let rows: String = copies.into_iter().map(copy_row).collect();
                format!("<section><h2>{}</h2>{filter}<ol>{rows}</ol></section>", html_escape(name))
            })
            .collect()
    };
    let limit = if copies.len() == 512 { "<p>Showing up to 512 conversations. Refine your search to find more.</p>" } else { "" };
    let notice = if notice.is_empty() { String::new() } else { format!("<p role=\"status\">{}</p>", html_escape(notice)) };
    frame(
        Code::OK,
        &format!(
            "<h1>Saved conversations</h1>{notice}{}{limit}{contents}<p><a href=\"{PANEL}\">Back to Assistant chat</a></p>",
            form(&fields, &format!("{search}{list}"))
        ),
    )
}

fn copy_row(copy: &Copy) -> String {
    let fields = copy_fields(&copy.source, copy);
    let resume = Button::main("Open").sends("command", "resume");
    let delete = Button::quiet("Delete…").sends("command", "confirm_delete");
    let number = format!("{fields}<label>Turn number <input type=\"number\" name=\"turn\" min=\"1\" max=\"{MAX_TURNS}\" required></label>");
    let branch = Button::soft("Branch after turn").sends("command", "branch");
    let regenerate = Button::quiet("Prepare regeneration").sends("command", "regenerate");
    let name =
        format!("{fields}<label>Conversation name <input name=\"title\" maxlength=\"120\" value=\"{}\" required></label>", html_escape(&copy.title));
    let folder = format!(
        "{fields}<label>Folder <input name=\"folder\" maxlength=\"120\" value=\"{}\"></label><p>Leave empty to remove from a folder.</p>",
        html_escape(copy.folder.as_deref().unwrap_or(""))
    );
    let source_label = sources().find(|(id, _)| *id == copy.source).map_or("Sample", |(_, label)| label);
    format!(
        "<li><h3>{}</h3><p>{} · {} · Saved {} · Expires {}</p>{}<details><summary>Rename or organize</summary>{}{}</details><details><summary>Branch or regenerate</summary>{}</details></li>",
        html_escape(&copy.title),
        html_escape(copy.folder.as_deref().unwrap_or("No folder")),
        html_escape(source_label),
        date(copy.saved),
        date(copy.expires),
        form(&fields, &format!("{resume}{delete}")),
        form(&name, &Button::quiet("Rename").sends("command", "rename").to_string()),
        form(&folder, &Button::quiet("Move to folder").sends("command", "organize").to_string()),
        form(&number, &format!("{branch}{regenerate}"))
    )
}

fn confirm_delete(source: &str, copy: &Copy, confirmation: &str) -> Response {
    let delete = Button::danger("Delete private copy").sends("command", "delete");
    let cancel = Button::soft("Cancel").sends("command", "list");
    let controls = form(&(copy_fields(source, copy) + &hidden("confirmation", confirmation)), &format!("{delete}{cancel}"));
    frame(Code::OK, &format!("<h1>Delete this private copy?</h1><p>{}</p><p>Saved {}.</p>{controls}", html_escape(&copy.title), date(copy.saved)))
}

fn copy_fields(source: &str, copy: &Copy) -> String {
    format!("{}{}{}", hidden("source", source), hidden("id", &copy.id), hidden("revision", &copy.revision.to_string()))
}

fn date(seconds: i64) -> String {
    chrono::DateTime::from_timestamp(seconds, 0).map_or_else(|| "Unavailable".into(), |date| date.format("%Y-%m-%d %H:%M UTC").to_string())
}

fn hidden(name: &str, value: &str) -> String {
    format!("<input type=\"hidden\" name=\"{name}\" value=\"{}\">", html_escape(value))
}

fn form(fields: &str, controls: &str) -> String {
    format!("<form method=\"post\" action=\"{PATH}\">{fields}{controls}</form>")
}

fn unavailable(status: Code) -> Response {
    match status {
        Code::FORBIDDEN | Code::SERVICE_UNAVAILABLE => frame(
            status,
            &format!(
                "<h1>Private copies unavailable</h1><p>Check your session and Assistant access.</p><p><a href=\"{PANEL}\">Back to Assistant chat</a></p>"
            ),
        ),
        Code::CONFLICT | Code::GONE => frame(
            status,
            &format!(
                "<h1>Refresh saved conversations</h1><p>The conversation may have changed, expired or been deleted. Check the latest version before retrying.</p>\
                <p><a href=\"{PATH}\">Refresh saved conversations</a></p><p><a href=\"{PANEL}\">Back to Assistant chat</a></p>"
            ),
        ),
        _ => refusal(status),
    }
}
