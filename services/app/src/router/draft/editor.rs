//! The editor page, its files, and the calls of its script.
//!
//! `assets/draft-editor.js` is the script of this page. It opens, saves and applies through
//! `/app/draft/api/`. Each call names the person who opened the page, so a second person who signs
//! in to the same browser gets nothing from an open tab.

use super::super::plugin_pages::Client;
use super::super::research::{self as shared, Scope};
use super::super::ui::{Button, ENTER};
use super::super::{AppState, AuthError, api_error, exact_origin, host_ok, html_escape, media_type_is, misdirected, page, session_cookie};
use super::case::{self, CaseForm, CaseTab, Reach};
use super::form::{self, Entered, Step, View};
use super::research::{self, Source, sources};
use super::templates;
use super::{Draft, EXPIRED, Fail, Page, Staff, Stop, access, call, call_raw, delegate, hidden, titled, valid_id, when};
use crate::draft::DraftState;
use crate::firm_settings::FirmSettingsStore;
use axum::{
    Form,
    body::{Body, Bytes},
    extract::{Path, State},
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use linchpin_draft_contract::{Contract, Document, Problem, Values};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

const SCRIPT: &str = include_str!("../../../assets/draft-editor.js");
const LIST_SCRIPT: &str = include_str!("../../../assets/draft-list.js");
const PERSON: &str = "x-linchpin-person";

/// One document with its values and its Word file.
#[derive(Deserialize)]
pub(super) struct OpenDocument {
    pub document: Draft,
    pub firm_template: Option<templates::DocumentTemplate>,
    /// The values that this document has of its case.
    pub proceeding: Values,
    details: Values,
    kept: BTreeSet<String>,
    sources: Vec<Source>,
    docx: String,
}

#[derive(Deserialize)]
struct OpenVersion {
    proceeding: Values,
    details: Values,
    kept: BTreeSet<String>,
    sources: Vec<Source>,
    docx: String,
}

impl OpenDocument {
    pub(super) fn details(&self) -> &Values {
        &self.details
    }

    fn entered(&self) -> Entered {
        Entered { proceeding: self.proceeding.clone(), details: self.details.clone(), kept: self.kept.clone() }
    }
}

pub(super) async fn read(staff: &Staff, id: &str) -> Result<OpenDocument, Stop> {
    if !valid_id(id) {
        return Err(staff.bad());
    }
    staff.call("documents/read", json!({"id": id})).await.map_err(|e| staff.fail(&e))
}

/// Equality only: this tag cannot authenticate a request.
fn person_tag(person: &str) -> String {
    Sha256::digest(format!("linchpin-draft-person:{person}")).iter().map(|b| format!("{b:02x}")).collect()
}

// ── page ─────────────────────────────────────────────────────────────────────

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Which {
    id: String,
}

pub(super) async fn open(State(s): State<AppState>, headers: HeaderMap, Form(body): Form<Which>) -> Page {
    let staff = Staff::open(&s, &headers, true).await?;
    show(&staff, &body.id).await
}

pub(super) async fn show(staff: &Staff, id: &str) -> Page {
    let (open, research) = tokio::join!(read(staff, id), research::offered(staff.plugins.as_ref()));
    let open = open?;
    let panels = panels(staff.reach(), &staff.person, &open, !staff.active).await;
    Ok(editor_page(staff, &open, &panels, None, research))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WhichVersion {
    id: String,
    version: u64,
}

/// An earlier version, to read only.
pub(super) async fn version(State(s): State<AppState>, headers: HeaderMap, Form(body): Form<WhichVersion>) -> Page {
    let staff = Staff::open(&s, &headers, true).await?;
    let open = with_version(&staff.draft, &staff.token, &body.id, Some(body.version)).await.map_err(|e| staff.fail(&e))?;
    let research = research::offered(staff.plugins.as_ref()).await;
    let panels = panels(staff.reach(), &staff.person, &open, true).await;
    Ok(editor_page(&staff, &open, &panels, Some(body.version), research))
}

/// The document, with the text and values of an earlier version if one is named.
async fn with_version(draft: &Arc<DraftState>, token: &str, id: &str, version: Option<u64>) -> Result<OpenDocument, Fail> {
    let mut open: OpenDocument = call(draft, token, "documents/read", &json!({"id": id})).await?;
    if let Some(version) = version {
        let old: OpenVersion = call(draft, token, "documents/versions/read", &json!({"id": id, "version": version})).await?;
        open = OpenDocument {
            document: open.document,
            firm_template: open.firm_template,
            proceeding: old.proceeding,
            details: old.details,
            kept: old.kept,
            sources: old.sources,
            docx: old.docx,
        };
    }
    Ok(open)
}

/// What the panels show of the document.
struct Panels {
    case: CaseTab,
    details: String,
}

const NO_FIELDS: &str = "<p>This version of Linchpin does not have the fields of this document. You can still edit and download its text.</p>";

async fn panels(reach: Reach<'_>, person: &str, open: &OpenDocument, read_only: bool) -> Panels {
    if open.document.template.starts_with(templates::PREFIX) {
        let (case, details) = templates::panels(reach.draft, reach.token, person, open, read_only).await;
        return Panels { case: CaseTab { html: case, changed: String::new() }, details };
    }
    let Some(document) = open.document.document(reach.draft) else {
        return Panels { case: CaseTab { html: NO_FIELDS.to_owned(), changed: String::new() }, details: NO_FIELDS.to_owned() };
    };
    let case = if read_only {
        CaseTab { html: case::read_only(reach.draft, document, open), changed: String::new() }
    } else {
        reach.tab(open, document).await
    };
    Panels { case, details: details(&reach.draft.contract, document, &open.entered(), None, read_only) }
}

/// The **To finish** view. `entered` has the case values that the document has, which can be older than the case.
fn details(contract: &Contract, document: &Document, entered: &Entered, focus: Option<&str>, read_only: bool) -> String {
    let template = &document.template;
    let checked = form::check(contract, template, entered);
    let view = View { contract, template: Some(template), entered, problems: &checked.problems, resolved: Some(&checked.resolved), focus, read_only };
    let own = serde_json::to_string(&entered.proceeding).unwrap_or_default();
    format!(
        "{}{}<ul class=\"setup-steps\">{}{}</ul>{}",
        form::problem_summary(contract, Some(template), &checked.problems),
        view.missing(),
        view.details(),
        view.paragraphs(),
        hidden("own", &own)
    )
}

/// The case of the document, for the header.
fn case_name(document: &Draft) -> &str {
    if document.linked_proceeding.is_none() && document.title.is_empty() { "No case yet" } else { titled(&document.title) }
}

fn versions(versions: &[u64], saved: &[Option<String>], read_only: bool) -> String {
    if versions.is_empty() {
        return "<p>There are no earlier versions. Linchpin keeps the last 20. Automatic saves do not count.</p>".to_owned();
    }
    let rows: String = versions
        .iter()
        .enumerate()
        .map(|(i, version)| {
            let saved = saved.get(i).and_then(Option::as_deref).map_or_else(|| "Time not known".to_owned(), when);
            let restore = if read_only {
                String::new()
            } else {
                format!(
                    " {restore_2}",
                    restore_2 = Button::soft("Restore").attr("data-draft-restore", &version.to_string()).named(&format!("Restore version {version}"))
                )
            };
            format!(
                "<li><strong>Version {version}</strong><br>{saved}<p class=\"draft-actions\">\
                 {view} \
                 {download}{restore}</p></li>",
                view = Button::soft("View")
                    .sends("version", &version.to_string())
                    .attr("form", "draft-version")
                    .named(&format!("View version {version}")),
                download = Button::soft("Download")
                    .sends("version", &version.to_string())
                    .attr("form", "draft-word")
                    .named(&format!("Download version {version}"))
            )
        })
        .collect();
    format!("<p>Linchpin keeps the last 20 versions. Automatic saves do not count.</p><ul class=\"draft-versions\">{rows}</ul>")
}

fn editor_page(staff: &Staff, open: &OpenDocument, panels: &Panels, version: Option<u64>, research: research::Placement) -> Response {
    let draft = &staff.draft;
    let document = &open.document;
    let read_only = !staff.active || version.is_some();
    let kind = document.kind(draft);
    let name = document.name(draft);
    let (js, wasm) = draft.editor.as_ref().map(|e| (e.js.as_str(), e.wasm.as_str())).unwrap_or_default();
    let number = version.map(|v| v.to_string()).unwrap_or_default();
    let state = match version {
        Some(version) => format!("Version {version}. You can read it. Open the document to change it."),
        None if !staff.active => EXPIRED.to_owned(),
        None => format!("Saved {}", when(&document.updated)),
    };
    let edit = if read_only { String::new() } else { Button::main("Save").id("draft-save").disabled(true).to_string() };
    // An earlier version has its own download, and only a current revision goes to Share.
    let files = if version.is_some() {
        Button::soft("Download Word").sends("version", &number.to_string()).attr("form", "draft-word").to_string()
    } else {
        let share = if staff.active {
            format!(
                "{open_word_in_share}{open_pdf_in_share}",
                open_word_in_share = Button::soft("Open Word in Share").attr("data-draft-export", "share_word"),
                open_pdf_in_share = Button::soft("Open PDF in Share").attr("data-draft-export", "share_pdf")
            )
        } else {
            String::new()
        };
        format!(
            "<details class=\"draft-menu\"><summary>Download or share</summary><div>\
             {download_word}\
             {download_pdf}{share}</div></details>",
            download_word = Button::soft("Download Word").submit().attr("form", "draft-word").attr("data-draft-export", "word"),
            download_pdf = Button::soft("Download PDF").attr("data-draft-export", "pdf")
        )
    };
    // A page that only reads has nothing to apply or to save.
    let unapplied = if read_only {
        String::new()
    } else {
        format!(
            "<div id=\"draft-unapplied\" class=\"message\" data-tone=\"warn\" role=\"group\" aria-label=\"Changes that are not in the document\" hidden><div><strong>Your changes are not in the document yet.</strong> Apply puts them in and clears the Undo history. It does not correct text that you wrote or changed. Check the names and dates in that text.</div>\
         <div class=\"draft-actions\">{discard} {apply}</div></div>\
         <div id=\"draft-case-unsaved\" class=\"message\" data-tone=\"warn\" role=\"group\" aria-label=\"Changes to the case\" hidden><div><strong>Your changes to the case are not saved.</strong> Save case also puts them in this document and clears the Undo history. Check the names and dates in text that you wrote.</div>\
         <div class=\"draft-actions\">{discard_case} {save_case}</div></div>",
            discard = Button::quiet("Discard").attr("data-draft-discard", "").named("Discard the changes that are not in the document"),
            apply = Button::soft("Apply").id("draft-apply").disabled(true),
            discard_case = Button::quiet("Discard").attr("data-draft-discard", "").named("Discard the changes to the case"),
            save_case = Button::soft("Save case").attr("data-draft-case", "save"),
        )
    };
    let assistant_context = if version.is_none() {
        super::super::assistant_plugin::draft_context_picker(&document.id, document.revision, &open.details)
    } else {
        String::new()
    };
    let main = format!(
        "<div id=\"draft-editor\" data-person=\"{person}\" data-id=\"{id}\" data-revision=\"{revision}\" data-version=\"{number}\" data-read-only=\"{read_only}\" data-js=\"{js}\" data-wasm=\"{wasm}\">\
         {assistant_form}<form id=\"draft-word\" method=\"post\" action=\"/app/draft/download\">{id_field}{revision_field}{name_field}</form>\
         <form id=\"draft-version\" method=\"post\" action=\"/app/draft/version\" target=\"_blank\">{id_field}</form>\
         <form id=\"draft-reopen\" method=\"post\" action=\"/app/draft/open\">{id_field}</form>\
         <form id=\"draft-other\" method=\"post\" action=\"/app/draft/open\"></form>\
         <form id=\"draft-new\" method=\"post\" action=\"/app/draft/new\">{owner_field}{proceeding_field}</form>\
         <section id=\"draft-locked\" class=\"product-preview-content\" hidden><h1>Sign in again</h1>\
         <p>Your session ended. Your work is not saved. It is still in this tab. Do not close the tab.</p>\
         <p><a href=\"/login?next=/app/draft\" target=\"_blank\" rel=\"noopener\">Sign in on a new tab</a></p>\
         <p>Then come back here. Sign in as the same person.</p>\
         <p>{i_signed_in}</p><p id=\"draft-locked-state\" role=\"status\"></p></section>\
         <form id=\"draft-fields\" autocomplete=\"off\" novalidate>{ENTER}{id_field}{owner_field}{template_field}{template_version_field}{linked_field}\
         <div class=\"product-grid\" data-workspace-name=\"Setup\">\
         <section class=\"product-panel product-workspace\" data-panel-name=\"Setup\" data-short-name=\"Case\" aria-label=\"Setup\" data-product-tabs=\"draft-workspace\"><h2>Setup</h2>\
         <details open data-product-tab><summary>Case</summary><div id=\"draft-case\">{case}</div></details>\
         <details data-product-tab data-panel-id=\"outline\"><summary>Outline</summary><div id=\"draft-outline\"><p id=\"draft-outline-state\" role=\"status\">The outline needs the editor.</p>\
         <ul id=\"draft-headings\" class=\"draft-outline\"></ul></div></details></section>\
         <section class=\"product-preview\" aria-label=\"Document\">\
         <header class=\"product-taskbar\"><div><h1>{kind}</h1><p><span id=\"draft-case-name\">{case_name}</span> · <span id=\"draft-state\" role=\"status\">{state}</span></p>\
         <p class=\"draft-keys\">Keyboard: F6 goes from the document to the panels. Shift+F6 goes to these buttons.</p></div><div class=\"draft-actions\">{edit}{files}</div></header>\
         <div id=\"draft-message\" class=\"message\" data-tone=\"warn\" role=\"alert\" tabindex=\"-1\" hidden></div>\
         <div id=\"draft-changed\" class=\"message\" data-tone=\"info\" role=\"group\" aria-label=\"The case changed\" hidden>{changed}</div>\
         {unapplied}\
         <div id=\"draft-check\" class=\"message\" data-tone=\"warn\" role=\"group\" aria-labelledby=\"draft-check-h\" tabindex=\"-1\" hidden>\
         <p id=\"draft-check-h\"><strong>Check these paragraphs. They can have an old value.</strong> You changed these details, but Apply could not change them in the text. The paragraph is not connected to the detail any more.</p>\
         <ul id=\"draft-check-list\"></ul><p>Read each paragraph and correct the text yourself.</p>\
         <p>{i_checked_the_paragraphs}</p></div>\
         <div id=\"draft-conflict\" class=\"message\" data-tone=\"warn\" role=\"group\" aria-labelledby=\"draft-conflict-h\" hidden>\
         <p id=\"draft-conflict-h\"><strong>There is a newer version of this document.</strong> Someone saved it in another tab or on another device. Your changes are not saved.</p>\
         <p>A new document keeps your text. It does not keep details that you did not apply.</p>\
         <p>{save_my_text_as_a_new_docume} {open_the_newer_version_and_l}</p></div>\
         <div id=\"draft-failed\" class=\"message\" data-tone=\"warn\" hidden><p><strong>The editor could not start.</strong> Your document is safe. You can still download the Word file and change the details.</p></div>\
         <noscript><div class=\"message\" data-tone=\"warn\"><p>The editor needs JavaScript and WebAssembly. You can still download the Word file.</p></div></noscript>\
         <div id=\"draft-canvas\"><p id=\"draft-loading\">Loading the editor. The first time can take a minute.</p><canvas id=\"wordcraft_canvas\" data-host=\"page\"></canvas></div></section>\
         <section class=\"product-panel product-tools\" data-panel-name=\"Document tools\" data-short-name=\"To finish\" aria-label=\"Document tools\" data-product-tabs=\"draft-tools\"><h2>Document tools</h2>\
         <details open data-product-tab><summary>To finish</summary><div id=\"draft-details\">{details}</div><div id=\"draft-sources\">{sources}</div>{assistant_context}</details>\
         <details data-product-tab><summary>Versions</summary><div id=\"draft-versions\">{versions}</div></details>{research}</section>\
         </div></form></div><script type=\"module\" src=\"/app/draft/page.js\"></script>",
        assistant_form = if assistant_context.is_empty() {
            String::new()
        } else {
            format!(
                r#"<form id="draft-assistant-field" method="post" action="{}" target="assistant-panel"></form>"#,
                super::super::assistant_plugin::DRAFT_CONTEXT
            )
        },
        person = person_tag(&staff.person),
        id = html_escape(&document.id),
        revision = document.revision,
        id_field = hidden("id", &document.id),
        revision_field = hidden("revision", &document.revision.to_string()),
        name_field = hidden("name", &name),
        template_field = hidden("template", &document.template),
        template_version_field = hidden("template_version", &document.template_version.to_string()),
        owner_field = hidden("owner", &document.owner),
        proceeding_field = document.linked_proceeding.as_ref().map(|link| hidden("proceeding", &link.id)).unwrap_or_default(),
        linked_field = hidden("linked", if document.linked_proceeding.is_some() { "yes" } else { "" }),
        case = panels.case.html,
        changed = panels.case.changed,
        details = panels.details,
        sources = sources(&open.sources),
        research = if research == research::Placement::Legacy && staff.active { research::TAB } else { "" },
        versions = versions(&document.versions, &document.saved, read_only),
        case_name = html_escape(case_name(document)),
        kind = html_escape(&kind),
        state = html_escape(&state),
        i_signed_in = Button::main("I signed in").id("draft-unlock"),
        i_checked_the_paragraphs = Button::soft("I checked the paragraphs").id("draft-checked"),
        save_my_text_as_a_new_docume = Button::soft("Save my text as a new document").id("draft-copy"),
        open_the_newer_version_and_l = Button::danger("Open the newer version and lose my changes").id("draft-newer")
    );
    let mut shell = staff.shell.clone();
    if research == research::Placement::Shared {
        shell.app_tools.push(super::super::RESEARCH_TOOL);
    }
    page(StatusCode::OK, "Draft", "draft-item", &shell, &main)
}

// ── files ────────────────────────────────────────────────────────────────────

pub(super) async fn script(State(s): State<AppState>, headers: HeaderMap) -> Response {
    javascript(&s, &headers, SCRIPT)
}

pub(super) async fn list_script(State(s): State<AppState>, headers: HeaderMap) -> Response {
    javascript(&s, &headers, LIST_SCRIPT)
}

fn javascript(s: &AppState, headers: &HeaderMap, text: &'static str) -> Response {
    if !host_ok(headers, &s.expected_hostname) {
        return misdirected();
    }
    if s.draft.is_none() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let kind = "text/javascript; charset=utf-8";
    ([(header::CONTENT_TYPE, kind), (header::CACHE_CONTROL, "no-cache"), (header::X_CONTENT_TYPE_OPTIONS, "nosniff")], text).into_response()
}

/// A program file of the editor. It is public code and holds no client data. Its name comes from its
/// content, so the browser can keep it.
pub(super) async fn file(State(s): State<AppState>, Path(path): Path<String>, headers: HeaderMap) -> Response {
    if !host_ok(&headers, &s.expected_hostname) {
        return misdirected();
    }
    let Some((kind, body)) = s.draft.as_ref().and_then(|d| d.editor.as_ref()?.get(&path)) else { return StatusCode::NOT_FOUND.into_response() };
    if !accepts_brotli(&headers) {
        return (StatusCode::NOT_ACCEPTABLE, [(header::VARY, "accept-encoding")], "This file needs a browser that accepts Brotli.").into_response();
    }
    let headers = [
        (header::CONTENT_TYPE, kind),
        (header::CONTENT_ENCODING, "br"),
        (header::VARY, "accept-encoding"),
        (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    ];
    (headers, body).into_response()
}

fn accepts_brotli(headers: &HeaderMap) -> bool {
    headers.get_all(header::ACCEPT_ENCODING).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(',')).any(|coding| {
        let mut parts = coding.split(';').map(str::trim);
        let none = |q: &str| q.strip_prefix("q=").is_some_and(|q| q.parse::<f32>().is_ok_and(|q| q == 0.0));
        parts.next().is_some_and(|name| name.eq_ignore_ascii_case("br")) && !parts.any(none)
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Download {
    id: String,
    revision: u64,
    name: String,
    version: Option<u64>,
}

/// The Word file without the editor.
pub(super) async fn download(State(s): State<AppState>, headers: HeaderMap, Form(body): Form<Download>) -> Page {
    #[derive(Deserialize)]
    struct File {
        docx: String,
    }
    let staff = Staff::open(&s, &headers, true).await?;
    if !valid_id(&body.id) {
        return Err(staff.bad());
    }
    let request = json!({"id": body.id, "revision": body.version.unwrap_or(body.revision), "version": body.version.is_some(), "format": "word"});
    let file: File = staff.call("documents/export", request).await.map_err(|fail| {
        if fail.is("conflict") {
            staff.stop(StatusCode::CONFLICT, "There is a newer version of this document. Open it from the list, then download it.")
        } else {
            staff.fail(&fail)
        }
    })?;
    let bytes = STANDARD.decode(file.docx).map_err(|_| staff.fail(&Fail::Unexpected))?;
    let version = body.version.map(|v| format!(" - version {v}")).unwrap_or_default();
    let name = format!("{}{version}.docx", file_name(&body.name));
    let mut response = (
        [
            (header::CONTENT_TYPE, "application/vnd.openxmlformats-officedocument.wordprocessingml.document"),
            (header::CACHE_CONTROL, "no-store"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        Body::from(bytes),
    )
        .into_response();
    if let Ok(value) = HeaderValue::from_str(&disposition(&name)) {
        response.headers_mut().insert(header::CONTENT_DISPOSITION, value);
    }
    Ok(response)
}

/// A name that Windows, macOS and Linux accept, without a file type.
pub(super) fn file_name(title: &str) -> String {
    const CHARS: usize = 120;
    let safe: String = title.chars().map(|c| if c.is_alphanumeric() || " -_.,()'&".contains(c) { c } else { ' ' }).collect();
    let short: String = safe.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(CHARS).collect();
    let short = short.trim_matches([' ', '.']);
    if short.is_empty() { "Document".to_owned() } else { short.to_owned() }
}

pub(super) fn disposition(name: &str) -> String {
    let plain: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || " -_.,()'&".contains(c) { c } else { '_' }).collect();
    let mut full = String::new();
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.".contains(&byte) { full.push(char::from(byte)) } else { full += &format!("%{byte:02X}") }
    }
    format!("attachment; filename=\"{plain}\"; filename*=UTF-8''{full}")
}

// ── calls of the script ──────────────────────────────────────────────────────

pub(super) fn answer(status: StatusCode, body: &Value) -> Response {
    let headers = [(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "no-store"), (header::X_CONTENT_TYPE_OPTIONS, "nosniff")];
    (status, headers, body.to_string()).into_response()
}

pub(super) fn failed(draft: &DraftState, document: Option<&Document>, fail: &Fail) -> Response {
    let (status, words) = fail.explain(draft, document);
    answer(status, &json!({"error": fail.code(), "message": words}))
}

/// An admitted call.
pub(super) struct Call {
    pub draft: Arc<DraftState>,
    pub token: String,
    pub person: String,
    plugins: Option<Client>,
    settings: Option<Arc<FirmSettingsStore>>,
}

impl Call {
    fn reach(&self) -> Reach<'_> {
        Reach { draft: &self.draft, token: &self.token, settings: self.settings.as_ref() }
    }
}

/// Checks in order: host, origin, session, Draft, person.
async fn admit(s: &AppState, headers: &HeaderMap) -> Result<Call, Box<Response>> {
    let refuse = |status, code: &str| Err(Box::new(api_error(status, code)));
    if !host_ok(headers, &s.expected_hostname) {
        return Err(Box::new(misdirected()));
    }
    if !exact_origin(headers, &s.expected_hostname) {
        return refuse(StatusCode::FORBIDDEN, "forbidden_origin");
    }
    let Some(session) = session_cookie(headers) else { return refuse(StatusCode::UNAUTHORIZED, "signed_out") };
    let Some(draft) = s.draft.clone() else { return refuse(StatusCode::NOT_FOUND, "not_found") };
    let (token, person) = match delegate(&draft, session.clone()).await {
        Ok(admitted) => admitted,
        Err(AuthError::Rejected | AuthError::Expired | AuthError::AccountDisabled | AuthError::DeviceRevoked) => {
            return refuse(StatusCode::UNAUTHORIZED, "signed_out");
        }
        Err(AuthError::Denied) => return refuse(StatusCode::FORBIDDEN, "not_authorized"),
        Err(_) => return refuse(StatusCode::SERVICE_UNAVAILABLE, "unavailable"),
    };
    let named = headers.get(HeaderName::from_static(PERSON)).and_then(|v| v.to_str().ok());
    if named != Some(person_tag(&person).as_str()) {
        return refuse(StatusCode::FORBIDDEN, "other_person");
    }
    Ok(Call { draft, token, person, plugins: Client::new(s, session), settings: s.firm_settings.clone() })
}

pub(super) async fn api(State(s): State<AppState>, Path(name): Path<String>, headers: HeaderMap, body: Bytes) -> Response {
    let form = matches!(name.as_str(), "panels" | "case" | "apply" | "use_case" | "save_case");
    if !media_type_is(&headers, if form { "application/x-www-form-urlencoded" } else { "application/json" }) {
        return api_error(StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported_media_type");
    }
    let caller = match admit(&s, &headers).await {
        Ok(caller) => caller,
        Err(response) => return *response,
    };
    // These calls need no change here. The service checks each field.
    let path = match name.as_str() {
        "person" => return answer(StatusCode::OK, &json!({"tag": session_cookie(&headers).map(|session| super::super::session_tag(&session))})),
        "open" => return open_document(&caller, &body).await,
        "panels" => return update_panels(&caller, &body).await,
        "case" => return show_case(&caller, &body).await,
        "apply" => return apply(&caller, &body).await,
        "use_case" => return use_case(&caller, &body).await,
        "save_case" => return save_case(&caller, &body).await,
        "keep" => "documents/keep-values",
        "save" => return save(&caller, body).await,
        "citation" => return citation_access(&caller, &body).await,
        "research" | "research_run" => return research_call(&caller, name == "research_run", &body).await,
        "copy" => "documents/copy",
        "export" => "documents/export",
        "restore" => "documents/versions/restore",
        _ => return api_error(StatusCode::NOT_FOUND, "not_found"),
    };
    match call_raw(&caller.draft, &caller.token, path, body).await {
        Ok(reply) => match serde_json::from_slice::<Value>(&reply) {
            Ok(value) => answer(StatusCode::OK, &value),
            Err(_) => failed(&caller.draft, None, &Fail::Unexpected),
        },
        Err(fail) => failed(&caller.draft, None, &fail),
    }
}

async fn citation_access(caller: &Call, body: &Bytes) -> Response {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Check {
        id: String,
        package: String,
        revision: String,
    }
    let Ok(check) = serde_json::from_slice::<Check>(body) else {
        return api_error(StatusCode::BAD_REQUEST, "invalid_input");
    };
    let Some(plugins) = &caller.plugins else {
        return api_error(StatusCode::FORBIDDEN, "not_authorized");
    };
    if !matches!(plugins.view(&check.package).await, Ok(view) if !view.setup_required && view.revision == check.revision && Scope::Draft.allows(&view))
    {
        return api_error(StatusCode::FORBIDDEN, "not_authorized");
    }
    if let Some(response) = research_refusal(caller).await {
        return response;
    }
    match with_version(&caller.draft, &caller.token, &check.id, None).await {
        Ok(open) if open.document.deleted_at.is_none() => answer(StatusCode::OK, &json!({"revision":open.document.revision})),
        Ok(_) => api_error(StatusCode::FORBIDDEN, "not_authorized"),
        Err(fail) => failed(&caller.draft, None, &fail),
    }
}

/// Reads the research plugins, or sends the typed words to one of them.
async fn research_call(caller: &Call, run: bool, body: &Bytes) -> Response {
    let Some(plugins) = &caller.plugins else { return api_error(StatusCode::NOT_FOUND, "not_found") };
    if let Some(response) = research_refusal(caller).await {
        return response;
    }
    if !run {
        return answer(StatusCode::OK, &json!({"html": shared::pane(plugins, Scope::Draft).await}));
    }
    let Ok(search) = serde_json::from_slice(body) else { return api_error(StatusCode::BAD_REQUEST, "invalid_input") };
    let result = shared::lookup(plugins, Scope::Draft, &search).await;
    if result.is_ok()
        && let Some(response) = research_refusal(caller).await
    {
        return response;
    }
    let reply = shared::response(result, research::insert);
    answer(StatusCode::OK, &reply)
}

async fn research_refusal(caller: &Call) -> Option<Response> {
    // Only the Draft service knows who has access and if the licence is active.
    match access(&caller.draft, &caller.token, &caller.person).await {
        Ok(access) if access.licence_active => None,
        Ok(_) => Some(answer(StatusCode::FORBIDDEN, &json!({"error": "licence_inactive", "message": EXPIRED}))),
        Err(fail) => Some(failed(&caller.draft, None, &fail)),
    }
}

/// The answer has the new version list, so the panel shows a version as soon as it exists.
async fn save(caller: &Call, body: Bytes) -> Response {
    #[derive(Deserialize)]
    struct Saved {
        revision: u64,
        /// None if the service saved the text but could not read the list.
        versions: Option<Vec<u64>>,
        saved: Option<Vec<Option<String>>>,
        sources: Vec<Source>,
    }
    let draft = &caller.draft;
    match call_raw(draft, &caller.token, "documents/save", body).await {
        Ok(reply) => match serde_json::from_slice::<Saved>(&reply) {
            Ok(done) => {
                let list = done.versions.map(|kept| versions(&kept, &done.saved.unwrap_or_default(), false));
                answer(StatusCode::OK, &json!({"revision": done.revision, "versions": list, "sources": sources(&done.sources)}))
            }
            Err(_) => failed(draft, None, &Fail::Unexpected),
        },
        Err(fail) => failed(draft, None, &fail),
    }
}

async fn open_document(caller: &Call, body: &Bytes) -> Response {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Open {
        id: String,
        version: Option<u64>,
        read_only: bool,
    }
    let Ok(wanted) = serde_json::from_slice::<Open>(body) else { return api_error(StatusCode::BAD_REQUEST, "invalid_input") };
    let draft = &caller.draft;
    let open = match with_version(draft, &caller.token, &wanted.id, wanted.version).await {
        Ok(open) => open,
        Err(fail) => return failed(draft, None, &fail),
    };
    let document = &open.document;
    let panels = panels(caller.reach(), &caller.person, &open, wanted.read_only).await;
    answer(
        StatusCode::OK,
        &json!({
            "revision": document.revision, "updated": document.updated, "case_name": case_name(document),
            "proceeding": document.linked_proceeding.as_ref().map(|link| &link.id),
            "name": file_name(&document.name(draft)), "docx": open.docx,
            "case": panels.case.html, "changed": panels.case.changed, "details": panels.details, "sources": sources(&open.sources), "versions": versions(&document.versions, &document.saved, wanted.read_only),
        }),
    )
}

pub(super) const CONTROLS: [&str; 16] = [
    "id",
    "owner",
    "revision",
    "template",
    "template_version",
    "linked",
    "own",
    "do",
    "focus",
    "case_id",
    "case_revision",
    "once",
    "lawyer",
    "use_id",
    "use_revision",
    "replace_edited",
];

/// The submitted panels.
struct Sent<'a> {
    document: &'a Document,
    /// The fields of the case, if the Case tab shows them.
    case: Values,
    /// The case values that the document has, and the fields of the document.
    entered: Entered,
    controls: BTreeMap<String, String>,
}

impl Sent<'_> {
    fn control(&self, name: &str) -> &str {
        self.controls.get(name).map(String::as_str).unwrap_or_default()
    }

    /// An ID and a revision that are in two controls.
    fn named(&self, id: &str, revision: &str) -> Option<(String, u64)> {
        let id = self.control(id);
        Some((valid_id(id).then(|| id.to_owned())?, self.control(revision).parse().ok()?))
    }

    /// The case on the Case tab, or `None` if the tab shows no fields or the page did not make them.
    fn case_form<'a>(&self, problems: &'a [Problem], focus: Option<&'a str>) -> Option<CaseForm<'a>> {
        let saved = match self.controls.get("case_id")?.as_str() {
            "" => None,
            _ => Some(self.named("case_id", "case_revision")?),
        };
        Some(CaseForm { values: self.case.clone(), saved, once: self.control("once").to_owned(), problems, focus })
    }
}

/// Reads the panels. `None` for a form that the page does not make.
fn submitted<'a>(draft: &'a DraftState, body: &Bytes) -> Option<Sent<'a>> {
    let pairs: Vec<(String, String)> = url::form_urlencoded::parse(body).into_owned().collect();
    let find = |name: &str| pairs.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str());
    let document = draft.release.document(find("template")?, find("template_version")?.parse().ok()?)?;
    let own = Contract::read_values(find("own")?.as_bytes()).ok()?;
    let sent = form::read(pairs, &draft.contract, Some(&document.template), &CONTROLS)?;
    let mut entered = sent.entered;
    let case = std::mem::replace(&mut entered.proceeding, own);
    Some(Sent { document, case, entered, controls: sent.controls })
}

