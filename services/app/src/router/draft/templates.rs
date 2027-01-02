//! Firm templates: the list, the import, the review before publishing, and the fields of a document
//! that staff made from one. A firm template has its own fields only, and no case.

pub(super) mod conversion;

use super::super::ui::{Button, Column, Message, empty, table};
use super::super::{AppState, api_error, html_escape};
use super::editor::{self, OpenDocument};
use super::form::{self, Entered, Step, View};
use super::{Fail, HOME, Page, Staff, alert, call, hidden, note, when};
use crate::draft::DraftState;
use axum::{
    Form,
    body::{Body, Bytes},
    extract::{Multipart, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use linchpin_draft_contract::firm::fill_text;
use linchpin_draft_contract::{Field, Group, Problem, Values};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Arc};

/// The template of a document that staff made from a firm template is this and the ID.
pub(super) const PREFIX: &str = "firm-";
const LIST: &str = "/app/draft/templates";
/// The Word file, the manifest and the signature of one package.
pub(super) const MAX_IMPORT: usize = 11 * 1024 * 1024;
/// A file of up to 10 MiB carried as base64 in a hidden field, with room for the rest of the form.
pub(super) const MAX_CONFIRM_UPLOAD: usize = (10_usize * 1024 * 1024).div_ceil(3) * 4 + 64 * 1024;
/// A correction of 1000 characters, each up to 12 bytes in a form, with room for the other fields.
pub(super) const MAX_CORRECTION: usize = 16 * 1024;
/// The files of a package, as the fields of the import form and of the import request.
const FILES: [(&str, &str, &str); 3] = [
    ("docx", "Word file (template.docx)", ".docx"),
    ("manifest", "Field list (template.json)", ".json"),
    ("signature", "Signature (signature.json)", ".json"),
];

#[derive(Deserialize)]
pub(super) struct Listed {
    pub id: String,
    pub name: String,
    imported_at: String,
    pub published_at: Option<String>,
    version: Option<u32>,
    withdrawn_at: Option<String>,
    #[serde(default)]
    can_replace: bool,
}

/// What a person can see of the templates of the firm.
#[derive(Deserialize)]
pub(super) struct Listing {
    pub templates: Vec<Listed>,
    damaged: usize,
    unavailable: usize,
    /// The person imports and publishes.
    pub publisher: bool,
}

#[derive(Deserialize)]
struct Piece {
    text: String,
    field: Option<String>,
}

#[derive(Deserialize)]
struct Section {
    part: String,
    paragraphs: Vec<Vec<Piece>>,
}

#[derive(Deserialize)]
struct Opened {
    name: String,
    published_at: Option<String>,
    version: Option<u32>,
    withdrawn_at: Option<String>,
    groups: Vec<Group>,
    sections: Vec<Section>,
    docx: String,
}

/// The immutable template of a document, returned with its authorized read.
#[derive(Deserialize)]
pub(super) struct DocumentTemplate {
    id: String,
    groups: Vec<Group>,
}

pub(super) async fn listing(draft: &Arc<DraftState>, token: &str, person: &str) -> Result<Listing, Fail> {
    call(draft, token, "templates/list", &json!({"caller": person})).await
}

async fn opened(draft: &Arc<DraftState>, token: &str, person: &str, id: &str) -> Result<Opened, Fail> {
    call(draft, token, "templates/read", &json!({"caller": person, "id": id})).await
}

/// The published templates, as choices on the New document page. The buttons are in its form.
pub(super) async fn choices(staff: &Staff) -> String {
    let listing = match listing(&staff.draft, &staff.token, &staff.person).await {
        Ok(listing) => listing,
        Err(_) => return format!("<h2>Firm templates</h2>{}", alert("The firm templates cannot be read now. Try again later.")),
    };
    let rows: String = listing
        .templates
        .iter()
        .filter(|t| t.published_at.is_some() && t.withdrawn_at.is_none())
        .map(|t| {
            let name = t.version.map_or_else(|| t.name.clone(), |version| format!("{} — version {version}", t.name));
            format!("<li>{}</li>", Button::link(&name).sends("template", &format!("{PREFIX}{}", t.id)))
        })
        .collect();
    if rows.is_empty() { rows } else { format!("<h2>Firm templates</h2><ul class=\"settings-list draft-kinds\">{rows}</ul>") }
}

// ── pages ────────────────────────────────────────────────────────────────────

pub(super) async fn list(State(s): State<AppState>, headers: HeaderMap) -> Page {
    let staff = Staff::open(&s, &headers, false).await?;
    list_page(&staff, StatusCode::OK, "").await
}

/// `said` is HTML that comes first, such as the result of the last step.
async fn list_page(staff: &Staff, status: StatusCode, said: &str) -> Page {
    let listing = listing(&staff.draft, &staff.token, &staff.person).await.map_err(|e| staff.fail(&e))?;
    let mut main = format!("<h1 id=\"list-h\">Firm templates</h1>{said}");
    if listing.damaged + listing.unavailable > 0 {
        main += &alert("Some templates cannot be read, so this list is not complete. Contact your administrator.");
    }
    let publisher = listing.publisher;
    let rows: Vec<Vec<String>> = listing
        .templates
        .iter()
        .map(|t| {
            let state = if t.withdrawn_at.is_some() {
                "Withdrawn"
            } else if t.published_at.is_some() {
                "Published"
            } else {
                "Waiting for review"
            };
            let read = if t.published_at.is_some() { "Read" } else { "Review" };
            let version = t.version.map_or_else(String::new, |v| format!(", version {v}"));
            let open = Button::soft(read).submit().named(&format!("{read}: {}{version}", t.name));
            vec![
                html_escape(&t.name),
                t.version.map_or_else(|| "—".to_owned(), |version| version.to_string()),
                when(&t.imported_at),
                form::fact(state),
                format!("<form method=\"post\" action=\"{LIST}/review\">{}{open}</form>", hidden("id", &t.id)),
            ]
        })
        .collect();
    main += &if rows.is_empty() {
        empty("There are no firm templates.")
    } else {
        table(
            "list-h",
            &[Column::Name("Template"), Column::Detail("Version"), Column::Detail("Imported"), Column::State("State"), Column::Actions("Actions")],
            rows,
        )
    };
    if publisher && staff.active {
        main += "<p><a href=\"/app/draft/templates/new\">New template</a></p>";
    }
    main += &format!("<p><a href=\"{HOME}\">Back to Documents</a></p>");
    Ok(staff.respond(status, &main))
}

pub(super) async fn import(State(s): State<AppState>, headers: HeaderMap, mut body: Multipart) -> Page {
    let staff = Staff::open(&s, &headers, true).await?;
    staff.need_licence()?;
    let unread = || staff.stop(StatusCode::BAD_REQUEST, "Draft could not read the files, or they are too large. Nothing was imported.");
    let mut files = BTreeMap::new();
    while let Some(field) = body.next_field().await.map_err(|_| unread())? {
        let name = field.name().and_then(|name| FILES.iter().find(|(known, ..)| *known == name)).map(|(known, ..)| *known);
        let name = name.ok_or_else(|| staff.bad())?;
        let bytes = field.bytes().await.map_err(|_| unread())?;
        if bytes.is_empty() || files.insert(name, STANDARD.encode(bytes)).is_some() {
            return Err(staff.bad());
        }
    }
    if files.len() != FILES.len() {
        return Err(staff.bad());
    }
    let request = json!({"caller": staff.person, "manifest": files["manifest"], "signature": files["signature"], "docx": files["docx"]});
    #[derive(Deserialize)]
    struct Imported {
        id: String,
    }
    match staff.call::<Imported>("templates/import", request).await {
        Ok(imported) => review_page(&staff, &imported.id, &note("The template is imported. Read it, then publish it.")).await,
        Err(fail) => {
            let (status, words) = import_words(&staff.draft, &fail);
            list_page(&staff, status, &alert(&words)).await
        }
    }
}

fn import_words(draft: &DraftState, fail: &Fail) -> (StatusCode, String) {
    let (status, words) = fail.explain(draft, None);
    let Fail::Refused { code, reason, .. } = fail else { return (status, words) };
    if code != "refused" {
        return (status, words);
    }
    let words = match reason.as_str() {
        "no_trusted_key" => "This installation has no key for firm templates, so it cannot import one. Contact your administrator.",
        "unknown_key" | "signature" => "The signature of this package is not from a trusted key. Nothing was imported.",
        "digest" => "The Word file is not the one that was signed. Choose the three files of one package.",
        "too_many_templates" => "The firm has the maximum number of templates. Nothing was imported.",
        _ => return (status, format!("Draft did not accept this package. Nothing was imported. Reason: {}.", reason.replace('_', " "))),
    };
    (status, words.to_owned())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Which {
    id: String,
}

pub(super) async fn review(State(s): State<AppState>, headers: HeaderMap, Form(body): Form<Which>) -> Page {
    let staff = Staff::open(&s, &headers, true).await?;
    review_page(&staff, &body.id, "").await
}

async fn opened_for(staff: &Staff, id: &str) -> Result<Opened, super::Stop> {
    if !super::valid_id(id) {
        return Err(staff.bad());
    }
    opened(&staff.draft, &staff.token, &staff.person, id).await.map_err(|e| staff.fail(&e))
}

/// All the text of the template, with each field marked.
async fn review_page(staff: &Staff, id: &str, said: &str) -> Page {
    let open = opened_for(staff, id).await?;
    let fields: BTreeMap<&str, &str> = open.groups.iter().flat_map(|g| &g.fields).map(|f| (f.key.as_str(), f.label.as_str())).collect();
    let piece = |piece: &Piece| {
        let text = html_escape(&piece.text).replace('\n', "<br>");
        match &piece.field {
            Some(key) => format!("<mark>[{}] {text}</mark>", html_escape(fields.get(key.as_str()).copied().unwrap_or(key))),
            None => text,
        }
    };
    let sections: String = open
        .sections
        .iter()
        .map(|section| {
            let title = match section.part.as_str() {
                "header" => "Header",
                "footer" => "Footer",
                "footnotes" => "Footnotes",
                "endnotes" => "Endnotes",
                _ => "Text",
            };
            let paragraphs: String =
                section.paragraphs.iter().map(|p| format!("<p class=\"document-text\">{}</p>", p.iter().map(piece).collect::<String>())).collect();
            format!("<h2>{title}</h2><div class=\"card\">{paragraphs}</div>")
        })
        .collect();
    let groups: String = open
        .groups
        .iter()
        .map(|group| {
            let rows: String =
                group.fields.iter().map(|f| format!("<li>{}{}</li>", html_escape(&f.label), if f.required { " (required)" } else { "" })).collect();
            format!("<h3>{}</h3><ul>{rows}</ul>", html_escape(&group.label))
        })
        .collect();
    let listing = listing(&staff.draft, &staff.token, &staff.person).await.map_err(|fail| staff.fail(&fail))?;
    let publish = match (&open.published_at, &open.withdrawn_at) {
        (Some(_), Some(_)) => format!(
            "<p>Version {} is withdrawn. Staff can still use documents already made from it.</p>",
            open.version.map_or_else(|| "unknown".to_owned(), |v| v.to_string())
        ),
        (Some(at), None) => format!(
            "<p>Version {} was published {}. All Draft staff can use it.</p>",
            open.version.map_or_else(|| "unknown".to_owned(), |v| v.to_string()),
            when(at)
        ),
        (None, _) if staff.active && listing.publisher => {
            let options: String = listing
                .templates
                .iter()
                .filter(|t| t.can_replace && t.id != id)
                .map(|t| {
                    format!(
                        "<option value=\"{}\">{} — version {}</option>",
                        html_escape(&t.id),
                        html_escape(&t.name),
                        t.version.map_or_else(|| "unknown".to_owned(), |v| v.to_string())
                    )
                })
                .collect();
            format!(
                "<form method=\"post\" action=\"{LIST}/publish\">{}<p><label for=\"replace-template\">Publish as</label><select id=\"replace-template\" name=\"replaces\"><option value=\"\">A new template</option>{options}</select></p><p>After you publish it, all Draft staff can use it.</p><p>{}</p></form>",
                hidden("id", id),
                Button::main("Publish").submit()
            )
        }
        (None, _) if !listing.publisher => String::new(),
        (None, _) => alert(super::EXPIRED),
    };
    let lifecycle = if staff.active && listing.publisher {
        let action = if open.published_at.is_some() && open.withdrawn_at.is_none() { "withdraw" } else { "delete" };
        let label = if action == "withdraw" { "Withdraw" } else { "Delete" };
        format!(
            "<form method=\"post\" action=\"{LIST}/lifecycle\">{}{}<p>{}</p></form>",
            hidden("id", id),
            hidden("action", action),
            Button::soft(label).submit()
        )
    } else {
        String::new()
    };
    let download =
        format!("<form method=\"post\" action=\"{LIST}/download\">{}<p>{}</p></form>", hidden("id", id), Button::soft("Download Word").submit());
    let main = format!(
        "<h1>{}</h1>{said}<p>Read the text. Fields are marked. This view does not show numbering, pictures or layout. Download the Word file to check them.</p>\
         {download}{sections}<h2>Fields</h2>{groups}{publish}{lifecycle}<p><a href=\"{LIST}\">Back to Firm templates</a></p>",
        html_escape(&open.name)
    );
    Ok(staff.respond(StatusCode::OK, &main))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Publish {
    id: String,
    replaces: Option<String>,
}

pub(super) async fn publish(State(s): State<AppState>, headers: HeaderMap, Form(body): Form<Publish>) -> Page {
    let staff = Staff::open(&s, &headers, true).await?;
    staff.need_licence()?;
    if !super::valid_id(&body.id) {
        return Err(staff.bad());
    }
    let replaces = body.replaces.as_deref().filter(|id| !id.is_empty());
    if replaces.is_some_and(|id| !super::valid_id(id)) {
        return Err(staff.bad());
    }
    let mut request = json!({"caller": staff.person, "id": &body.id});
    if let Some(replaces) = replaces {
        request["replaces"] = json!(replaces);
    }
    match staff.call::<Value>("templates/publish", request).await {
        Ok(_) => list_page(&staff, StatusCode::OK, &note("The template is published.")).await,
        Err(fail) if fail.is("conflict") => {
            let mut page = review_page(
                &staff,
                &body.id,
                &alert("The template or selected previous version changed. Review the current choices before publishing."),
            )
            .await?;
            *page.status_mut() = StatusCode::CONFLICT;
            Ok(page)
        }
        Err(fail) => Err(staff.fail(&fail)),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Lifecycle {
    id: String,
    action: String,
    confirm: Option<String>,
}

pub(super) async fn lifecycle(State(s): State<AppState>, headers: HeaderMap, Form(body): Form<Lifecycle>) -> Page {
    let staff = Staff::open(&s, &headers, true).await?;
    staff.need_licence()?;
    if !matches!(body.action.as_str(), "withdraw" | "delete") || body.confirm.is_some() {
        return Err(staff.bad());
    }
    let list = listing(&staff.draft, &staff.token, &staff.person).await.map_err(|e| staff.fail(&e))?;
    if !list.publisher {
        return Err(staff.stop(StatusCode::FORBIDDEN, "Only a person who publishes templates can do this."));
    }
    let open = opened_for(&staff, &body.id).await?;
    let (label, explanation) = if body.action == "withdraw" {
        ("Withdraw", "Staff cannot start new documents from this version. Existing documents keep it.")
    } else {
        ("Delete", "This removes the template from the list. Existing documents keep their recorded version.")
    };
    let subject = format!("draft-template-{}", body.action);
    let token = super::confirm::mint_confirm(&subject, &staff.person, &body.id, &staff.session)
        .ok_or_else(|| staff.stop(StatusCode::SERVICE_UNAVAILABLE, "Linchpin cannot start this step. Try again."))?;
    let fields = format!("{}{}", hidden("id", &body.id), hidden("action", &body.action));
    let main = format!(
        "<h1>{label} template</h1><p>{label} <strong>{}</strong>?</p><p>{explanation}</p>{}",
        html_escape(&open.name),
        super::confirm::confirm_form("/app/draft/templates/lifecycle/confirm", &fields, &token, label, LIST)
    );
    Ok(staff.respond(StatusCode::OK, &main))
}

pub(super) async fn lifecycle_confirm(State(s): State<AppState>, headers: HeaderMap, Form(body): Form<Lifecycle>) -> Page {
    let staff = Staff::open(&s, &headers, true).await?;
    staff.need_licence()?;
    if !super::valid_id(&body.id) || !matches!(body.action.as_str(), "withdraw" | "delete") {
        return Err(staff.bad());
    }
    let subject = format!("draft-template-{}", body.action);
    if !super::confirm::spend_confirm(body.confirm.as_deref().unwrap_or_default(), &subject, &staff.person, &body.id, &staff.session) {
        return Err(staff.stop(StatusCode::CONFLICT, "This confirmation expired or was already used. Nothing was changed by this request."));
    }
    match staff.call::<Value>(&format!("templates/{}", body.action), json!({"caller": staff.person, "id": body.id})).await {
        Ok(_) => {
            list_page(
                &staff,
                StatusCode::OK,
                &note(if body.action == "withdraw" { "The template is withdrawn." } else { "The template is deleted." }),
            )
            .await
        }
        Err(fail) if fail.is("conflict") => {
            list_page(&staff, StatusCode::CONFLICT, &alert("The template changed. Look at the list before trying again.")).await
        }
        Err(fail) => Err(staff.fail(&fail)),
    }
}

pub(super) async fn download(State(s): State<AppState>, headers: HeaderMap, Form(body): Form<Which>) -> Page {
    let staff = Staff::open(&s, &headers, true).await?;
    let open = opened_for(&staff, &body.id).await?;
    let bytes = STANDARD.decode(open.docx).map_err(|_| staff.fail(&Fail::Unexpected))?;
    let mut response = (
        [
            (header::CONTENT_TYPE, "application/vnd.openxmlformats-officedocument.wordprocessingml.document"),
            (header::CACHE_CONTROL, "no-store"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        Body::from(bytes),
    )
        .into_response();
    if let Ok(value) = HeaderValue::from_str(&editor::disposition(&format!("{}.docx", editor::file_name(&open.name)))) {
        response.headers_mut().insert(header::CONTENT_DISPOSITION, value);
    }
    Ok(response)
}

// ── a document made from a template ──────────────────────────────────────────

const NO_CASE: &str = "<p class=\"muted\">A document from a firm template has no case. Enter its values in To finish.</p>";

/// The Case tab and the To finish view of a document from a firm template.
pub(super) async fn panels(draft: &Arc<DraftState>, token: &str, person: &str, open: &OpenDocument, read_only: bool) -> (String, String) {
    let id = open.document.template.strip_prefix(PREFIX).unwrap_or_default();
    let details = if let Some(template) = open.firm_template.as_ref().filter(|t| t.id == id) {
        details(draft, &template.groups, open.details(), None, read_only)
    } else {
        match opened(draft, token, person, id).await {
            Ok(template) => details(draft, &template.groups, open.details(), None, read_only),
            Err(fail) => format!("<p>{}</p>", html_escape(&fail.explain(draft, None).1)),
        }
    };
    (NO_CASE.to_owned(), details)
}

fn all(groups: &[Group]) -> impl Iterator<Item = &Field> {
    groups.iter().flat_map(|g| &g.fields)
}

fn words(groups: &[Group], path: &str) -> String {
    let key = path.split('.').next().unwrap_or_default();
    all(groups).find(|f| f.key == key).map_or_else(|| "A field".to_owned(), |f| form::named(f, path))
}

/// The **To finish** view.
fn details(draft: &DraftState, groups: &[Group], values: &Values, focus: Option<&str>, read_only: bool) -> String {
    let problems: Vec<Problem> = fill_text(groups, values).err().unwrap_or_default();
    let entered = Entered { details: values.clone(), ..Entered::default() };
    let view = View { contract: &draft.contract, template: None, entered: &entered, problems: &problems, resolved: None, focus, read_only };
    let mut out = String::new();
    if !problems.is_empty() {
        let items: String = problems
            .iter()
            .map(|p| {
                let path = html_escape(&p.field);
                format!("<li><a href=\"#f-d.{path}\">{}</a>: {}</li>", html_escape(&words(groups, &p.field)), form::problem_text(p))
            })
            .collect();
        out += &format!(
            "<div class=\"card\" role=\"alert\" tabindex=\"-1\" id=\"draft-problems\">{}<ul>{items}</ul></div>",
            Message::bad("Some values need a change.")
        );
    }
    let missing: Vec<&Field> = all(groups).filter(|f| f.required && !values.contains_key(&f.key)).collect();
    if missing.is_empty() {
        out += "<p class=\"muted\">All required fields are filled in.</p>";
    } else {
        let items: String = missing
            .iter()
            .map(|f| {
                if read_only {
                    format!("<li>{}</li>", html_escape(&f.label))
                } else {
                    format!("<li>{}</li>", Button::link(&f.label).attr("data-draft-go", &format!("f-d.{}", f.key)))
                }
            })
            .collect();
        out += &format!("<p class=\"muted\">Required fields without a value: {}</p><ul class=\"draft-missing\">{items}</ul>", missing.len());
    }
    format!("{out}<ul class=\"setup-steps\">{}</ul>", view.own_groups(groups))
}

/// The submitted panels of a document from a firm template.
struct Sent {
    groups: Vec<Group>,
    values: Entered,
    controls: BTreeMap<String, String>,
}

fn answer(status: StatusCode, body: &Value) -> Response {
    editor::answer(status, body)
}

async fn submitted(caller: &editor::Call, template: &str, pairs: Vec<(String, String)>) -> Result<Sent, Box<Response>> {
    let bad = || Box::new(api_error(StatusCode::BAD_REQUEST, "invalid_input"));
    let template_id = template.strip_prefix(PREFIX).filter(|id| super::valid_id(id)).ok_or_else(bad)?;
    let mut ids = pairs.iter().filter(|(name, _)| name == "id").map(|(_, id)| id.as_str());
    let id = ids.next().filter(|id| super::valid_id(id)).ok_or_else(bad)?;
    if ids.next().is_some() {
        return Err(bad());
    }
    #[derive(Deserialize)]
    struct DocumentRef {
        template: String,
    }
    #[derive(Deserialize)]
    struct Read {
        document: DocumentRef,
        firm_template: Option<DocumentTemplate>,
    }
    let read: Read = call(&caller.draft, &caller.token, "documents/read", &json!({"id": id}))
        .await
        .map_err(|fail| Box::new(editor::failed(&caller.draft, None, &fail)))?;
    if read.document.template != template {
        return Err(bad());
    }
    let groups = match read.firm_template {
        Some(firm) if firm.id == template_id => firm.groups,
        Some(_) => return Err(bad()),
        None => {
            opened(&caller.draft, &caller.token, &caller.person, template_id)
                .await
                .map_err(|fail| Box::new(editor::failed(&caller.draft, None, &fail)))?
                .groups
        }
    };
    let (details, controls) = form::read_own(pairs, &groups, &editor::CONTROLS).ok_or_else(bad)?;
    Ok(Sent { groups, values: Entered { details, ..Entered::default() }, controls })
}

/// Shows the fields again after a button in a list, or after a choice.
pub(super) async fn update_panels(caller: &editor::Call, template: &str, pairs: Vec<(String, String)>) -> Response {
    let mut sent = match submitted(caller, template, pairs).await {
        Ok(sent) => sent,
        Err(response) => return *response,
    };
    let control = |name: &str| sent.controls.get(name).map(String::as_str).unwrap_or_default();
    let step = Step::parse(control("do")).and_then(|step| sent.values.step(&step, &caller.draft.contract, &sent.groups));
    let Some(focus) = step else { return api_error(StatusCode::BAD_REQUEST, "invalid_input") };
    let focus = focus.or_else(|| Some(control("focus").to_owned()).filter(|f| !f.is_empty()));
    sent.values.compact();
    let details = details(&caller.draft, &sent.groups, &sent.values.details, focus.as_deref(), false);
    answer(StatusCode::OK, &json!({"case_fields": null, "details": details, "message": ""}))
}

/// Puts the values into the saved document, as one new revision.
pub(super) async fn apply(caller: &editor::Call, template: &str, pairs: Vec<(String, String)>) -> Response {
    #[derive(Deserialize)]
    struct Applied {
        revision: u64,
        disconnected: Vec<Gone>,
    }
    #[derive(Deserialize)]
    struct Gone {
        field: String,
    }
    let mut sent = match submitted(caller, template, pairs).await {
        Ok(sent) => sent,
        Err(response) => return *response,
    };
    sent.values.compact();
    let Some(id) = sent.controls.get("id").filter(|id| super::valid_id(id)) else { return api_error(StatusCode::BAD_REQUEST, "invalid_input") };
    let Some(revision) = sent.controls.get("revision").and_then(|r| r.parse::<u64>().ok()) else {
        return api_error(StatusCode::BAD_REQUEST, "invalid_input");
    };
    if let Err(problems) = fill_text(&sent.groups, &sent.values.details) {
        let first = problems.first().map(|p| (p.field.as_str(), form::problem_text(p))).unwrap_or_default();
        return answer(
            StatusCode::UNPROCESSABLE_ENTITY,
            &json!({
                "error": "values", "message": format!("Nothing was applied. {}: {}", words(&sent.groups, first.0), first.1),
                "panel": "draft-tools", "field": format!("f-d.{}", first.0), "case_fields": null,
                "details": details(&caller.draft, &sent.groups, &sent.values.details, None, false),
            }),
        );
    }
    let replace_edited = match sent.controls.get("replace_edited").map(String::as_str) {
        None => false,
        Some("yes") => true,
        _ => return api_error(StatusCode::BAD_REQUEST, "invalid_input"),
    };
    let request = json!({"id": id, "revision": revision, "linked_proceeding": null, "details": sent.values.details, "kept": [], "replace_edited": replace_edited});
    let done: Applied = match call(&caller.draft, &caller.token, "documents/apply", &request).await {
        Ok(done) => done,
        Err(Fail::Refused { reason, at, .. }) if reason == "edited_fields" => {
            let names = at.split(',').map(|key| words(&sent.groups, key)).collect::<Vec<_>>().join(", ");
            return answer(
                StatusCode::UNPROCESSABLE_ENTITY,
                &json!({"error": "edited_fields", "message": format!("These fields contain text edited in the document: {names}. Replace that text with the field values?")}),
            );
        }
        Err(fail) => return editor::failed(&caller.draft, None, &fail),
    };
    let check: String = done
        .disconnected
        .iter()
        .map(|gone| {
            format!("<li><strong>{}</strong>: the document has no place for it any more.</li>", html_escape(&words(&sent.groups, &gone.field)))
        })
        .collect();
    answer(StatusCode::OK, &json!({"revision": done.revision, "check": check}))
}

/// The template and the controls, if the form is of a document from a firm template.
pub(super) fn template_of(body: &Bytes) -> Option<(String, Vec<(String, String)>)> {
    let pairs: Vec<(String, String)> = url::form_urlencoded::parse(body).into_owned().collect();
    let template = pairs.iter().find(|(name, _)| name == "template").map(|(_, value)| value.clone())?;
    template.starts_with(PREFIX).then_some((template, pairs))
}
