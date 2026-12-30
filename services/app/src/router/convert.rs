//! Convert: the workspace, its browser module, and the request that changes one file to text.
//!
//! `POST /app/convert/api/files`: the body is one file, the answer is its text.
//! The answer goes only to the request that sent the file. There is no address for a result, so no
//! other session can ask for one. The file name stays in the browser.

use super::icons::{Icon, Tone, icon, state_html};
use super::ui::{Button, Message};
use super::{
    AppState, JAVASCRIPT, MODULE_BOOT_JS, NOSNIFF, PAGE_WORKER, PAGE_WORKER_CLIENT, Shell, api_error, exact_origin, gate, host_ok, identity,
    media_type_is, misdirected, missing, module_file, module_script, navigation, page, session_tag,
};
use crate::convert::{Converted, MAX_FILE_BYTES, Refusal};
use axum::{
    Json, Router,
    body::Body,
    extract::State,
    http::{HeaderMap, StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use std::time::Instant;

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/app/convert", get(frame))
        .route("/app/convert/boot.js", get(asset))
        .route("/app/convert/worker-client.js", get(asset))
        .route("/app/convert/page-worker.js", get(asset))
        .route("/app/convert/convert.js", get(asset))
        .route("/app/convert/convert_bg.wasm", get(asset))
        .route("/app/convert/api/files", post(convert))
}

// ── the workspace ────────────────────────────────────────────────────────────

async fn frame(State(s): State<AppState>, headers: HeaderMap) -> Response {
    let (token, _) = match gate(&s, &headers).await {
        Ok(identity) => identity,
        Err(r) => return *r,
    };
    let shell = Shell::read(&s).await.signed_in(&token);
    let main = if s.convert.is_some() { workspace() } else { "<h1>Convert</h1><p>Convert is not set up on this server.</p>".to_owned() };
    navigation(page(StatusCode::OK, "Convert", "convert", &shell, &main), &headers, &session_tag(&token))
}

/// The module files are public, as those of Sign and Share are.
async fn asset(State(s): State<AppState>, headers: HeaderMap, uri: Uri) -> Response {
    if !host_ok(&headers, &s.expected_hostname) {
        return misdirected();
    }
    let Some(convert) = &s.convert else { return missing(&Shell::guest()) };
    match uri.path() {
        "/app/convert/boot.js" => module_script(MODULE_BOOT_JS),
        "/app/convert/worker-client.js" => module_script(PAGE_WORKER_CLIENT),
        "/app/convert/page-worker.js" => module_script(PAGE_WORKER),
        "/app/convert/convert.js" => module_file(&headers, JAVASCRIPT, &convert.module.js),
        _ => module_file(&headers, "application/wasm", &convert.module.wasm),
    }
}

/// The header of a result, and the messages below it. The PDF view and the Word view each have one.
fn result_head(view: &str) -> String {
    let id = |part: &str| format!("{view}-{part}");
    format!(
        "<header class=\"product-taskbar\"><div><h1 id=\"{name}\" tabindex=\"-1\"></h1><p id=\"{count}\"></p></div>\
         <div class=\"product-actions\">{again} {copy} {download}</div></header>\
         <div class=\"product-preview-content\"><div id=\"{note}\" role=\"status\"></div><div id=\"{done}\" role=\"status\"></div>",
        name = id("name"),
        count = id("count"),
        note = id("note"),
        done = id("done"),
        again = Button::quiet("New file").id(&id("again")),
        copy = Button::soft("Copy all text").short("Copy all").id(&id("copy")),
        download = Button::main("Download text").short("Download").id(&id("download")),
    )
}

/// The label of each state of a page. The words are those of the module.
fn states() -> [(&'static str, &'static str, Icon, Tone); 3] {
    [
        ("text", "Text from the file", Icon::Check, Tone::Good),
        ("check", "Check this page", Icon::Warn, Tone::Warn),
        ("not_read", "Not read", Icon::Cross, Tone::Bad),
    ]
}

/// The parts that the module copies: messages, states, rows of the list and small actions.
fn parts() -> String {
    let messages = [Message::info(""), Message::good(""), Message::warn(""), Message::bad("")].map(|message| message.to_string()).concat();
    let states: String = states()
        .into_iter()
        .map(|(key, words, which, tone)| {
            let content = format!("{}<span class=\"grow\"><span data-name></span><small>{words}</small></span>", icon(which));
            let row = Button::frame("row", &content).attr("aria-pressed", "false");
            format!("<span data-state=\"{key}\">{}</span><li data-row=\"{key}\">{row}</li>", state_html(words, which, tone))
        })
        .collect();
    format!(
        "<template id=\"convert-parts\">{messages}{states}{open}\
         <a href=\"/login?next=/app/\" target=\"_blank\" rel=\"noopener\" data-sign-in>Sign in</a></template>",
        open = Button::link("Open page").attr("data-open-page", "")
    )
}

/// The page contract for `/app/convert`. Element IDs are the contract with the browser module.
pub(super) fn workspace() -> String {
    format!(
        "<h1>Convert</h1>\
         <p id=\"convert-needs-js\" role=\"status\">Loading Convert…</p>\
         <noscript><p>Convert needs JavaScript and WebAssembly. Turn them on to continue.</p></noscript>\
         <div id=\"convert-app\" hidden>{start}{pdf}{word}{ask}{parts}</div>\
         <script type=\"module\" src=\"/app/convert/boot.js\"></script>",
        start = start_view(),
        pdf = pdf_view(),
        word = word_view(),
        ask = ask_dialog(),
        parts = parts()
    )
}

fn word_view() -> String {
    format!(
        "<section id=\"convert-word\" hidden><div class=\"product-grid\"><section class=\"product-preview\" aria-label=\"Result\">{}\
         <div id=\"convert-word-text\" class=\"document-text\"></div></div></section></div></section>",
        result_head("convert-word")
    )
}

fn ask_dialog() -> String {
    format!(
        "<dialog id=\"convert-ask\" class=\"ask-dialog\" aria-labelledby=\"convert-ask-heading\"><h2 id=\"convert-ask-heading\">Leave this text?</h2>\
         <p>You did not download it, and Linchpin does not keep it. To get it again, you must convert the file again.</p>\
         <div class=\"product-actions\">{} {}</div></dialog>",
        Button::soft("Stay here").id("convert-ask-stay"),
        Button::danger("Leave").id("convert-ask-leave")
    )
}

fn start_view() -> String {
    format!(
        "<section id=\"convert-start\"><div class=\"product-grid\"><section class=\"product-preview\" aria-label=\"Convert\">\
         <header class=\"product-taskbar\"><div><h1>Convert</h1><p>Get the text from a document</p></div>\
         <div class=\"product-actions\">{go}</div></header>\
         <div class=\"product-preview-content\"><div id=\"convert-problem\" tabindex=\"-1\"></div>\
         <div id=\"convert-choose\"><ul id=\"convert-file\" class=\"rows\" hidden><li class=\"row\">{document}\
         <span class=\"grow\"><span id=\"convert-file-name\"></span><small id=\"convert-file-size\"></small></span>{remove}</li></ul>\
         <label id=\"convert-drop\" class=\"sign-drop-zone\" for=\"convert-input\"><span><span id=\"convert-drop-words\" class=\"sign-drop-link\">Choose a file</span><span class=\"sign-drop-hint\">, or drop one here</span></span>\
         <input type=\"file\" id=\"convert-input\" class=\"visually-hidden\" aria-describedby=\"convert-limits\" \
         accept=\".pdf,.docx,application/pdf,application/vnd.openxmlformats-officedocument.wordprocessingml.document\"></label>\
         <p id=\"convert-limits\" class=\"muted\">PDF or Word (.docx), up to 32 MB and 200 pages. Linchpin does not read scans or pictures yet.</p>\
         <section class=\"card\" aria-labelledby=\"convert-before\"><h2 id=\"convert-before\">Before you start</h2><ul>\
         <li>Your firm's server reads the file. The file does not go to an outside service.</li>\
         <li>The text is not redacted. It can contain names and private details.</li>\
         <li>Linchpin does not keep the file or the text. Download the text before you close this tab.</li></ul></section></div>\
         <div id=\"convert-waiting\" hidden><h2 id=\"convert-waiting-name\" tabindex=\"-1\"></h2>\
         <progress aria-labelledby=\"convert-waiting-name\"></progress>\
         <p>Your firm's server gets the file and reads it. You can use Linchpin in this tab while you wait. If you close the tab, you must start again.</p>\
         <p id=\"convert-waiting-note\" role=\"status\"></p><p>{cancel}</p></div>\
         </div></section></div></section>",
        go = Button::main("Convert").id("convert-go").disabled(true),
        document = icon(Icon::Document),
        remove = Button::icon(Icon::Cross, "Remove this file").id("convert-remove"),
        cancel = Button::soft("Cancel").id("convert-cancel"),
    )
}

fn pdf_view() -> String {
    format!(
        "<section id=\"convert-pdf\" hidden><div class=\"product-grid\">\
         <section class=\"product-panel product-workspace\" data-panel-name=\"Pages\" data-short-name=\"Pages\" aria-label=\"Pages\" data-product-tabs=\"convert-pages\"><h2>Pages</h2>\
         <details open data-product-tab><summary>Pages</summary><p id=\"convert-page-words\" class=\"muted\"></p><p>{next_check}</p>\
         <ul id=\"convert-page-list\" class=\"rows\" aria-label=\"Pages\"></ul></details></section>\
         <section class=\"product-preview\" aria-label=\"Original\">{head}\
         <div class=\"pager\">{prev}<p role=\"status\"><span id=\"convert-page-label\"></span><span id=\"convert-page-spoken\" class=\"visually-hidden\"></span></p>{next}\
         {smaller}<span id=\"convert-zoom\" role=\"status\">100%</span>{larger}</div>\
         <p id=\"convert-no-picture\" class=\"muted\" role=\"status\" hidden></p>\
         <div id=\"convert-original\" role=\"region\" aria-label=\"Original page\" tabindex=\"0\" hidden><canvas id=\"convert-page\" class=\"sign-page\" role=\"img\"></canvas></div>\
         </div></section>\
         <section class=\"product-panel product-tools\" data-short-name=\"Text\" data-starts-open aria-label=\"Text\" data-product-tabs=\"convert-tools\"><h2>Text</h2>\
         <details open data-product-tab><summary>Text</summary>\
         <div class=\"section-head\"><h3 id=\"convert-text-heading\" class=\"section-name\"></h3><span id=\"convert-text-state\"></span></div>\
         <div id=\"convert-text-notes\"></div><div class=\"product-actions\">{copy_page} {original}</div><div id=\"convert-text\" class=\"document-text\"></div></details></section>\
         </div></section>",
        next_check = Button::soft("Next page to check").id("convert-next-check"),
        head = result_head("convert-pdf"),
        prev = Button::icon(Icon::Back, "Previous page").id("convert-prev"),
        next = Button::icon(Icon::Next, "Next page").id("convert-next"),
        smaller = Button::icon(Icon::Minus, "Smaller").id("convert-smaller"),
        larger = Button::icon(Icon::Plus, "Larger").id("convert-larger"),
        copy_page = Button::soft("Copy page").id("convert-copy-page"),
        // Only a phone shows it: there the text and the original page take turns.
        original = Button::quiet("Show original").id("convert-show-original"),
    )
}

/// The workspace as the module fills it, for the catalog, with synthetic text. Only markup of this file goes in.
#[cfg(any(test, feature = "catalog"))]
pub(super) fn example(view: &str) -> String {
    /// Changes the element with this ID: it is not hidden or disabled any more, and it gets `content`.
    fn fill(html: &mut String, id: &str, content: &str) {
        let Some(at) = html.find(&format!(" id=\"{id}\"")) else { return };
        let Some(end) = html[at..].find('>').map(|end| at + end) else { return };
        let tag = html[at..end].replace(" hidden", "").replace(" disabled", "");
        html.replace_range(at..=end, &format!("{tag}>{content}"));
    }
    let mut html = workspace();
    let mut set = |id: &str, content: &str| fill(&mut html, id, content);
    set("convert-app", "");
    let name = "Lease, 210 Mill Street.pdf";
    let incomplete =
        "<p>Page 3 was not read. The download has a mark in its place. The text is not redacted. It can contain names and private details.</p>";
    match view {
        "convert" => {}
        "convert-waiting" => {
            set("convert-waiting-name", &format!("Reading {name}"));
            set("convert-waiting", "");
            html = html.replace(" id=\"convert-choose\"", " id=\"convert-choose\" hidden").replace(" id=\"convert-go\"", " id=\"convert-go\" hidden");
        }
        "convert-problem" => {
            let words = "<strong>This file is a scan</strong><p>It has no typed text, and Linchpin does not read scans yet. PDF and Word files with typed text work.</p>";
            set("convert-problem", &Message::bad(words).to_string());
        }
        "convert-pdf" => {
            let row = |(page, (_, words, which, _)): (usize, (&str, &str, Icon, Tone))| {
                let content = format!("{}<span class=\"grow\"><span>Page {page}</span><small>{words}</small></span>", icon(which));
                format!("<li>{}</li>", Button::frame("row", &content).attr("aria-pressed", if page == 2 { "true" } else { "false" }))
            };
            let list: String = (1..).zip(states()).map(row).collect();
            let open = Button::link("Open page 3").to_string();
            set("convert-pdf", "");
            set("convert-pdf-name", name);
            set("convert-pdf-count", "3 pages");
            set("convert-pdf-note", &Message::warn(&format!("{incomplete}{open}")).to_string());
            set("convert-page-words", "2 pages to check");
            set("convert-page-list", &list);
            set("convert-page-label", "Page 2 of 3");
            set("convert-original", "");
            set("convert-text-heading", "Page 2");
            set("convert-text-state", &state_html("Check this page", Icon::Warn, Tone::Warn));
            set("convert-text-notes", &Message::warn("<p>Page 2 has a picture that was not read. Compare with the original.</p>").to_string());
            set(
                "convert-text",
                "## 4. Rent\n\nThe tenant pays 2,150.00 dollars on the first day of each month. The first payment is due on March 1, 2027.\n\n## 5. Repairs\n\nThe landlord keeps the unit in a good state of repair.",
            );
        }
        "convert-word" => {
            set("convert-word", "");
            set("convert-word-name", "Retainer agreement.docx");
            set("convert-word-count", "Word file. It has no page pictures.");
            set("convert-word-note", &Message::info("<p>The text is not redacted. It can contain names and private details.</p>").to_string());
            set(
                "convert-word-text",
                "# Retainer agreement\n\nThis agreement is between Example Law and Quinn Reyes.\n\n1. The firm acts for the client in the matter of 210 Mill Street.\n2. The client pays a retainer of 3,000.00 dollars.",
            );
        }
        _ => {
            set("convert-file", "");
            set("convert-file-name", name);
            set("convert-file-size", "2.3 MB");
            set("convert-go", "");
            html = html.replace("Choose a file</span>", "Choose a different file</span>");
        }
    }
    if view != "convert-pdf" && view != "convert-word" {
        return html;
    }
    if view == "convert-pdf" {
        // The module gives these words to the button of an incomplete text.
        let main = |words, short| Button::main(words).short(short).id("convert-pdf-download").to_string();
        html = html.replace(&main("Download text", "Download"), &main("Download 2 of 3 pages", "Download 2 of 3"));
    }
    html.replace("<section id=\"convert-start\">", "<section id=\"convert-start\" hidden>")
}

// ── the request ──────────────────────────────────────────────────────────────

/// The session check of [`identity`], with an answer for a script instead of a page.
async fn signed_in(s: &AppState, headers: &HeaderMap) -> Result<String, Box<Response>> {
    let (status, code) = match identity(s, headers).await {
        Ok((_, user, _)) => return Ok(user),
        Err(refused) => match refused.status() {
            StatusCode::MISDIRECTED_REQUEST => return Err(refused),
            StatusCode::UNAUTHORIZED => (StatusCode::UNAUTHORIZED, "signed_out"),
            StatusCode::FORBIDDEN => (StatusCode::FORBIDDEN, "not_permitted"),
            _ => (StatusCode::SERVICE_UNAVAILABLE, "disconnected"),
        },
    };
    Err(Box::new(api_error(status, code)))
}

async fn convert(State(s): State<AppState>, headers: HeaderMap, body: Body) -> Response {
    answer(&s, &headers, body).await.unwrap_or_else(|refused| *refused)
}

async fn answer(s: &AppState, headers: &HeaderMap, body: Body) -> Result<Response, Box<Response>> {
    let error = |status, code| Box::new(api_error(status, code));
    let user = signed_in(s, headers).await?;
    if !exact_origin(headers, &s.expected_hostname) {
        return Err(error(StatusCode::FORBIDDEN, "forbidden_origin"));
    }
    let Some(convert) = s.convert.clone() else { return Err(error(StatusCode::NOT_FOUND, "not_set_up")) };
    if !media_type_is(headers, "application/octet-stream") {
        return Err(error(StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported_media_type"));
    }
    let place = convert.place().ok_or_else(|| refused(Refusal::Busy))?;
    let Ok(file) = tokio::time::timeout(convert.upload_limit(), super::bounded(body, MAX_FILE_BYTES)).await else {
        return Err(error(StatusCode::REQUEST_TIMEOUT, "upload_timed_out"));
    };
    let started = Instant::now();
    let result = convert.run(&place, file?).await;
    // The only record of a conversion. It has no person, no file name and no text.
    log::info!("convert: {} in {} ms", outcome(&result), started.elapsed().as_millis());
    let converted = result.map_err(refused)?;
    // The person can sign out, or lose access, during the work.
    if signed_in(s, headers).await? != user {
        return Err(error(StatusCode::UNAUTHORIZED, "signed_out"));
    }
    Ok(([(header::CACHE_CONTROL, "no-store"), (NOSNIFF, "nosniff")], Json(converted)).into_response())
}

fn outcome(result: &Result<Converted, Refusal>) -> String {
    match result {
        Ok(done) => format!("{} pages={} complete={}", done.kind, done.pages.len(), done.complete),
        Err(refusal) => refusal.code().to_owned(),
    }
}

fn refused(refusal: Refusal) -> Box<Response> {
    let status = match refusal {
        Refusal::Busy => StatusCode::SERVICE_UNAVAILABLE,
        Refusal::TimedOut => StatusCode::GATEWAY_TIMEOUT,
        Refusal::Failed => StatusCode::INTERNAL_SERVER_ERROR,
        _ => StatusCode::UNPROCESSABLE_ENTITY,
    };
    Box::new(api_error(status, refusal.code()))
}