fn bad() -> Response {
    api_error(StatusCode::BAD_REQUEST, "invalid_input")
}

/// Shows the fields again after an answer changed, or after a button in a list.
async fn update_panels(caller: &Call, body: &Bytes) -> Response {
    if let Some((template, pairs)) = templates::template_of(body) {
        return templates::update_panels(caller, &template, pairs).await;
    }
    let contract = &caller.draft.contract;
    let Some(mut sent) = submitted(&caller.draft, body) else { return bad() };
    let template = &sent.document.template;
    let mut words = String::new();
    // A step names a field of the case or of the document, so it goes through the values that have it.
    let mut both = Entered { proceeding: std::mem::take(&mut sent.case), details: std::mem::take(&mut sent.entered.details), ..Default::default() };
    let focus = if sent.control("do") == "lawyer" {
        if !caller.reach().use_lawyer(sent.control("lawyer"), &mut both.proceeding) {
            "That lawyer is not in Settings now. Nothing was filled in.".clone_into(&mut words);
        }
        Some("p.lawyer_name".to_owned())
    } else {
        let Some(focus) = Step::parse(sent.control("do")).and_then(|step| both.step(&step, contract, &template.fields)) else { return bad() };
        focus.or_else(|| Some(sent.control("focus").to_owned()).filter(|f| !f.is_empty()))
    };
    both.compact();
    (sent.case, sent.entered.details) = (both.proceeding, both.details);
    let problems = contract.check_proceeding(&sent.case).err().unwrap_or_default();
    let case = sent.case_form(&problems, focus.as_deref()).map(|form| caller.reach().fields(sent.document, &form));
    let details = details(contract, sent.document, &sent.entered, focus.as_deref(), false);
    answer(StatusCode::OK, &json!({"case_fields": case, "details": details, "message": words}))
}

