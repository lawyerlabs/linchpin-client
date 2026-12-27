//! Draft pages (ADR 0026): the list, saved proceedings, new documents and the editor.
//!
//! Every page is server-rendered. IDs and revisions are in form fields and never in an address, so a
//! page that needs one is the answer to a POST. The Draft service checks each request again; the
//! checks here only choose what to show.

mod editor;
mod form;
mod research;

use super::plugin_pages::Client;
use super::{
    AppState, AuthError, Shell, confirm, disconnected, exact_origin, gate, host_ok, html_escape, misdirected, missing, page, session_cookie,
    session_tag, signed_out,
};
use crate::draft::{DraftState, MAX_DOCUMENT_REQUEST};
use crate::firm_sign::valid_hex32 as valid_id;
use crate::share::{ForwardError, Method, Upstream};
use axum::{
    Form, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Request, State},
    http::{HeaderMap, StatusCode},
    middleware::Next,
    response::Response,
    routing::{get, post},
};
use form::{Entered, Step, View};
use linchpin_auth_client::Secret;
use linchpin_draft_contract::{Document, Problem, Values};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};

const HOME: &str = "/app/draft";
/// The values of the largest form, with three bytes for each byte that the browser encodes.
const FORM_LIMIT: usize = 4 * 1024 * 1024;
/// Forms with IDs only.
const SMALL: usize = 4096;
const RETENTION_DAYS: i64 = 30;

const NO_ACCESS: &str = "You cannot use Draft. Ask your administrator for access.";
const EXPIRED: &str = "The Draft licence of your firm is not active. You can open, download, delete and recover documents. You cannot create or change them. Contact your administrator.";
const UNSURE: &str = "Linchpin cannot confirm the result. Look at the list before you try again.";

pub fn routes() -> Router<AppState> {
    let small = || DefaultBodyLimit::max(SMALL);
    let fields = || DefaultBodyLimit::max(FORM_LIMIT);
    Router::new()
        .route(HOME, get(start).post(start_for).layer(small()))
        .route("/app/draft/proceeding", post(proceeding_open).layer(small()))
        .route("/app/draft/proceeding/save", post(proceeding_save).layer(fields()))
        .route("/app/draft/new", post(new_document).layer(fields()))
        .route("/app/draft/open", post(editor::open).layer(small()))
        .route("/app/draft/version", post(editor::version).layer(small()))
        .route("/app/draft/download", post(editor::download).layer(small()))
        .route("/app/draft/delete", post(delete).layer(small()))
        .route("/app/draft/delete/confirm", post(delete_confirm).layer(small()))
        .route("/app/draft/recover", post(recover).layer(small()))
        .route("/app/draft/page.js", get(editor::script))
        .route("/app/draft/form.js", get(editor::form_script))
        .route("/app/draft/editor/{*path}", get(editor::file))
        .route("/app/draft/api/{call}", post(editor::api).layer(DefaultBodyLimit::max(MAX_DOCUMENT_REQUEST)))
}

// ── menu ─────────────────────────────────────────────────────────────────────

tokio::task_local! {
    /// Whether the menu of this page shows Draft.
    static IN_MENU: bool;
}

/// Set by [`menu`] for each page. Without it, the menu does not show Draft.
pub(super) fn in_menu() -> bool {
    IN_MENU.try_with(|shown| *shown).unwrap_or(false)
}

/// Finds whether the person can use Draft, before a page draws the menu.
pub(super) async fn menu(State(s): State<AppState>, request: Request, next: Next) -> Response {
    let shown = shown_in_menu(&s, request.uri().path(), request.headers()).await;
    IN_MENU.scope(shown, next.run(request)).await
}

async fn shown_in_menu(s: &AppState, path: &str, headers: &HeaderMap) -> bool {
    /// A slow Draft service must not hold the other pages.
    const WAIT: Duration = Duration::from_secs(2);
    // Files, API answers and the Draft pages do not need the menu check.
    let is_page = path.starts_with("/app") && !path.contains('.') && !path.contains("/api/") && !path.starts_with(HOME);
    let Some(draft) = s.draft.as_ref().filter(|_| is_page && host_ok(headers, &s.expected_hostname)) else { return false };
    let Some(session) = session_cookie(headers) else { return false };
    let tag = session_tag(&session);
    if let Some(shown) = draft.in_menu(&tag) {
        return shown;
    }
    let check = async {
        let (token, person) = delegate(draft, session).await.ok()?;
        match call::<Value>(draft, &token, "owners", &json!({"caller": person})).await {
            Ok(_) => Some(true),
            Err(Fail::Refused { code, .. }) if code == "not_authorized" => Some(false),
            Err(_) => None,
        }
    };
    let shown = tokio::time::timeout(WAIT, check).await.unwrap_or(None);
    draft.set_menu(&tag, shown);
    shown.unwrap_or(false)
}

// ── the Draft service ────────────────────────────────────────────────────────

/// Why a call to the Draft service gave no result.
#[derive(Debug)]
enum Fail {
    NotSent,
    /// It was sent, and the answer is not known.
    Unsure,
    Unexpected,
    Refused {
        status: u16,
        code: String,
        reason: String,
        at: String,
    },
}

/// The delegated token, and the Auth user ID.
async fn delegate(draft: &Arc<DraftState>, session: String) -> Result<(String, String), AuthError> {
    let exchange = draft.exchange.clone();
    let done = tokio::task::spawn_blocking(move || exchange.delegate(Secret::from_string(session))).await;
    done.unwrap_or(Err(AuthError::Unavailable)).map(|(token, person)| (token.expose().to_owned(), person))
}

