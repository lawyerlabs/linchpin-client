//! Draft pages (ADR 0026): the list of documents by case, new documents and the editor.
//!
//! Every page is server-rendered. IDs and revisions are in form fields and never in an address, so a
//! page that needs one is the answer to a POST. The Draft service checks each request again; the
//! checks here only choose what to show.
//!
//! The pages say "case". The contract and the Draft service say "proceeding" for the same record.

mod case;
mod editor;
mod form;
pub(super) mod research;
mod templates;

use super::icons::counted_heading;
use super::plugin_pages::Client;
use super::ui::{Button, Column, Message, empty, table};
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
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::{get, post},
};
use linchpin_auth_client::Secret;
use linchpin_draft_contract::Document;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, sync::Arc, time::Duration};

pub(super) const HOME: &str = "/app/draft";
/// Forms with IDs only.
const SMALL: usize = 4096;
const RETENTION_DAYS: i64 = 30;

const NO_ACCESS: &str = "You cannot use Draft. Ask your administrator for access.";
const EXPIRED: &str = "The Draft licence of your firm is not active. You can open, download, delete and recover documents. You cannot create or change them. Contact your administrator.";
const UNSURE: &str = "Linchpin cannot confirm the result. Look at the list before you try again.";

pub fn routes() -> Router<AppState> {
    let small = || DefaultBodyLimit::max(SMALL);
    Router::new()
        .route(HOME, get(start).post(start_for).layer(small()))
        .route("/app/draft/new", post(new_document).layer(small()))
        .route("/app/draft/open", post(editor::open).layer(small()))
        .route("/app/draft/version", post(editor::version).layer(small()))
        .route("/app/draft/download", post(editor::download).layer(small()))
        .route("/app/draft/delete", post(delete).layer(small()))
        .route("/app/draft/delete/confirm", post(delete_confirm).layer(small()))
        .route("/app/draft/recover", post(recover).layer(small()))
        .route("/app/draft/page.js", get(editor::script))
        .route("/app/draft/list.js", get(editor::list_script))
        .route("/app/draft/editor/{*path}", get(editor::file))
        .route("/app/draft/templates", get(templates::list))
        .route("/app/draft/templates/new", get(templates::conversion::new))
        .route(
            "/app/draft/templates/conversion/upload",
            post(templates::conversion::upload).layer(DefaultBodyLimit::max(templates::MAX_CONFIRM_UPLOAD)),
        )
        .route("/app/draft/templates/conversion/read", post(templates::conversion::read).layer(DefaultBodyLimit::max(templates::MAX_CORRECTION)))
        .route(
            "/app/draft/templates/conversion/message",
            post(templates::conversion::message).layer(DefaultBodyLimit::max(templates::MAX_CORRECTION)),
        )
        .route("/app/draft/templates/conversion/accept", post(templates::conversion::accept).layer(small()))
        .route("/app/draft/templates/conversion/cancel", post(templates::conversion::cancel).layer(small()))
        .route("/app/draft/templates/import", post(templates::import).layer(DefaultBodyLimit::max(templates::MAX_IMPORT)))
        .route("/app/draft/templates/review", post(templates::review).layer(small()))
        .route("/app/draft/templates/publish", post(templates::publish).layer(small()))
        .route("/app/draft/templates/lifecycle", post(templates::lifecycle).layer(small()))
        .route("/app/draft/templates/lifecycle/confirm", post(templates::lifecycle_confirm).layer(small()))
        .route("/app/draft/templates/download", post(templates::download).layer(small()))
        .route("/app/draft/api/{call}", post(editor::api).layer(DefaultBodyLimit::max(MAX_DOCUMENT_REQUEST)))
}