/// Shows the picker or a new case on the Case tab. This changes nothing.
async fn show_case(caller: &Call, body: &Bytes) -> Response {
    let Some(sent) = submitted(&caller.draft, body) else { return bad() };
    let linked = sent.control("linked") == "yes";
    let html = match sent.control("do") {
        "pick" => caller.reach().pick(sent.control("owner"), sent.document, linked).await,
        // The values of another case must not go into a new one.
        "new" => Ok(caller.reach().new_case(sent.document, if linked { Values::new() } else { sent.entered.proceeding })),
        _ => return bad(),
    };
    match html {
        Ok(html) => answer(StatusCode::OK, &json!({"case": html})),
        Err(fail) => failed(&caller.draft, None, &fail),
    }
}

/// The answer for values that the contract does not accept: the panels again, and the first wrong field.
fn refused(caller: &Call, sent: &Sent, problems: &[Problem], of_case: bool) -> Response {
    let contract = &caller.draft.contract;
    let first = problems.first().map(|p| (p.field.as_str(), form::problem_text(p))).unwrap_or_default();
    let (panel, prefix, nothing) =
        if of_case { ("draft-workspace", "p.", "The case was not saved.") } else { ("draft-tools", "d.", "Nothing was applied.") };
    let case = if of_case { sent.case_form(problems, None).map(|form| caller.reach().fields(sent.document, &form)) } else { None };
    let label = form::label(contract, Some(&sent.document.template), first.0);
    answer(
        StatusCode::UNPROCESSABLE_ENTITY,
        &json!({
            "error": "values", "message": format!("{nothing} {label}: {}", first.1), "panel": panel, "field": format!("f-{prefix}{}", first.0),
            "case_fields": case, "details": details(contract, sent.document, &sent.entered, None, false),
        }),
    )
}