async fn call_raw(draft: &Arc<DraftState>, token: &str, path: &str, body: Bytes) -> Result<Vec<u8>, Fail> {
    let request = Upstream {
        method: Method::Post,
        path: format!("/staff/v1/{path}"),
        content_type: "application/json",
        bearer: token.to_owned(),
        headers: vec![],
        body,
    };
    let forward = draft.forward.clone();
    let reply = tokio::task::spawn_blocking(move || forward.forward(request)).await.unwrap_or(Err(ForwardError::Unknown)).map_err(|e| match e {
        ForwardError::NotSent => Fail::NotSent,
        ForwardError::Unknown => Fail::Unsure,
        ForwardError::TooLarge => Fail::Unexpected,
    })?;
    if matches!(reply.status, 200 | 201) {
        return Ok(reply.body);
    }
    #[derive(Deserialize)]
    struct Wire {
        error: Error,
    }
    #[derive(Deserialize)]
    struct Error {
        code: String,
        #[serde(default)]
        reason: String,
        #[serde(default)]
        at: String,
    }
    let wire: Wire = serde_json::from_slice(&reply.body).map_err(|_| Fail::Unexpected)?;
    Err(Fail::Refused { status: reply.status, code: wire.error.code, reason: wire.error.reason, at: wire.error.at })
}

async fn call<T: DeserializeOwned>(draft: &Arc<DraftState>, token: &str, path: &str, body: &Value) -> Result<T, Fail> {
    let reply = call_raw(draft, token, path, body.to_string().into()).await?;
    serde_json::from_slice(&reply).map_err(|_| Fail::Unexpected)
}

impl Fail {
    /// Whether the change can still have happened.
    fn unsure(&self) -> bool {
        match self {
            Self::NotSent => false,
            Self::Unsure | Self::Unexpected => true,
            Self::Refused { code, .. } => matches!(code.as_str(), "outcome_unknown" | "unconfirmed"),
        }
    }

    fn is(&self, wanted: &str) -> bool {
        matches!(self, Self::Refused { code, .. } if code == wanted)
    }

    /// A stable code for the page script.
    fn code(&self) -> &str {
        match self {
            Self::NotSent => "unavailable",
            Self::Unsure | Self::Unexpected => "outcome_unknown",
            Self::Refused { code, .. } => code,
        }
    }

    /// The status and the words for a person.
    fn explain(&self, draft: &DraftState, document: Option<&Document>) -> (StatusCode, String) {
        const DOWN: &str = "Draft cannot be reached. Nothing was changed. Try again later.";
        let (status, code, reason, at) = match self {
            Self::NotSent => return (StatusCode::SERVICE_UNAVAILABLE, DOWN.to_owned()),
            Self::Unsure | Self::Unexpected => return (StatusCode::BAD_GATEWAY, UNSURE.to_owned()),
            Self::Refused { status, code, reason, at } => (*status, code.as_str(), reason.as_str(), at.as_str()),
        };
        let words = match code {
            "not_authorized" => NO_ACCESS.to_owned(),
            "not_found" => "That item was not found, or you cannot open it.".to_owned(),
            "licence_inactive" => EXPIRED.to_owned(),
            "conflict" => "There is a newer version. Nothing was changed.".to_owned(),
            "damaged" => "Linchpin cannot read this item because its data is damaged. Contact your administrator.".to_owned(),
            "outcome_unknown" | "unconfirmed" => UNSURE.to_owned(),
            "too_large" => TOO_LARGE.to_owned(),
            "refused" => refusal(draft, document, reason, at),
            "invalid_input" | "unsupported_type" => "Draft did not accept the request. Nothing was changed.".to_owned(),
            _ => DOWN.to_owned(),
        };
        (StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY), words)
    }
}

const TOO_LARGE: &str = "This document is too large. The maximum is 10 MB. Nothing was changed.";

/// The reason that Draft refused a document or its values.
fn refusal(draft: &DraftState, document: Option<&Document>, reason: &str, at: &str) -> String {
    // The place is the tag of a part, a field or a paragraph, such as `field:court_name`.
    let key = at.rsplit_once(':').map_or(at, |(_, key)| key);
    let template = document.map(|d| &d.template);
    let is_field = draft.contract.shared(key).is_some() || template.is_some_and(|t| t.own_fields().any(|f| f.key == key));
    let place = if is_field { form::label(&draft.contract, template, key) } else { key.replace(['_', '-'], " ") };
    let place = if place.is_empty() { String::new() } else { format!(" ({place})") };
    match reason {
        "part_changed" | "field_changed" | "block_changed" | "part_moved" | "field_moved" | "unbalanced" | "unknown_tag" => format!(
            "Text in a locked part of the document changed{place}. Nothing was applied. Undo that change in the editor or restore an earlier version, then apply again."
        ),
        "part_missing" | "block_missing" => {
            format!("A locked part of the document is missing{place}. Nothing was applied. Restore an earlier version, then apply again.")
        }
        "part_repeated" | "block_repeated" => {
            format!("A locked part is in the document more than once{place}. Nothing was applied. Delete the copy, then apply again.")
        }
        "too_large" | "expanded_too_large" | "content_too_large" | "xml_too_large" | "too_many_entries" | "too_complex" => TOO_LARGE.to_owned(),
        "prompt_left" => {
            "Linchpin cannot take a prompt out of this document, so it did not make the file. Replace or delete each prompt. Then try again."
                .to_owned()
        }
        "values" | "values_too_large" | "missing_value" | "field_not_used" => {
            "Draft did not accept some of the values. Nothing was changed.".to_owned()
        }
        "template" | "template_version" | "layout_version" => {
            "This version of Linchpin cannot build this document. Contact your administrator.".to_owned()
        }
        _ => format!("Draft does not accept this Word file. Nothing was changed. Reason: {}.", reason.replace('_', " ")),
    }
}

// ── request guard ────────────────────────────────────────────────────────────

/// A finished answer that ends the request.
struct Stop(Box<Response>);

impl axum::response::IntoResponse for Stop {
    fn into_response(self) -> Response {
        *self.0
    }
}

type Page = Result<Response, Stop>;

#[derive(Deserialize)]
struct Owner {
    user_id: String,
    display_name: String,
}