/// Whether the menu shows Draft to this person.
pub(super) async fn shown_in_menu(s: &AppState, headers: &HeaderMap) -> bool {
    /// A slow Draft service must not hold the other pages.
    const WAIT: Duration = Duration::from_secs(2);
    let Some(draft) = s.draft.as_ref() else { return false };
    let Some(session) = session_cookie(headers) else { return false };
    let tag = session_tag(&session);
    if let Some(shown) = draft.menu.get(&tag) {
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
    draft.menu.set(&tag, shown);
    shown.unwrap_or(false)
}

// ── the Draft service ────────────────────────────────────────────────────────

/// Why a call to the Draft service gave no result.
#[derive(Debug)]
pub(super) enum Fail {
    NotSent,
    /// It was sent, and the answer is not known.
    Unsure,
    Unexpected,
    Refused {
        status: u16,
        code: String,
        reason: String,
        at: String,
        message: String,
        /// Boxed to keep the error small.
        screening: Box<Screening>,
    },
}

/// What the upload check found.
#[derive(Debug, Deserialize)]
pub(super) struct Screening {
    #[serde(default)]
    hits: Vec<serde_json::Value>,
    /// The value that a confirmation must carry. Empty when a hit stops the file.
    #[serde(default)]
    confirm: String,
}

/// The delegated token, and the Auth user ID.
pub(super) async fn delegate(draft: &Arc<DraftState>, session: String) -> Result<(String, String), AuthError> {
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
        #[serde(default)]
        message: String,
        #[serde(flatten)]
        screening: Screening,
    }
    let wire: Wire = serde_json::from_slice(&reply.body).map_err(|_| Fail::Unexpected)?;
    Err(Fail::Refused {
        status: reply.status,
        code: wire.error.code,
        reason: wire.error.reason,
        at: wire.error.at,
        message: wire.error.message,
        screening: Box::new(wire.error.screening),
    })
}

pub(super) async fn call<T: DeserializeOwned>(draft: &Arc<DraftState>, token: &str, path: &str, body: &Value) -> Result<T, Fail> {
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
            Self::Refused { status, code, reason, at, .. } => (*status, code.as_str(), reason.as_str(), at.as_str()),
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
                draft.menu.set(&tag, fail.is("not_authorized").then_some(false));
                let (status, words) = fail.explain(&draft, None);
                return Err(refuse(&shell, status, &words));
            }
        };
        draft.menu.set(&tag, Some(true));
        shell.draft = true;
        shell.tag = Some(tag);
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

    fn reach(&self) -> case::Reach<'_> {
        case::Reach { draft: &self.draft, token: &self.token, settings: self.settings.as_ref() }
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
}

fn alert(words: &str) -> String {
    Message::bad(&html_escape(words)).to_string()
}

fn note(words: &str) -> String {
    Message::good(&html_escape(words)).to_string()
}

fn hidden(name: &str, value: &str) -> String {
    format!("<input type=\"hidden\" name=\"{name}\" value=\"{}\">", html_escape(value))
}

/// A form with one button.
fn button(action: &str, fields: &[(&str, &str)], words: &str, about: &str) -> String {
    let fields: String = fields.iter().map(|(name, value)| hidden(name, value)).collect();
    let button = if words.starts_with("Delete") { Button::danger(words) } else { Button::soft(words) };
    format!("<form method=\"post\" action=\"{action}\">{fields}{}</form>", button.submit().named(&format!("{words}: {about}")))
}

/// The title of an item in a list. It opens the item.
fn opens(action: &str, id: &str, title: &str, about: &str) -> String {
    let open = Button::link(title).submit().named(&format!("Open: {about}"));
    format!("<form method=\"post\" action=\"{action}\">{}{open}</form>", hidden("id", id))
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
    /// The name of a firm template.
    #[serde(default)]
    template_name: Option<String>,
    versions: Vec<u64>,
    saved: Vec<Option<String>>,
    incomplete: bool,
    /// How many required values are missing. The service does not know it for a document from before the count.
    missing: Option<usize>,
    /// The case of the document. `None` also when that case is deleted.
    linked_proceeding: Option<Link>,
    deleted_at: Option<String>,
    title: String,
    court_file_number: String,
}

/// The case of a document, and the revision that the document got its values from.
#[derive(Deserialize, Clone)]
struct Link {
    id: String,
    revision: u64,
}

/// A saved case in a list.
#[derive(Deserialize, Clone)]
struct Proceeding {
    id: String,
    owner: String,
    updated: String,
    revision: u64,
    proceeding_type: Option<String>,
    deleted_at: Option<String>,
    title: String,
    court_file_number: String,
}

impl Draft {
    fn document<'a>(&self, draft: &'a DraftState) -> Option<&'a Document> {
        draft.release.document(&self.template, self.template_version)
    }

    fn kind(&self, draft: &DraftState) -> String {
        let released = self.document(draft).map(|d| &d.template.name);
        released.or(self.template_name.as_ref()).map_or_else(|| "Document".to_owned(), String::clone)
    }

    fn name(&self, draft: &DraftState) -> String {
        format!("{} - {}", self.kind(draft), titled(&self.title))
    }

    /// This says nothing about the text: a person must still read the document.
    fn state(&self) -> String {
        match (self.missing, self.incomplete) {
            (Some(0), _) | (None, false) => "Fields filled in".to_owned(),
            (Some(missing), _) => format!("{missing} to finish"),
            (None, true) => "Values missing".to_owned(),
        }
    }
}

