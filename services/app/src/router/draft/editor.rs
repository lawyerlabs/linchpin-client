//! The editor page, its files, and the calls of its script.
//!
//! `assets/draft-editor.js` is the script of this page. It opens, saves and applies through
//! `/app/draft/api/`. Each call names the person who opened the page, so a second person who signs
//! in to the same browser gets nothing from an open tab.

use super::super::plugin_pages::Client;
use super::super::ui::{Button, ENTER};
use super::super::{AppState, AuthError, api_error, exact_origin, host_ok, html_escape, media_type_is, misdirected, page, session_cookie};
use super::form::{self, Entered, Step, View};
use super::research::{self, Source, sources};
use super::{Draft, EXPIRED, Fail, Page, Staff, Stop, access, call, call_raw, delegate, hidden, titled, valid_id, when};
use crate::draft::DraftState;
use axum::{
    Form,
    body::{Body, Bytes},
    extract::{Path, State},
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use linchpin_draft_contract::{Document, Values};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, sync::Arc};

const SCRIPT: &str = include_str!("../../../assets/draft-editor.js");
const FORM_SCRIPT: &str = include_str!("../../../assets/draft-form.js");
const PERSON: &str = "x-linchpin-person";

/// One document with its values and its Word file.
#[derive(Deserialize)]
pub(super) struct OpenDocument {
    pub document: Draft,
    proceeding: Values,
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
    Ok(editor_page(staff, &open?, None, research))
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
    Ok(editor_page(&staff, &open, Some(body.version), research))
}

/// The document, with the text and values of an earlier version if one is named.
async fn with_version(draft: &Arc<DraftState>, token: &str, id: &str, version: Option<u64>) -> Result<OpenDocument, Fail> {
    let mut open: OpenDocument = call(draft, token, "documents/read", &json!({"id": id})).await?;
    if let Some(version) = version {
        let old: OpenVersion = call(draft, token, "documents/versions/read", &json!({"id": id, "version": version})).await?;
        open = OpenDocument {
            document: open.document,
            proceeding: old.proceeding,
            details: old.details,
            kept: old.kept,
            sources: old.sources,
            docx: old.docx,
        };
    }
    Ok(open)
}

/// The HTML of both panels.
struct Panels {
    shared: String,
    details: String,
}