/// What the Draft service says about a person: whose documents they can open, and the licence.
#[derive(Deserialize)]
struct Access {
    owners: Vec<Owner>,
    licence_active: bool,
}

async fn access(draft: &Arc<DraftState>, token: &str, person: &str) -> Result<Access, Fail> {
    call(draft, token, "owners", &json!({"caller": person})).await
}

/// An admitted person, with everything a page needs.
struct Staff {
    draft: Arc<DraftState>,
    settings: Option<Arc<crate::firm_settings::FirmSettingsStore>>,
    session: String,
    shell: Shell,
    /// The External Plugins of the firm, for Research.
    plugins: Option<Client>,
    token: String,
    person: String,
    /// The other people whose documents this person can open.
    owners: Vec<Owner>,
    /// The licence is active.
    active: bool,
}

impl Staff {
    /// Checks in order: host, session, origin (for a POST), Draft access.
    async fn open(s: &AppState, headers: &HeaderMap, change: bool) -> Result<Self, Stop> {
        let stop = |response: Response| Stop(Box::new(response));
        if !host_ok(headers, &s.expected_hostname) {
            return Err(stop(misdirected()));
        }
        let Some(draft) = s.draft.clone() else {
            gate(s, headers).await.map_err(Stop)?;
            return Err(stop(missing(&Shell::read(s).await)));
        };
        let Some(session) = session_cookie(headers) else { return Err(stop(signed_out())) };
        let mut shell = Shell::read(s).await;
        let refuse = |shell: &Shell, status, words: &str| stop(page(status, "Draft", "draft", shell, &format!("<h1>Draft</h1>{}", alert(words))));
        if change && !exact_origin(headers, &s.expected_hostname) {
            return Err(refuse(&shell, StatusCode::FORBIDDEN, "Request refused. Cross-origin requests are not accepted."));
        }
        let (token, person) = delegate(&draft, session.clone()).await.map_err(|error| match error {
            AuthError::Rejected | AuthError::Expired | AuthError::AccountDisabled | AuthError::DeviceRevoked => stop(signed_out()),
            AuthError::Denied => refuse(&shell, StatusCode::FORBIDDEN, NO_ACCESS),
            _ => stop(disconnected()),
        })?;
        let tag = session_tag(&session);
        let access = match access(&draft, &token, &person).await {
            Ok(access) => access,
            Err(fail) => {
                draft.set_menu(&tag, fail.is("not_authorized").then_some(false));
                let (status, words) = fail.explain(&draft, None);
                return Err(refuse(&shell, status, &words));
            }
        };
        draft.set_menu(&tag, Some(true));
        shell.draft = true;
        let plugins = Client::new(s, session.clone());
        Ok(Self {
            draft,
            plugins,
            settings: s.firm_settings.clone(),
            session,
            shell,
            token,
            person,
            owners: access.owners,
            active: access.licence_active,
        })
    }

    async fn call<T: DeserializeOwned>(&self, path: &str, body: Value) -> Result<T, Fail> {
        call(&self.draft, &self.token, path, &body).await
    }

    fn respond(&self, status: StatusCode, main: &str) -> Response {
        page(status, "Draft", "draft", &self.shell, main)
    }

    fn stop(&self, status: StatusCode, words: &str) -> Stop {
        let back = format!("<h1>Draft</h1>{}<p><a href=\"{HOME}\">Back to Draft</a></p>", alert(words));
        Stop(Box::new(self.respond(status, &back)))
    }

    fn fail(&self, fail: &Fail) -> Stop {
        let (status, words) = fail.explain(&self.draft, None);
        self.stop(status, &words)
    }

    fn bad(&self) -> Stop {
        self.stop(StatusCode::BAD_REQUEST, "Draft did not accept the request. Nothing was changed. Start again from the list.")
    }

    fn need_licence(&self) -> Result<(), Stop> {
        if self.active { Ok(()) } else { Err(self.stop(StatusCode::FORBIDDEN, EXPIRED)) }
    }

    /// The owner that a form names. The service checks the link again.
    fn owner(&self, id: &str) -> Result<String, Stop> {
        if id == self.person || self.owners.iter().any(|o| o.user_id == id) { Ok(id.to_owned()) } else { Err(self.bad()) }
    }

    fn owner_name(&self, id: &str) -> String {
        if id == self.person {
            return "You".to_owned();
        }
        self.owners.iter().find(|o| o.user_id == id).map_or_else(|| "Another person".to_owned(), |o| html_escape(&o.display_name))
    }
}

fn alert(words: &str) -> String {
    format!("<p class=\"error\" role=\"alert\">{}</p>", html_escape(words))
}

fn note(words: &str) -> String {
    format!("<p role=\"status\"><strong>{}</strong></p>", html_escape(words))
}

fn hidden(name: &str, value: &str) -> String {
    format!("<input type=\"hidden\" name=\"{name}\" value=\"{}\">", html_escape(value))
}

/// A form with one button.
fn button(action: &str, fields: &[(&str, &str)], words: &str, about: &str) -> String {
    let fields: String = fields.iter().map(|(name, value)| hidden(name, value)).collect();
    format!(
        "<form method=\"post\" action=\"{action}\">{fields}<button type=\"submit\" class=\"draft-step\" aria-label=\"{words}: {}\">{words}</button></form>",
        html_escape(about)
    )
}

fn when(time: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(time).map_or_else(|_| "Unknown".to_owned(), |time| super::time_html(time.timestamp()))
}

// ── records ──────────────────────────────────────────────────────────────────

/// A document in a list.
#[derive(Deserialize, Clone)]
struct Draft {
    id: String,
    owner: String,
    updated: String,
    revision: u64,
    template: String,
    template_version: u32,
    versions: Vec<u64>,
    saved: Vec<Option<String>>,
    incomplete: bool,
    deleted_at: Option<String>,
    title: String,
    court_file_number: String,
}