fn titled(title: &str) -> &str {
    if title.is_empty() { "No parties yet" } else { title }
}

// ── start page ───────────────────────────────────────────────────────────────

async fn start(State(s): State<AppState>, headers: HeaderMap) -> Page {
    let staff = Staff::open(&s, &headers, false).await?;
    let owner = staff.person.clone();
    start_page(&staff, &owner, GroupBy::Case, "").await
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum GroupBy {
    #[default]
    Case,
    Nothing,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ForOwner {
    owner: String,
    #[serde(default)]
    group: GroupBy,
}

async fn start_for(State(s): State<AppState>, headers: HeaderMap, Form(body): Form<ForOwner>) -> Page {
    let staff = Staff::open(&s, &headers, true).await?;
    let owner = staff.owner(&body.owner)?;
    start_page(&staff, &owner, body.group, "").await
}

/// Documents in one part of the list.
struct Part<'a> {
    case: Option<&'a Proceeding>,
    documents: Vec<&'a Draft>,
}

/// `said` is HTML that comes first, such as the result of the last step.
async fn start_page(staff: &Staff, owner: &str, by: GroupBy, said: &str) -> Page {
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
    let (documents, cases, firm) = tokio::join!(
        staff.call::<Documents>("documents/list", body.clone()),
        staff.call::<Proceedings>("proceedings/list", body.clone()),
        templates::listing(&staff.draft, &staff.token, &staff.person)
    );
    let mut documents = documents.map_err(|e| staff.fail(&e))?;
    let mut cases = cases.map_err(|e| staff.fail(&e))?;
    documents.documents.sort_by(|a, b| b.updated.cmp(&a.updated));
    cases.proceedings.sort_by(|a, b| b.updated.cmp(&a.updated));
    let (old_documents, documents_now): (Vec<_>, Vec<_>) = documents.documents.into_iter().partition(|d| d.deleted_at.is_some());
    let (old_cases, cases_now): (Vec<_>, Vec<_>) = cases.proceedings.into_iter().partition(|p| p.deleted_at.is_some());

    let count = documents_now.len();
    let new = if staff.active {
        let new = Button::main("New document").submit();
        format!("<form method=\"post\" action=\"/app/draft/new\" class=\"list-new\">{}{new}</form></div>", hidden("owner", owner))
    } else {
        "</div>".to_owned()
    };
    let mut main = counted_heading("Documents", &count.to_string(), &format!("Number of documents: {count}.")).replace("</div>", &new);
    // Only a publisher works with the list of templates. Others choose one on the New document page.
    if firm.is_ok_and(|firm| firm.publisher) {
        main += "<p><a href=\"/app/draft/templates\">Firm templates</a></p>";
    }
    main += said;
    if !staff.active {
        main += &alert(EXPIRED);
    }
    if documents.unavailable + cases.unavailable > 0 {
        main += &alert("Some items cannot be read now, so this list is not complete. Try again later.");
    }
    if documents.damaged + cases.damaged > 0 {
        main += &alert("The data of some items is damaged, so this list is not complete. Contact your administrator.");
    }
    if count + cases_now.len() > 0 || !staff.owners.is_empty() {
        main += &filter(staff, owner, by);
    }

    if count + cases_now.len() == 0 {
        main += &empty("There are no documents.");
    } else if by == GroupBy::Nothing {
        let all: Vec<&Draft> = documents_now.iter().collect();
        main += if all.is_empty() { empty("There are no documents.") } else { document_table(staff, "list-h", &all, None) }.as_str();
    } else {
        main += &format!("<ul class=\"setup-steps draft-list-groups\">{}</ul>", groups(staff, owner, &documents_now, &cases_now));
    }
    main += "<p id=\"draft-none\" class=\"empty\" role=\"status\" hidden>Nothing matches.</p>";
    main += &deleted(staff, owner, &old_documents, &old_cases);
    Ok(staff.respond(StatusCode::OK, &format!("{main}<script type=\"module\" src=\"/app/draft/list.js\"></script>")))
}

/// The search works in the page, because an address must not have client text.
fn filter(staff: &Staff, owner: &str, by: GroupBy) -> String {
    let option = |value: &str, words: &str, on: bool| {
        format!("<option value=\"{}\"{}>{}</option>", html_escape(value), if on { " selected" } else { "" }, html_escape(words))
    };
    let owners = if staff.owners.is_empty() {
        hidden("owner", owner)
    } else {
        let options: String = std::iter::once(option(&staff.person, "Your documents", staff.person == owner))
            .chain(staff.owners.iter().map(|o| option(&o.user_id, &o.display_name, o.user_id == owner)))
            .collect();
        format!("<p><label for=\"draft-owner\">Whose documents</label><select data-combobox id=\"draft-owner\" name=\"owner\">{options}</select></p>")
    };
    let groups = option("case", "Case", by == GroupBy::Case) + &option("nothing", "Nothing", by == GroupBy::Nothing);
    format!(
        "<form id=\"draft-filter\" method=\"post\" action=\"{HOME}\" class=\"list-filter\">\
         <p class=\"list-find\" hidden><label for=\"draft-find\">Find a document or a case</label><input type=\"search\" id=\"draft-find\" autocomplete=\"off\"></p>\
         {owners}<p><label for=\"draft-group\">Group by</label><select id=\"draft-group\" name=\"group\">{groups}</select></p><p>{}</p></form>",
        Button::soft("Show").submit()
    )
}

/// One group for each case, the latest change first, and then the documents without a case.
fn groups(staff: &Staff, owner: &str, documents: &[Draft], cases: &[Proceeding]) -> String {
    let mut parts: BTreeMap<&str, Part> = cases.iter().map(|case| (case.id.as_str(), Part { case: Some(case), documents: vec![] })).collect();
    let mut alone = Part { case: None, documents: vec![] };
    for document in documents {
        let of_case = document.linked_proceeding.as_ref().and_then(|link| parts.get_mut(link.id.as_str()));
        of_case.unwrap_or(&mut alone).documents.push(document);
    }
    let latest = |part: &Part| {
        let case = part.case.map(|case| case.updated.clone()).unwrap_or_default();
        part.documents.first().map_or(case.clone(), |document| document.updated.clone().max(case))
    };
    let mut parts: Vec<Part> = parts.into_values().collect();
    parts.sort_by_key(|part| std::cmp::Reverse(latest(part)));
    let first = parts.len();
    if !alone.documents.is_empty() {
        parts.push(alone);
    }
    let one = |(at, part): (usize, &Part)| {
        let heading = format!("draft-group-{at}");
        let title = match part.case {
            Some(case) => {
                format!("<span id=\"{heading}\">{}</span><small>{}</small>", html_escape(titled(&case.title)), html_escape(&case.court_file_number))
            }
            None => format!("<span id=\"{heading}\">No case yet</span>"),
        };
        let count = part.documents.len();
        let mut body = if count == 0 {
            "<p class=\"muted\">There are no documents in this case.</p>".to_owned()
        } else {
            document_table(staff, &heading, &part.documents, part.case)
        };
        if let Some(case) = part.case {
            let name = titled(&case.title);
            let new = if staff.active {
                button("/app/draft/new", &[("owner", owner), ("proceeding", &case.id)], "New document", name)
            } else {
                String::new()
            };
            body += &format!(
                "<div class=\"draft-buttons\">{new}{}</div>",
                button("/app/draft/delete", &[("kind", "proceeding"), ("id", &case.id)], "Delete case", name)
            );
        }
        let words = if count == 1 { "1 document".to_owned() } else { format!("{count} documents") };
        // The case with the latest work, and the documents that still need one.
        form::step(&format!("group-{at}"), &title, &form::fact(&words), &body, at == 0 || at == first)
    };
    parts.iter().enumerate().map(one).collect()
}

/// `case` is the case of the group. A document with other parties shows them.
fn document_table(staff: &Staff, label: &str, documents: &[&Draft], case: Option<&Proceeding>) -> String {
    let rows = documents.iter().map(|d| {
        let name = d.name(&staff.draft);
        let below = if case.is_some_and(|case| case.title == d.title) || d.title.is_empty() {
            String::new()
        } else {
            facts(&[&d.title, &d.court_file_number])
        };
        vec![
            format!("{}{below}", opens("/app/draft/open", &d.id, &d.kind(&staff.draft), &name)),
            when(&d.updated),
            form::fact(&d.state()),
            button("/app/draft/delete", &[("kind", "document"), ("id", &d.id)], "Delete", &name),
        ]
    });
    table(label, &[Column::Name("Document"), Column::Detail("Last change"), Column::State("State"), Column::Actions("Actions")], rows)
}

fn deleted(staff: &Staff, owner: &str, documents: &[Draft], cases: &[Proceeding]) -> String {
    if documents.is_empty() && cases.is_empty() {
        return String::new();
    }
    let row = |title: &str, kind: &str, words: &str, id: &str, deleted: Option<&String>| {
        let deleted = deleted.map(String::as_str).unwrap_or_default();
        let last = chrono::DateTime::parse_from_rfc3339(deleted)
            .map_or_else(|_| "Unknown".to_owned(), |t| super::time_html((t + chrono::Duration::days(RETENTION_DAYS)).timestamp()));
        vec![
            html_escape(titled(title)),
            html_escape(words),
            last,
            button("/app/draft/recover", &[("kind", kind), ("id", id), ("owner", owner)], "Recover", titled(title)),
        ]
    };
    let rows = documents
        .iter()
        .map(|d| row(&d.title, "document", &d.kind(&staff.draft), &d.id, d.deleted_at.as_ref()))
        .chain(cases.iter().map(|p| row(&p.title, "proceeding", "Case", &p.id, p.deleted_at.as_ref())));
    format!(
        "<details><summary id=\"h-draft-deleted\">Deleted items</summary><p>You can recover an item for {RETENTION_DAYS} days. Then it is deleted permanently.</p>{}</details>",
        table(
            "h-draft-deleted",
            &[Column::Name("Title"), Column::Fact("Item"), Column::Detail("Deleted permanently after"), Column::Actions("Actions")],
            rows
        )
    )
}

/// Facts below a title. A column for each would push the buttons out of a small window.
fn facts(facts: &[&str]) -> String {
    facts.iter().filter(|fact| !fact.is_empty()).map(|fact| format!("<div>{}</div>", html_escape(fact))).collect()
}

/// The official form and its version date, or the rule and its date.
fn form_words(document: &Document) -> String {
    let form = &document.template.form;
    match (&form.number, &form.version_date) {
        (Some(number), Some(date)) => format!("Form {number}, version of {date}"),
        (Some(number), None) => format!("Form {number}"),
        (None, Some(date)) => format!("No form number. Rules of {date}"),
        (None, None) => "No form number".to_owned(),
    }
}

const REPEATED: &str = "This was already saved. Find it in the list.";

// ── new document ─────────────────────────────────────────────────────────────

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewDocument {
    owner: String,
    /// The case that a person started from.
    proceeding: Option<String>,
    /// Without one, the page shows the documents to choose from.
    template: Option<String>,
    once: Option<String>,
}

async fn new_document(State(s): State<AppState>, headers: HeaderMap, Form(body): Form<NewDocument>) -> Page {
    let staff = Staff::open(&s, &headers, true).await?;
    staff.need_licence()?;
    let owner = staff.owner(&body.owner)?;
    let case = match &body.proceeding {
        Some(id) => {
            let case = read_case(&staff, id).await?.proceeding;
            if case.owner != owner || case.deleted_at.is_some() {
                return Err(staff.bad());
            }
            Some(case)
        }
        None => None,
    };
    let Some(slug) = body.template else { return choose(&staff, &owner, case.as_ref(), None, StatusCode::OK, "").await };
    let fits = |d: &&Document| d.template.slug == slug && case.as_ref().is_none_or(|case| case::fits(case, d));
    // A firm template has no case. The service checks that it is published.
    let document = if slug.starts_with(templates::PREFIX) && case.is_none() {
        None
    } else {
        Some(staff.draft.release.offered().find(fits).ok_or_else(|| staff.bad())?)
    };
    let token = body.once.filter(|token| valid_id(token)).ok_or_else(|| staff.bad())?;
    // Each choice of the page is a different document. A person can go back and make a second choice.
    let of_choice: String = Sha256::digest(format!("{token} {slug}"))[..16].iter().map(|b| format!("{b:02x}")).collect();
    let once = &staff.draft.once;
    if !once.spend(&of_choice) {
        // The service decides if this person can open it. A document that is gone is not in the way of the list.
        if let Some(id) = once.made_by(&of_choice)
            && let Ok(page) = editor::show(&staff, &id).await
        {
            return Ok(page);
        }
        return start_page(&staff, &owner, GroupBy::Case, &note(REPEATED)).await;
    }
    #[derive(Deserialize)]
    struct Created {
        id: String,
    }
    let request = json!({
        "owner": owner, "proceeding": case.as_ref().map(|case| &case.id), "template": slug, "details": {}, "kept": document.map(|d| form::suggested(&d.template)).unwrap_or_default(),
    });
    match staff.call::<Created>("documents/create", request).await {
        Ok(created) => {
            once.made(&of_choice, &created.id);
            editor::show(&staff, &created.id).await
        }
        Err(fail) => {
            if !fail.unsure() {
                once.give_back(&of_choice);
            }
            let (status, words) = fail.explain(&staff.draft, document);
            choose(&staff, &owner, case.as_ref(), Some(&token), status, &alert(&words)).await
        }
    }
}

/// The documents that a person can start. One click makes the document and opens it.
async fn choose(staff: &Staff, owner: &str, case: Option<&Proceeding>, once: Option<&str>, status: StatusCode, said: &str) -> Page {
    let once = match once {
        Some(token) => token.to_owned(),
        None => staff.draft.once.issue().ok_or_else(|| staff.stop(StatusCode::SERVICE_UNAVAILABLE, "Linchpin cannot start this step. Try again."))?,
    };
    let list = |title: &str, starts: bool| {
        let rows: String = staff
            .draft
            .release
            .offered()
            .filter(|d| d.template.shared.fixed.contains_key("proceeding_type") == starts && case.is_none_or(|case| case::fits(case, d)))
            .map(|d| {
                let open = Button::link(&d.template.name).sends("template", &d.template.slug);
                format!("<li>{open}<span class=\"status\">{}</span></li>", html_escape(&form_words(d)))
            })
            .collect();
        if rows.is_empty() { rows } else { format!("<h2>{title}</h2><ul class=\"settings-list draft-kinds\">{rows}</ul>") }
    };
    let about = match case {
        Some(case) => format!("For <strong>{}</strong>. Choose a document. It opens at once.", html_escape(titled(&case.title))),
        None => "Choose a document. It opens at once. You can add the case now or later.".to_owned(),
    };
    let firm = if case.is_none() { templates::choices(staff).await } else { String::new() };
    let main = format!(
        "<h1>New document</h1><p class=\"muted\">{about}</p>{said}<form method=\"post\" action=\"/app/draft/new\">{}{}{}{}{}{firm}</form>\
         <p><a href=\"{HOME}\">Back to Documents</a></p>",
        hidden("owner", owner),
        case.map(|case| hidden("proceeding", &case.id)).unwrap_or_default(),
        hidden("once", &once),
        list("Start or answer a case", true),
        list("In a case", false)
    );
    Ok(staff.respond(status, &main))
}

async fn read_case(staff: &Staff, id: &str) -> Result<case::OpenCase, Stop> {
    if !valid_id(id) {
        return Err(staff.bad());
    }
    staff.call("proceedings/read", json!({"id": id})).await.map_err(|e| staff.fail(&e))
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
    let (name, owner, kind, more) = match body.kind {
        Kind::Document => {
            let open = editor::read(&staff, &body.id).await?;
            (open.document.name(&staff.draft), open.document.owner, "document", "")
        }
        Kind::Proceeding => {
            let case = read_case(&staff, &body.id).await?.proceeding;
            let more = "<p>The documents of the case stay, and they keep their values. The list then shows them without a case.</p>";
            (format!("Case - {}", titled(&case.title)), case.owner, "proceeding", more)
        }
    };
    let token = confirm::mint_confirm("draft-delete", &staff.person, &body.id, &staff.session)
        .ok_or_else(|| staff.stop(StatusCode::SERVICE_UNAVAILABLE, "Linchpin cannot start this step. Try again."))?;
    let fields = format!("{}{}{}", hidden("kind", kind), hidden("id", &body.id), hidden("owner", &owner));
    let main = format!(
        "<h1>Delete</h1><p>Delete <strong>{}</strong>?</p><p>You can recover it for {RETENTION_DAYS} days. Then it is deleted permanently. A copy can stay in a backup of your firm.</p>{more}{}",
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
    start_page(staff, &owner, GroupBy::Case, &note(done)).await
}

/// The groups of a case for the catalogue, with synthetic values.
#[cfg(any(test, feature = "catalog"))]
pub(super) fn example() -> String {
    form::example()
}