/// Puts the fields of the document into the saved document, as one new revision. `case` is a case whose values go in
/// too. Without it, the document keeps the case values that it has.
async fn change(caller: &Call, sent: &Sent<'_>, case: Option<&(String, u64)>) -> Result<Value, Fail> {
    #[derive(Deserialize)]
    struct Applied {
        revision: u64,
        disconnected: Vec<form::Disconnected>,
    }
    let (id, revision) = sent.named("id", "revision").ok_or(Fail::NotSent)?;
    let case = case.map(|(id, revision)| json!({"id": id, "revision": revision}));
    let request = json!({"id": id, "revision": revision, "linked_proceeding": case, "details": sent.entered.details, "kept": sent.entered.kept});
    let done: Applied = call(&caller.draft, &caller.token, "documents/apply", &request).await?;
    let check = form::disconnected_list(&caller.draft.contract, &sent.document.template, &done.disconnected);
    Ok(json!({"revision": done.revision, "check": check}))
}

/// The submitted panels, if the fields of the document have no wrong value.
fn admitted<'a>(caller: &'a Call, body: &Bytes) -> Result<Sent<'a>, Box<Response>> {
    let mut sent = submitted(&caller.draft, body).filter(|sent| sent.named("id", "revision").is_some()).ok_or_else(|| Box::new(bad()))?;
    let mut case = Entered { proceeding: sent.case, ..Default::default() };
    case.compact();
    sent.case = case.proceeding;
    sent.entered.compact();
    let mut problems = form::check(&caller.draft.contract, &sent.document.template, &sent.entered).problems;
    // The values of the case are not in this form. They come from the document or from the case.
    problems.retain(|p| caller.draft.contract.shared(p.field.split('.').next().unwrap_or_default()).is_none());
    if problems.is_empty() { Ok(sent) } else { Err(Box::new(refused(caller, &sent, &problems, false))) }
}