/// A saved proceeding in a list.
#[derive(Deserialize, Clone)]
struct Proceeding {
    id: String,
    owner: String,
    updated: String,
    revision: u64,
    deleted_at: Option<String>,
    title: String,
    court_file_number: String,
}

impl Draft {
    fn document<'a>(&self, draft: &'a DraftState) -> Option<&'a Document> {
        draft.release.document(&self.template, self.template_version)
    }

    fn kind(&self, draft: &DraftState) -> String {
        self.document(draft).map_or_else(|| "Document".to_owned(), |d| d.template.name.clone())
    }

    fn name(&self, draft: &DraftState) -> String {
        format!("{} - {}", self.kind(draft), titled(&self.title))
    }
}

fn titled(title: &str) -> &str {
    if title.is_empty() { "No parties yet" } else { title }
}

#[derive(Deserialize)]
struct OpenProceeding {
    proceeding: Proceeding,
    values: Values,
}

// ── start page ───────────────────────────────────────────────────────────────

async fn start(State(s): State<AppState>, headers: HeaderMap) -> Page {
    let staff = Staff::open(&s, &headers, false).await?;
    let owner = staff.person.clone();
    start_page(&staff, &owner, "").await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ForOwner {
    owner: String,
}

async fn start_for(State(s): State<AppState>, headers: HeaderMap, Form(body): Form<ForOwner>) -> Page {
    let staff = Staff::open(&s, &headers, true).await?;
    let owner = staff.owner(&body.owner)?;
    start_page(&staff, &owner, "").await
}

/// `said` is HTML that comes first, such as the result of the last step.
async fn start_page(staff: &Staff, owner: &str, said: &str) -> Page {
    #[derive(Deserialize)]
    struct Documents {
        documents: Vec<Draft>,
        damaged: usize,
        unavailable: usize,
    }
    #[derive(Deserialize)]
    struct Proceedings {
        proceedings: Vec<Proceeding>,
        damaged: usize,
        unavailable: usize,
    }
    let body = json!({"owner": owner});
    let (documents, proceedings) =
        tokio::join!(staff.call::<Documents>("documents/list", body.clone()), staff.call::<Proceedings>("proceedings/list", body.clone()));
    let mut documents = documents.map_err(|e| staff.fail(&e))?;
    let mut proceedings = proceedings.map_err(|e| staff.fail(&e))?;
    documents.documents.sort_by(|a, b| b.updated.cmp(&a.updated));
    proceedings.proceedings.sort_by(|a, b| b.updated.cmp(&a.updated));
    let (old_documents, documents_now): (Vec<_>, Vec<_>) = documents.documents.into_iter().partition(|d| d.deleted_at.is_some());
    let (old_proceedings, proceedings_now): (Vec<_>, Vec<_>) = proceedings.proceedings.into_iter().partition(|p| p.deleted_at.is_some());

    let mut main = format!("<h1>Draft</h1>{said}");
    if !staff.active {
        main += &alert(EXPIRED);
    }
    if !staff.owners.is_empty() {
        let options: String = std::iter::once((staff.person.as_str(), "Your documents".to_owned()))
            .chain(staff.owners.iter().map(|o| (o.user_id.as_str(), html_escape(&o.display_name))))
            .map(|(id, name)| format!("<option value=\"{}\"{}>{name}</option>", html_escape(id), if id == owner { " selected" } else { "" }))
            .collect();
        main += &format!(
            "<form method=\"post\" action=\"{HOME}\" class=\"list-filter\"><p><label for=\"draft-owner\">Whose documents</label>\
             <select id=\"draft-owner\" name=\"owner\">{options}</select></p><p><button type=\"submit\">Show</button></p></form>"
        );
    }
    if documents.unavailable + proceedings.unavailable > 0 {
        main += &alert("Some items cannot be read now, so this list is not complete. Try again later.");
    }
    if documents.damaged + proceedings.damaged > 0 {
        main += &alert("The data of some items is damaged, so this list is not complete. Contact your administrator.");
    }
    if staff.active {
        main += &new_document_section(staff, owner, &proceedings_now, None);
    }

    main += "<section class=\"draft-section\" aria-labelledby=\"h-draft-proceedings\"><h2 id=\"h-draft-proceedings\">Saved proceedings</h2>";
    if staff.active {
        main += &format!(
            "<form method=\"post\" action=\"/app/draft/proceeding\">{}<p><button type=\"submit\">New proceeding</button></p></form>",
            hidden("owner", owner)
        );
    }
    if proceedings_now.is_empty() {
        main += "<p>There are no saved proceedings. A proceeding holds the court, the parties and the lawyers. You can use it for more than one document.</p>";
    } else {
        let rows: String = proceedings_now
            .iter()
            .map(|p| {
                format!(
                    "<tr><th scope=\"row\">{}{}</th><td>{}</td><td class=\"draft-actions\">{}{}</td></tr>",
                    html_escape(titled(&p.title)),
                    facts(&[&p.court_file_number]),
                    when(&p.updated),
                    button("/app/draft/proceeding", &[("id", &p.id)], "Open", titled(&p.title)),
                    button("/app/draft/delete", &[("kind", "proceeding"), ("id", &p.id)], "Delete", titled(&p.title)),
                )
            })
            .collect();
        main += &table(&["Title", "Last change", "Actions"], &rows);
    }
    main += "</section><section class=\"draft-section\" aria-labelledby=\"h-draft-documents\"><h2 id=\"h-draft-documents\">Documents</h2>";
    if documents_now.is_empty() {
        main += "<p>There are no documents.</p>";
    } else {
        let rows: String = documents_now
            .iter()
            .map(|d| {
                let name = d.name(&staff.draft);
                format!(
                    "<tr><th scope=\"row\">{}{}<div>Owner: {}</div></th><td>{}</td><td>{}</td><td class=\"draft-actions\">{}{}</td></tr>",
                    html_escape(titled(&d.title)),
                    facts(&[&d.kind(&staff.draft), &d.court_file_number]),
                    staff.owner_name(&d.owner),
                    when(&d.updated),
                    if d.incomplete { "Incomplete" } else { "Complete" },
                    button("/app/draft/open", &[("id", &d.id)], "Open", &name),
                    button("/app/draft/delete", &[("kind", "document"), ("id", &d.id)], "Delete", &name),
                )
            })
            .collect();
        main += &table(&["Title", "Last change", "State", "Actions"], &rows);
    }
    main += "</section>";
    if !old_documents.is_empty() || !old_proceedings.is_empty() {
        let row = |title: &str, kind: &str, words: &str, id: &str, deleted: Option<&String>| {
            let deleted = deleted.map(String::as_str).unwrap_or_default();
            let last = chrono::DateTime::parse_from_rfc3339(deleted)
                .map_or_else(|_| "Unknown".to_owned(), |t| super::time_html((t + chrono::Duration::days(RETENTION_DAYS)).timestamp()));
            format!(
                "<tr><th scope=\"row\">{}</th><td>{}</td><td>{last}</td><td class=\"draft-actions\">{}</td></tr>",
                html_escape(titled(title)),
                html_escape(words),
                button("/app/draft/recover", &[("kind", kind), ("id", id), ("owner", owner)], "Recover", titled(title)),
            )
        };
        let rows: String = old_documents
            .iter()
            .map(|d| row(&d.title, "document", &d.kind(&staff.draft), &d.id, d.deleted_at.as_ref()))
            .chain(old_proceedings.iter().map(|p| row(&p.title, "proceeding", "Proceeding", &p.id, p.deleted_at.as_ref())))
            .collect();
        main += &format!(
            "<details><summary>Deleted items</summary><p>You can recover an item for {RETENTION_DAYS} days. Then it is deleted permanently.</p>{}</details>",
            table(&["Title", "Item", "Deleted permanently after", "Actions"], &rows)
        );
    }
    Ok(staff.respond(StatusCode::OK, &main))
}

/// Facts below a title. A column for each would push the buttons out of a small window.
fn facts(facts: &[&str]) -> String {
    facts.iter().filter(|fact| !fact.is_empty()).map(|fact| format!("<div>{}</div>", html_escape(fact))).collect()
}

fn table(names: &[&str], rows: &str) -> String {
    let names: String = names.iter().map(|name| format!("<th scope=\"col\">{name}</th>")).collect();
    format!("<div class=\"table-scroll\"><table class=\"list-table\"><thead><tr>{names}</tr></thead><tbody>{rows}</tbody></table></div>")
}

/// The official form and its version date, or the rule and its date.
fn form_words(document: &Document) -> String {
    let form = &document.template.form;
    match (&form.number, &form.version_date) {
        (Some(number), Some(date)) => format!("Form {number}, version of {date}"),
        (Some(number), None) => format!("Form {number}"),
        (None, Some(date)) => format!("rules of {date}"),
        (None, None) => String::new(),
    }
}

fn new_document_section(staff: &Staff, owner: &str, proceedings: &[Proceeding], chosen: Option<&str>) -> String {
    let heading = "<section aria-labelledby=\"h-draft-new\"><h2 id=\"h-draft-new\">New document</h2>";
    if proceedings.is_empty() {
        return format!("{heading}<p>Save a proceeding first. Then choose a document.</p></section>");
    }
    let options: String = proceedings
        .iter()
        .map(|p| {
            let number = if p.court_file_number.is_empty() { String::new() } else { format!(" ({})", p.court_file_number) };
            let selected = if chosen == Some(p.id.as_str()) { " selected" } else { "" };
            format!("<option value=\"{}\"{selected}>{}</option>", p.id, html_escape(&format!("{}{number}", titled(&p.title))))
        })
        .collect();
    let kinds: String = staff
        .draft
        .release
        .offered()
        .map(|d| {
            let form = form_words(d);
            let form = if form.is_empty() { form } else { format!(" ({form})") };
            format!("<option value=\"{}\">{}</option>", html_escape(&d.template.slug), html_escape(&format!("{}{form}", d.template.name)))
        })
        .collect();
    format!(
        "{heading}<form method=\"post\" action=\"/app/draft/new\" class=\"list-filter\">{}\
         <p><label for=\"draft-proceeding\">Proceeding</label><select id=\"draft-proceeding\" name=\"proceeding\">{options}</select></p>\
         <p><label for=\"draft-template\">Document</label><select id=\"draft-template\" name=\"template\">{kinds}</select></p>\
         <p><button type=\"submit\" name=\"do\" value=\"continue\">Continue</button></p></form></section>",
        hidden("owner", owner)
    )
}

// ── proceedings ──────────────────────────────────────────────────────────────

/// The first button of a form is the one that Enter presses, so it must not remove a row.
const ENTER: &str = "<button type=\"submit\" name=\"do\" value=\"refresh\" class=\"visually-hidden\" tabindex=\"-1\" aria-hidden=\"true\">Update</button><input type=\"hidden\" name=\"focus\" value=\"\">";

const FORM_SCRIPT: &str = "<script type=\"module\" src=\"/app/draft/form.js\"></script>";

struct ProceedingForm {
    owner: String,
    /// The ID and revision, or `None` for a new proceeding.
    saved: Option<(String, u64)>,
    /// A new proceeding is created once, also when the browser sends the form again.
    once: String,
    entered: Entered,
}

fn proceeding_page(
    staff: &Staff,
    status: StatusCode,
    form: &ProceedingForm,
    problems: &[Problem],
    focus: Option<&str>,
    said: &str,
    unsaved: bool,
) -> Response {
    let view =
        View { contract: &staff.draft.contract, template: None, entered: &form.entered, problems, resolved: None, focus, read_only: !staff.active };
    let (id, revision) = form.saved.as_ref().map(|(id, revision)| (id.as_str(), revision.to_string())).unwrap_or_default();
    let said = if staff.active { said.to_owned() } else { format!("{}{said}", alert(EXPIRED)) };
    let change =
        if form.saved.is_some() { "<p>A change here affects new documents only. Documents that you have keep their values.</p>" } else { "" };
    let actions = if staff.active {
        "<p class=\"draft-buttons\"><button type=\"submit\" name=\"do\" value=\"save\">Save proceeding</button> \
         <button type=\"submit\" class=\"draft-step\" name=\"do\" value=\"start\">Save and start a document</button> <a href=\"/app/draft\">Cancel</a></p>\
         <p class=\"muted\">You can save a proceeding that is not complete.</p>"
    } else {
        "<p><a href=\"/app/draft\">Back to Draft</a></p>"
    };
    let main = format!(
        "<h1>{}</h1>{said}{}{change}<form method=\"post\" action=\"/app/draft/proceeding/save\" class=\"draft-form\" autocomplete=\"off\" novalidate data-guard{}>\
         {ENTER}{}{}{}{}{}{}{actions}</form>{FORM_SCRIPT}",
        if form.saved.is_some() { "Proceeding" } else { "New proceeding" },
        form::problem_summary(&staff.draft.contract, None, problems),
        if unsaved { " data-unsaved" } else { "" },
        hidden("owner", &form.owner),
        hidden("id", id),
        hidden("revision", &revision),
        hidden("once", &form.once),
        if staff.active { lawyers(staff) } else { String::new() },
        view.shared(),
    );
    staff.respond(status, &main)
}

fn lawyers(staff: &Staff) -> String {
    let saved = staff.settings.as_ref().and_then(|store| store.read().ok()).map(|settings| settings.lawyers).unwrap_or_default();
    if saved.is_empty() {
        return "<p class=\"muted\">An administrator can add your firm's lawyers in Settings, Firm details. Then you can choose one here.</p>"
            .to_owned();
    }
    let options: String = saved.iter().map(|l| format!("<option value=\"{}\">{}</option>", html_escape(&l.id), html_escape(&l.name))).collect();
    format!(
        "<div class=\"draft-field\"><label for=\"draft-lawyer\">Use a lawyer from Settings</label><select id=\"draft-lawyer\" name=\"lawyer\">{options}</select><br>\
         <button type=\"submit\" class=\"draft-step\" name=\"do\" value=\"lawyer\">Fill in the lawyer</button></div>"
    )
}

/// Copies the firm and one lawyer from Settings into the fields.
fn use_lawyer(staff: &Staff, id: &str, values: &mut Values) -> bool {
    let Some(settings) = staff.settings.as_ref().and_then(|store| store.read().ok()) else { return false };
    let Some(lawyer) = settings.lawyers.iter().find(|l| l.id == id) else { return false };
    for (key, value) in [
        ("firm_name", settings.firm_name.as_deref().unwrap_or_default()),
        ("lawyer_address", settings.firm_address.as_deref().unwrap_or_default()),
        ("lawyer_name", &lawyer.name),
        ("lawyer_lso_number", &lawyer.lso_number),
        ("lawyer_phone", &lawyer.phone),
        ("lawyer_email", &lawyer.email),
    ] {
        if !value.is_empty() {
            values.insert(key.to_owned(), json!(value));
        }
    }
    true
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WhichProceeding {
    /// For a new proceeding.
    owner: Option<String>,
    id: Option<String>,
}

async fn proceeding_open(State(s): State<AppState>, headers: HeaderMap, Form(body): Form<WhichProceeding>) -> Page {
    let staff = Staff::open(&s, &headers, true).await?;
    let form = match (body.owner, body.id) {
        (Some(owner), None) => {
            staff.need_licence()?;
            ProceedingForm { owner: staff.owner(&owner)?, saved: None, once: once(&staff)?, entered: Entered::default() }
        }
        (None, Some(id)) => load_proceeding(&staff, &id).await?,
        _ => return Err(staff.bad()),
    };
    Ok(proceeding_page(&staff, StatusCode::OK, &form, &[], None, "", false))
}

async fn load_proceeding(staff: &Staff, id: &str) -> Result<ProceedingForm, Stop> {
    let open: OpenProceeding = read_proceeding(staff, id).await?;
    Ok(ProceedingForm {
        owner: open.proceeding.owner,
        saved: Some((open.proceeding.id, open.proceeding.revision)),
        once: String::new(),
        entered: Entered { proceeding: open.values, ..Default::default() },
    })
}

async fn read_proceeding(staff: &Staff, id: &str) -> Result<OpenProceeding, Stop> {
    if !valid_id(id) {
        return Err(staff.bad());
    }
    staff.call("proceedings/read", json!({"id": id})).await.map_err(|e| staff.fail(&e))
}

fn once(staff: &Staff) -> Result<String, Stop> {
    staff.draft.once.issue().ok_or_else(|| staff.stop(StatusCode::SERVICE_UNAVAILABLE, "Linchpin cannot start this step. Try again."))
}

const REPEATED: &str = "This was already saved. Find it in the list.";

async fn proceeding_save(State(s): State<AppState>, headers: HeaderMap, Form(pairs): Form<Vec<(String, String)>>) -> Page {
    let staff = Staff::open(&s, &headers, true).await?;
    staff.need_licence()?;
    let contract = &staff.draft.contract;
    let mut sent = form::read(pairs, contract, None, &["owner", "id", "revision", "once", "do", "focus", "lawyer"]).ok_or_else(|| staff.bad())?;
    let control = |name: &str| sent.controls.get(name).map(String::as_str).unwrap_or_default();
    let saved = match (control("id"), control("revision")) {
        ("", "") => None,
        (id, revision) if valid_id(id) => Some((id.to_owned(), revision.parse().map_err(|_| staff.bad())?)),
        _ => return Err(staff.bad()),
    };
    let (action, once, lawyer) = (control("do").to_owned(), control("once").to_owned(), control("lawyer").to_owned());
    let mut focus = Some(control("focus").to_owned()).filter(|f| !f.is_empty());
    let owner = staff.owner(control("owner"))?;
    if let Some(step) = Step::parse(&action) {
        focus = sent.entered.step(&step, contract, None).ok_or_else(|| staff.bad())?.or(focus);
    }
    sent.entered.compact();
    let mut form = ProceedingForm { owner, saved, once, entered: sent.entered };
    let problems = contract.check_proceeding(&form.entered.proceeding).err().unwrap_or_default();
    match action.as_str() {
        "save" | "start" => {}
        "lawyer" => {
            let said = if use_lawyer(&staff, &lawyer, &mut form.entered.proceeding) {
                note("The lawyer's details are filled in. Check them, then save.")
            } else {
                alert("That lawyer is not in Settings now. Nothing was filled in.")
            };
            let problems = contract.check_proceeding(&form.entered.proceeding).err().unwrap_or_default();
            return Ok(proceeding_page(&staff, StatusCode::OK, &form, &problems, Some("p.lawyer_name"), &said, true));
        }
        _ if Step::parse(&action).is_some() => return Ok(proceeding_page(&staff, StatusCode::OK, &form, &problems, focus.as_deref(), "", true)),
        _ => return Err(staff.bad()),
    }
    if !problems.is_empty() {
        return Ok(proceeding_page(&staff, StatusCode::UNPROCESSABLE_ENTITY, &form, &problems, None, "", true));
    }
    #[derive(Deserialize)]
    struct Saved {
        id: String,
    }
    let values = &form.entered.proceeding;
    let result: Result<Saved, Fail> = match &form.saved {
        Some((id, revision)) => staff.call("proceedings/save", json!({"id": id, "revision": revision, "values": values})).await,
        None => {
            if !staff.draft.once.spend(&form.once) {
                return start_page(&staff, &form.owner, &note(REPEATED)).await;
            }
            staff.call("proceedings/create", json!({"owner": form.owner, "values": values})).await
        }
    };
    let id = match result {
        Ok(saved) => saved.id,
        Err(fail) => {
            if form.saved.is_none() && !fail.unsure() {
                staff.draft.once.give_back(&form.once);
            }
            if fail.is("conflict") {
                let (old, _) = form.saved.take().unwrap_or_default();
                form.once = crate::router::draft::once(&staff)?;
                let said = format!(
                    "{}<p>Your values are still here. Save them as a new proceeding, or open the newer version. The newer version replaces what is on this page.</p>{}",
                    alert("Someone changed this proceeding after you opened it. Nothing was saved."),
                    button("/app/draft/proceeding", &[("id", &old)], "Open the newer version", "proceeding")
                );
                return Ok(proceeding_page(&staff, StatusCode::CONFLICT, &form, &[], None, &said, true));
            }
            let (status, words) = fail.explain(&staff.draft, None);
            return Ok(proceeding_page(&staff, status, &form, &[], None, &alert(&words), true));
        }
    };
    if action == "start" {
        let open = read_proceeding(&staff, &id).await?;
        let body =
            format!("<h1>Draft</h1>{}{}", note("The proceeding is saved."), new_document_section(&staff, &form.owner, &[open.proceeding], Some(&id)));
        return Ok(staff.respond(StatusCode::OK, &body));
    }
    start_page(&staff, &form.owner, &note("The proceeding is saved.")).await
}

// ── new document ─────────────────────────────────────────────────────────────

async fn new_document(State(s): State<AppState>, headers: HeaderMap, Form(pairs): Form<Vec<(String, String)>>) -> Page {
    let staff = Staff::open(&s, &headers, true).await?;
    staff.need_licence()?;
    let contract = &staff.draft.contract;
    let slug = pairs.iter().find(|(name, _)| name == "template").map(|(_, slug)| slug.clone()).unwrap_or_default();
    let document = staff.draft.release.offered().find(|d| d.template.slug == slug).ok_or_else(|| staff.bad())?;
    let template = &document.template;
    let controls = ["owner", "proceeding", "template", "revision", "once", "do", "focus"];
    let mut sent =
        form::read(pairs, contract, Some(template), &controls).filter(|sent| sent.entered.proceeding.is_empty()).ok_or_else(|| staff.bad())?;
    let control = |name: &str| sent.controls.get(name).map(String::as_str).unwrap_or_default();
    let owner = staff.owner(control("owner"))?;
    let action = control("do").to_owned();
    let mut focus = Some(control("focus").to_owned()).filter(|f| !f.is_empty());
    let open = read_proceeding(&staff, control("proceeding")).await?;
    if open.proceeding.owner != owner || open.proceeding.deleted_at.is_some() {
        return Err(staff.bad());
    }
    let same = control("revision") == open.proceeding.revision.to_string();
    let once = match control("once") {
        "" => once(&staff)?,
        token => token.to_owned(),
    };
    if let Some(step) = Step::parse(&action) {
        focus = sent.entered.step(&step, contract, Some(template)).ok_or_else(|| staff.bad())?.or(focus);
    } else if action == "continue" {
        sent.entered.kept = form::suggested(template);
    }
    sent.entered.proceeding = open.values;
    sent.entered.compact();
    let checked = form::check(contract, template, &sent.entered);
    let view = View {
        contract,
        template: Some(template),
        entered: &sent.entered,
        problems: &checked.problems,
        resolved: Some(&checked.resolved),
        focus: focus.as_deref(),
        read_only: false,
    };
    let revision = open.proceeding.revision.to_string();
    let respond = |status: StatusCode, said: &str, body: &str| {
        let form = form_words(document);
        // A company name can end with a period.
        let stop = if titled(&open.proceeding.title).ends_with('.') { "" } else { "." };
        let form = if form.is_empty() { stop.to_owned() } else { format!("{stop} {}.", html_escape(&form)) };
        let main = format!(
            "<h1>{}</h1><p>For {}{form}</p>{said}<form method=\"post\" action=\"/app/draft/new\" class=\"draft-form\" autocomplete=\"off\" novalidate data-guard data-unsaved>\
             {ENTER}{}{}{}{}{}{body}</form>{FORM_SCRIPT}",
            html_escape(&template.name),
            html_escape(titled(&open.proceeding.title)),
            hidden("owner", &owner),
            hidden("proceeding", &open.proceeding.id),
            hidden("template", &template.slug),
            hidden("revision", &revision),
            hidden("once", &once),
        );
        Ok(staff.respond(status, &main))
    };
    let fields = format!("{}{}", view.details(), view.paragraphs());
    let edit = |status: StatusCode| {
        let body = format!(
            "{fields}<p class=\"draft-buttons\"><button type=\"submit\" name=\"do\" value=\"review\">Review</button> <a href=\"{HOME}\">Cancel</a></p>\
             <p class=\"muted\">You can create a document that is not complete, and add the values later.</p>"
        );
        respond(status, &form::problem_summary(contract, Some(template), &checked.problems), &body)
    };
    let review = |status: StatusCode, said: &str| {
        let body = format!(
            "<h2>Review</h2>{}{}<div hidden>{fields}</div>\
             <p class=\"draft-buttons\"><button type=\"submit\" name=\"do\" value=\"create\">Create document</button> \
             <button type=\"submit\" class=\"draft-step\" name=\"do\" value=\"change\">Change</button></p>",
            view.missing(),
            view.review()
        );
        respond(status, said, &body)
    };
    match action.as_str() {
        "review" | "create" if !checked.problems.is_empty() => edit(StatusCode::UNPROCESSABLE_ENTITY),
        "review" => review(StatusCode::OK, ""),
        "create" if !same => review(StatusCode::CONFLICT, &alert("Someone changed the proceeding. Nothing was created. Check the values again.")),
        "create" => {
            if !staff.draft.once.spend(&once) {
                // The service decides if this person can open it. A document that is gone is not in the way of the list.
                if let Some(id) = staff.draft.once.made_by(&once)
                    && let Ok(page) = editor::show(&staff, &id).await
                {
                    return Ok(page);
                }
                return start_page(&staff, &owner, &note(REPEATED)).await;
            }
            #[derive(Deserialize)]
            struct Created {
                id: String,
            }
            let request = json!({
                "owner": owner, "proceeding": open.proceeding.id, "template": template.slug, "details": sent.entered.details, "kept": sent.entered.kept,
            });
            match staff.call::<Created>("documents/create", request).await {
                Ok(created) => {
                    staff.draft.once.made(&once, &created.id);
                    editor::show(&staff, &created.id).await
                }
                Err(fail) => {
                    if !fail.unsure() {
                        staff.draft.once.give_back(&once);
                    }
                    let (status, words) = fail.explain(&staff.draft, Some(document));
                    review(status, &alert(&words))
                }
            }
        }
        "continue" | "change" => edit(StatusCode::OK),
        _ if Step::parse(&action).is_some() => edit(StatusCode::OK),
        _ => Err(staff.bad()),
    }
}

// ── delete and recover ───────────────────────────────────────────────────────

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Document,
    Proceeding,
}

impl Kind {
    fn path(self) -> &'static str {
        if self == Self::Document { "documents" } else { "proceedings" }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Item {
    kind: Kind,
    id: String,
}

async fn delete(State(s): State<AppState>, headers: HeaderMap, Form(body): Form<Item>) -> Page {
    let staff = Staff::open(&s, &headers, true).await?;
    let (name, owner, kind) = match body.kind {
        Kind::Document => {
            let open = editor::read(&staff, &body.id).await?;
            (open.document.name(&staff.draft), open.document.owner, "document")
        }
        Kind::Proceeding => {
            let open = read_proceeding(&staff, &body.id).await?;
            (format!("Proceeding - {}", titled(&open.proceeding.title)), open.proceeding.owner, "proceeding")
        }
    };
    let token = confirm::mint_confirm("draft-delete", &staff.person, &body.id, &staff.session)
        .ok_or_else(|| staff.stop(StatusCode::SERVICE_UNAVAILABLE, "Linchpin cannot start this step. Try again."))?;
    let fields = format!("{}{}{}", hidden("kind", kind), hidden("id", &body.id), hidden("owner", &owner));
    let main = format!(
        "<h1>Delete</h1><p>Delete <strong>{}</strong>?</p><p>You can recover it for {RETENTION_DAYS} days. Then it is deleted permanently. A copy can stay in a backup of your firm.</p>{}",
        html_escape(&name),
        confirm::confirm_form("/app/draft/delete/confirm", &fields, &token, "Delete", HOME)
    );
    Ok(staff.respond(StatusCode::OK, &main))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    kind: Kind,
    id: String,
    owner: String,
    confirm: Option<String>,
}

async fn delete_confirm(State(s): State<AppState>, headers: HeaderMap, Form(body): Form<Change>) -> Page {
    let staff = Staff::open(&s, &headers, true).await?;
    let token = body.confirm.as_deref().unwrap_or_default();
    if !confirm::spend_confirm(token, "draft-delete", &staff.person, &body.id, &staff.session) {
        return Err(
            staff.stop(StatusCode::CONFLICT, "This confirmation expired or was already used. Nothing was changed by this request. Look at the list.")
        );
    }
    flag(&staff, &body, "delete", "The item is deleted. You can recover it in Deleted items.").await
}

async fn recover(State(s): State<AppState>, headers: HeaderMap, Form(body): Form<Change>) -> Page {
    let staff = Staff::open(&s, &headers, true).await?;
    flag(&staff, &body, "recover", "The item is recovered.").await
}

async fn flag(staff: &Staff, body: &Change, verb: &str, done: &str) -> Page {
    let owner = staff.owner(&body.owner)?;
    if !valid_id(&body.id) {
        return Err(staff.bad());
    }
    staff.call::<Value>(&format!("{}/{verb}", body.kind.path()), json!({"id": body.id})).await.map_err(|e| staff.fail(&e))?;
    start_page(staff, &owner, &note(done)).await
}