fn panels(draft: &DraftState, document: Option<&Document>, entered: &Entered, focus: Option<&str>, read_only: bool) -> Panels {
    let Some(document) = document else {
        let words = "<p>This version of Linchpin does not have the fields of this document. You can still edit and download its text.</p>".to_owned();
        return Panels { shared: words.clone(), details: words };
    };
    let (contract, template) = (&draft.contract, &document.template);
    let checked = form::check(contract, template, entered);
    let view = View { contract, template: Some(template), entered, problems: &checked.problems, resolved: Some(&checked.resolved), focus, read_only };
    Panels {
        shared: format!("<p class=\"muted\">These values change this document only. The saved proceeding stays the same.</p>{}", view.shared()),
        details: format!(
            "{}{}{}{}",
            form::problem_summary(contract, Some(template), &checked.problems),
            view.missing(),
            view.details(),
            view.paragraphs()
        ),
    }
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

fn editor_page(staff: &Staff, open: &OpenDocument, version: Option<u64>, research: bool) -> Response {
    let draft = &staff.draft;
    let document = &open.document;
    let read_only = !staff.active || version.is_some();
    let kind = document.kind(draft);
    let name = document.name(draft);
    let panels = panels(draft, document.document(draft), &open.entered(), None, read_only);
    let (js, wasm) = draft.editor.as_ref().map(|e| (e.js.as_str(), e.wasm.as_str())).unwrap_or_default();
    let number = version.map(|v| v.to_string()).unwrap_or_default();
    let state = match version {
        Some(version) => format!("Version {version}. You can read it. Open the document to change it."),
        None if !staff.active => EXPIRED.to_owned(),
        None => format!("Saved {}", when(&document.updated)),
    };
    let edit = if read_only {
        String::new()
    } else {
        format!(
            "{apply_details} {save}",
            apply_details = Button::main("Apply details").id("draft-apply").disabled(true),
            save = Button::soft("Save").id("draft-save").disabled(true)
        )
    };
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
    let main = format!(
        "<div id=\"draft-editor\" data-person=\"{person}\" data-id=\"{id}\" data-revision=\"{revision}\" data-version=\"{number}\" data-read-only=\"{read_only}\" data-js=\"{js}\" data-wasm=\"{wasm}\">\
         <form id=\"draft-word\" method=\"post\" action=\"/app/draft/download\">{id_field}{revision_field}{name_field}</form>\
         <form id=\"draft-version\" method=\"post\" action=\"/app/draft/version\" target=\"_blank\">{id_field}</form>\
         <form id=\"draft-reopen\" method=\"post\" action=\"/app/draft/open\">{id_field}</form>\
         <section id=\"draft-locked\" class=\"product-preview-content\" hidden><h1>Sign in again</h1>\
         <p>Your session ended. Your work is not saved. It is still in this tab. Do not close the tab.</p>\
         <p><a href=\"/login?next=/app/draft\" target=\"_blank\" rel=\"noopener\">Sign in on a new tab</a></p>\
         <p>Then come back here. Sign in as the same person.</p>\
         <p>{i_signed_in}</p><p id=\"draft-locked-state\" role=\"status\"></p></section>\
         <form id=\"draft-fields\" autocomplete=\"off\" novalidate>{ENTER}{id_field}{template_field}{template_version_field}\
         <div class=\"product-grid\" data-workspace-name=\"Workspace\">\
         <section class=\"product-panel product-workspace\" data-panel-name=\"Workspace\" aria-label=\"Workspace\" data-product-tabs=\"draft-workspace\"><h2>Workspace</h2>\
         <details open data-product-tab><summary>Shared details</summary><div id=\"draft-shared\">{shared}</div></details>\
         <details data-product-tab data-panel-id=\"outline\"><summary>Outline</summary><div id=\"draft-outline\"><p id=\"draft-outline-state\" role=\"status\">The outline needs the editor.</p>\
         <ul id=\"draft-headings\" class=\"draft-outline\"></ul></div></details></section>\
         <section class=\"product-preview\" aria-label=\"Document\">\
         <header class=\"product-taskbar\"><div><h1>{title}</h1><p>{kind}{incomplete}</p><p id=\"draft-state\" role=\"status\">{state}</p>\
         <p class=\"draft-keys\">Keyboard: F6 goes from the document to the panels. Shift+F6 goes to these buttons.</p></div><div class=\"draft-actions\">{edit}{files}</div></header>\
         <div id=\"draft-message\" class=\"message\" data-tone=\"warn\" role=\"alert\" tabindex=\"-1\" hidden></div>\
         <div id=\"draft-unapplied\" class=\"message\" data-tone=\"warn\" hidden><p><strong>You changed details that are not in the document yet.</strong> Apply puts them in. It also clears the Undo history.</p>\
         <p>Apply does not correct text that you wrote or changed. Check the names and dates in that text.</p>\
         <p>{undo_the_changes_to_the_deta}</p></div>\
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
         <section class=\"product-panel product-tools\" data-panel-name=\"Document details\" data-short-name=\"Details\" aria-label=\"Document details\" data-product-tabs=\"draft-tools\"><h2>Document details</h2>\
         <details open data-product-tab><summary>Details</summary><div id=\"draft-details\">{details}</div><div id=\"draft-sources\">{sources}</div></details>\
         <details data-product-tab><summary>Versions</summary><div id=\"draft-versions\">{versions}</div></details>{research}\
         <details data-product-tab><summary>Ask Assistant</summary><p>Ask Assistant is not available yet. Nothing from this document goes to an assistant.</p></details></section>\
         </div></form></div><script type=\"module\" src=\"/app/draft/page.js\"></script>",
        person = person_tag(&staff.person),
        id = html_escape(&document.id),
        revision = document.revision,
        id_field = hidden("id", &document.id),
        revision_field = hidden("revision", &document.revision.to_string()),
        name_field = hidden("name", &name),
        template_field = hidden("template", &document.template),
        template_version_field = hidden("template_version", &document.template_version.to_string()),
        shared = panels.shared,
        details = panels.details,
        sources = sources(&open.sources),
        research = if research && staff.active { research::TAB } else { "" },
        versions = versions(&document.versions, &document.saved, read_only),
        title = html_escape(titled(&document.title)),
        kind = html_escape(&kind),
        incomplete = if document.incomplete {
            " <strong id=\"draft-incomplete\">Incomplete</strong>"
        } else {
            " <strong id=\"draft-incomplete\" hidden>Incomplete</strong>"
        },
        state = html_escape(&state),
        i_signed_in = Button::main("I signed in").id("draft-unlock"),
        undo_the_changes_to_the_deta = Button::soft("Undo the changes to the details").id("draft-discard"),
        i_checked_the_paragraphs = Button::soft("I checked the paragraphs").id("draft-checked"),
        save_my_text_as_a_new_docume = Button::soft("Save my text as a new document").id("draft-copy"),
        open_the_newer_version_and_l = Button::danger("Open the newer version and lose my changes").id("draft-newer")
    );
    page(StatusCode::OK, "Draft", "draft-item", &staff.shell, &main)
}

// ── files ────────────────────────────────────────────────────────────────────

pub(super) async fn script(State(s): State<AppState>, headers: HeaderMap) -> Response {
    javascript(&s, &headers, SCRIPT)
}

pub(super) async fn form_script(State(s): State<AppState>, headers: HeaderMap) -> Response {
    javascript(&s, &headers, FORM_SCRIPT)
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
fn file_name(title: &str) -> String {
    const CHARS: usize = 120;
    let safe: String = title.chars().map(|c| if c.is_alphanumeric() || " -_.,()'&".contains(c) { c } else { ' ' }).collect();
    let short: String = safe.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(CHARS).collect();
    let short = short.trim_matches([' ', '.']);
    if short.is_empty() { "Document".to_owned() } else { short.to_owned() }
}

fn disposition(name: &str) -> String {
    let plain: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || " -_.,()'&".contains(c) { c } else { '_' }).collect();
    let mut full = String::new();
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.".contains(&byte) { full.push(char::from(byte)) } else { full += &format!("%{byte:02X}") }
    }
    format!("attachment; filename=\"{plain}\"; filename*=UTF-8''{full}")
}