async fn apply(caller: &Call, body: &Bytes) -> Response {
    if let Some((template, pairs)) = templates::template_of(body) {
        return templates::apply(caller, &template, pairs).await;
    }
    let sent = match admitted(caller, body) {
        Ok(sent) => sent,
        Err(response) => return *response,
    };
    match change(caller, &sent, None).await {
        Ok(done) => answer(StatusCode::OK, &done),
        Err(fail) => failed(&caller.draft, Some(sent.document), &fail),
    }
}

/// The document gets the values of a case that is saved already.
async fn use_case(caller: &Call, body: &Bytes) -> Response {
    let sent = match admitted(caller, body) {
        Ok(sent) => sent,
        Err(response) => return *response,
    };
    let Some(case) = sent.named("use_id", "use_revision") else { return bad() };
    let fail = match change(caller, &sent, Some(&case)).await {
        Ok(done) => return answer(StatusCode::OK, &done),
        Err(fail) => fail,
    };
    if fail.is("conflict") {
        // Either the document or the case is newer. The page finds out which when it opens the document again.
        let words = "The case or the document changed. Nothing was applied. Look at the case again.";
        return answer(StatusCode::CONFLICT, &json!({"error": "case_conflict", "message": words}));
    }
    failed(&caller.draft, Some(sent.document), &fail)
}

/// Saves the case, and then puts its values into the document. These are two records, so the second step can fail alone.
async fn save_case(caller: &Call, body: &Bytes) -> Response {
    let sent = match admitted(caller, body) {
        Ok(sent) => sent,
        Err(response) => return *response,
    };
    let draft = &caller.draft;
    let problems = draft.contract.check_proceeding(&sent.case).err().unwrap_or_default();
    if !problems.is_empty() {
        return refused(caller, &sent, &problems, true);
    }
    let Some(mut form) = sent.case_form(&[], None) else { return bad() };
    if form.saved.is_none() && !draft.once.spend(&form.once) {
        let words = "This case was already saved. Discard the changes, then choose the case from the list.";
        return answer(StatusCode::CONFLICT, &json!({"error": "repeated", "message": words}));
    }
    let saved = match case::save(caller.reach(), sent.control("owner"), &form).await {
        Ok(saved) => saved,
        Err(fail) if fail.is("conflict") => {
            let words = "Someone changed this case after you opened it. Nothing was saved. Discard your changes to see the newer case.";
            return answer(StatusCode::CONFLICT, &json!({"error": "case_conflict", "message": words}));
        }
        Err(fail) => return failed(draft, None, &fail),
    };
    match change(caller, &sent, Some(&saved)).await {
        Ok(done) => answer(StatusCode::OK, &done),
        Err(fail) => {
            // The next Save case must change this case and not make a second one.
            form.saved = Some(saved);
            let (status, words) = fail.explain(draft, Some(sent.document));
            let words = if fail.unsure() {
                "The case is saved. Linchpin cannot confirm that its values are in this document. Open the document again to look.".to_owned()
            } else if fail.is("refused") {
                format!("The case is saved, but its values are not in this document. {words}")
            } else {
                "The case is saved, but its values are not in this document. Try Save case again.".to_owned()
            };
            answer(status, &json!({"error": fail.code(), "message": words, "case_fields": caller.reach().fields(sent.document, &form)}))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_name_is_safe_on_every_system() {
        assert_eq!(file_name("Notice of Motion - A v. B"), "Notice of Motion - A v. B");
        assert_eq!(file_name("../a\\b:\"c\"\r\n<d>"), "a b c d");
        assert_eq!(file_name(" ... "), "Document");
        assert_eq!(file_name("Zoë شركة"), "Zoë شركة");
        assert_eq!(file_name(&"x".repeat(500)).len(), 120);
        assert_eq!(disposition("Zoë.docx"), "attachment; filename=\"Zo_.docx\"; filename*=UTF-8''Zo%C3%AB.docx");
    }

    #[test]
    fn only_a_browser_that_takes_brotli_gets_it() {
        let ask = |text: &str| accepts_brotli(&HeaderMap::from_iter([(header::ACCEPT_ENCODING, HeaderValue::from_str(text).unwrap())]));
        assert!(ask("gzip, deflate, br, zstd") && ask("br;q=0.5"));
        assert!(!ask("gzip") && !ask("br;q=0") && !ask("brotli"));
        assert!(!accepts_brotli(&HeaderMap::new()));
    }
}