// ── calls of the script ──────────────────────────────────────────────────────

fn answer(status: StatusCode, body: &Value) -> Response {
    let headers = [(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "no-store"), (header::X_CONTENT_TYPE_OPTIONS, "nosniff")];
    (status, headers, body.to_string()).into_response()
}

fn failed(draft: &DraftState, document: Option<&Document>, fail: &Fail) -> Response {
    let (status, words) = fail.explain(draft, document);
    answer(status, &json!({"error": fail.code(), "message": words}))
}

/// An admitted call.
struct Call {
    draft: Arc<DraftState>,
    token: String,
    person: String,
    plugins: Option<Client>,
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
    Ok(Call { draft, token, person, plugins: Client::new(s, session) })
}

pub(super) async fn api(State(s): State<AppState>, Path(name): Path<String>, headers: HeaderMap, body: Bytes) -> Response {
    let form = matches!(name.as_str(), "panels" | "apply");
    if !media_type_is(&headers, if form { "application/x-www-form-urlencoded" } else { "application/json" }) {
        return api_error(StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported_media_type");
    }
    let caller = match admit(&s, &headers).await {
        Ok(caller) => caller,
        Err(response) => return *response,
    };
    // These calls need no change here. The service checks each field.
    let path = match name.as_str() {
        "person" => return answer(StatusCode::OK, &json!({})),
        "open" => return open_document(&caller, &body).await,
        "panels" => return update_panels(&caller, &body).await,
        "apply" => return apply(&caller, &body).await,
        "save" => return save(&caller, body).await,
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

/// Reads the research plugins, or sends the typed words to one of them.
async fn research_call(caller: &Call, run: bool, body: &Bytes) -> Response {
    let Some(plugins) = &caller.plugins else { return api_error(StatusCode::NOT_FOUND, "not_found") };
    // Only the Draft service knows who has access and if the licence is active.
    match access(&caller.draft, &caller.token, &caller.person).await {
        Ok(access) if access.licence_active => {}
        Ok(_) => return answer(StatusCode::FORBIDDEN, &json!({"error": "licence_inactive", "message": EXPIRED})),
        Err(fail) => return failed(&caller.draft, None, &fail),
    }
    if !run {
        return answer(StatusCode::OK, &json!({"html": research::pane(plugins).await}));
    }
    match serde_json::from_slice(body) {
        Ok(search) => answer(StatusCode::OK, &research::search(plugins, &search).await),
        Err(_) => api_error(StatusCode::BAD_REQUEST, "invalid_input"),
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
    let panels = panels(draft, document.document(draft), &open.entered(), None, wanted.read_only);
    answer(
        StatusCode::OK,
        &json!({
            "revision": document.revision, "updated": document.updated, "title": titled(&document.title), "incomplete": document.incomplete,
            "name": file_name(&document.name(draft)), "docx": open.docx,
            "shared": panels.shared, "details": panels.details, "sources": sources(&open.sources), "versions": versions(&document.versions, &document.saved, wanted.read_only),
        }),
    )
}

const CONTROLS: [&str; 6] = ["id", "revision", "template", "template_version", "do", "focus"];

/// The document type and the submitted fields. `None` for a form that the page does not make.
fn submitted<'a>(draft: &'a DraftState, body: &Bytes) -> Option<(&'a Document, form::Submitted)> {
    let pairs: Vec<(String, String)> = url::form_urlencoded::parse(body).into_owned().collect();
    let find = |name: &str| pairs.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str());
    let document = draft.release.document(find("template")?, find("template_version")?.parse().ok()?)?;
    let sent = form::read(pairs, &draft.contract, Some(&document.template), &CONTROLS)?;
    Some((document, sent))
}

/// Shows the panels again after an answer changed, or after a button in a list.
async fn update_panels(caller: &Call, body: &Bytes) -> Response {
    let draft = &caller.draft;
    let bad = || api_error(StatusCode::BAD_REQUEST, "invalid_input");
    let Some((document, mut sent)) = submitted(draft, body) else { return bad() };
    let Some(step) = sent.controls.get("do").and_then(|step| Step::parse(step)) else { return bad() };
    let Some(focus) = sent.entered.step(&step, &draft.contract, Some(&document.template)) else { return bad() };
    sent.entered.compact();
    let focus = focus.or_else(|| sent.controls.get("focus").filter(|f| !f.is_empty()).cloned());
    let panels = panels(draft, Some(document), &sent.entered, focus.as_deref(), false);
    answer(StatusCode::OK, &json!({"shared": panels.shared, "details": panels.details}))
}

/// Puts both panels into the saved document, as one new revision.
async fn apply(caller: &Call, body: &Bytes) -> Response {
    #[derive(Deserialize)]
    struct Applied {
        revision: u64,
        disconnected: Vec<form::Disconnected>,
    }
    let draft = &caller.draft;
    let bad = || api_error(StatusCode::BAD_REQUEST, "invalid_input");
    let Some((document, mut sent)) = submitted(draft, body) else { return bad() };
    let Some(revision) = sent.controls.get("revision").and_then(|r| r.parse::<u64>().ok()) else { return bad() };
    let Some(id) = sent.controls.get("id").filter(|id| valid_id(id)).cloned() else { return bad() };
    sent.entered.compact();
    let checked = form::check(&draft.contract, &document.template, &sent.entered);
    if let Some(first) = checked.problems.first() {
        let shared = draft.contract.shared(first.field.split('.').next().unwrap_or_default()).is_some();
        let (panel, prefix, words) = if shared { ("draft-workspace", "p.", "Shared details") } else { ("draft-tools", "d.", "Document details") };
        let panels = panels(draft, Some(document), &sent.entered, None, false);
        let label = form::label(&draft.contract, Some(&document.template), &first.field);
        return answer(
            StatusCode::UNPROCESSABLE_ENTITY,
            &json!({
                "error": "values", "message": format!("Nothing was applied. {words}, {label}: {}", form::problem_text(first)),
                "panel": panel, "field": format!("f-{prefix}{}", first.field), "shared": panels.shared, "details": panels.details,
            }),
        );
    }
    let entered = sent.entered;
    let request = json!({"id": id, "revision": revision, "proceeding": entered.proceeding, "details": entered.details, "kept": entered.kept});
    match call::<Applied>(draft, &caller.token, "documents/apply", &request).await {
        Ok(done) => {
            let check = form::disconnected_list(&draft.contract, &document.template, &done.disconnected);
            answer(StatusCode::OK, &json!({"revision": done.revision, "check": check}))
        }
        Err(fail) => failed(draft, Some(document), &fail),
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
