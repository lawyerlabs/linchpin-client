//! The live catalog of the staff app's shared parts, for development only. `scripts/catalog.sh` serves it on this
//! computer. No release has it: the `catalog` feature is off, and the app has no address for it.
//!
//! Each example comes from the function or the file that the app uses, so it cannot differ from the app. The tests
//! below keep the catalog complete and stop a change of a look that nobody approved. `DESIGN.md` has the rules.
use super::icons::{Icon, Tone, counted_heading, icon, state_html};
use super::ui::{Button, Column, Editor, Message, action_label, edit_table, empty, field, table};
use super::{
    BRAND_MARK, FirmName, GEIST_MEDIUM_WOFF2, GEIST_REGULAR_WOFF2, GEIST_SEMIBOLD_WOFF2, SHELL_CSS, SHELL_JS, SIGN_WORKSPACE, Shell, page,
    settings_list, share_compose,
};
use axum::{
    Router,
    extract::Path,
    http::{HeaderValue, StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::get,
};

/// One component. Its classes are its look: `approved-look.txt` holds a mark for the style rules and the example.
struct Part {
    name: &'static str,
    rule: &'static str,
    classes: &'static [&'static str],
    example: String,
}

fn part(name: &'static str, rule: &'static str, classes: &'static [&'static str], example: String) -> Part {
    Part { name, rule, classes, example }
}

fn line(items: &[String]) -> String {
    format!("<div class=\"product-actions\">{}</div>", items.concat())
}

fn buttons() -> String {
    let looks = [Button::main as fn(&str) -> Button, Button::soft, Button::quiet, Button::danger];
    let names = ["Save and review", "Save draft", "Reset to default", "Delete share"];
    let ready: Vec<String> = looks.iter().zip(names).map(|(look, name)| look(name).to_string()).collect();
    let disabled: Vec<String> = looks.iter().zip(names).map(|(look, name)| look(name).disabled(true).to_string()).collect();
    let icons = [
        Button::icon(Icon::Back, "Previous page").to_string(),
        Button::icon(Icon::Next, "Next page").to_string(),
        Button::icon(Icon::Bin, "Delete Lease amendment").to_string(),
        Button::add("Add a row").to_string(),
        Button::icon(Icon::Minus, "Remove row 2").to_string(),
        Button::link("Lease amendment").to_string(),
        format!(
            "<label class=\"quiet-button file-button\">{}Add files<input type=\"file\" class=\"visually-hidden\" multiple></label>",
            icon(Icon::Plus)
        ),
    ];
    format!("{}<br>{}<br>{}", line(&ready), line(&disabled), line(&icons))
}

fn messages() -> String {
    [
        Message::good("Firm name saved."),
        Message::info("External Plugins is not configured for this deployment."),
        Message::warn("Linchpin cannot send sign-in emails."),
        Message::bad("The notice was not saved. Try again."),
    ]
    .map(|message| message.to_string())
    .concat()
}

fn fields() -> String {
    let row = [
        field("c-name", "Firm name", "<input id=\"c-name\" value=\"Example Law\">", ""),
        field("c-lso", "LSO number", "<input id=\"c-lso\">", "<p class=\"muted\">For example: 12345A.</p>"),
        field(
            "c-bad",
            "Email",
            "<input id=\"c-bad\" type=\"email\" aria-invalid=\"true\" aria-describedby=\"c-bad-e\" value=\"harper\">",
            &Message::bad("Enter a full email address.").id("c-bad-e").to_string(),
        ),
    ]
    .concat();
    [
        format!("<div class=\"field-row\">{row}</div>"),
        field("c-order", "Signing order", "<select id=\"c-order\"><option>All at once (parallel)</option></select>", ""),
        field("c-note", "Message to recipients (optional)", "<textarea id=\"c-note\" rows=\"3\"></textarea>", ""),
        "<fieldset><legend>Role</legend><p><label><input type=\"radio\" name=\"c-role\" checked> Staff</label></p>\
         <p><label><input type=\"radio\" name=\"c-role\"> Administrator</label></p></fieldset>\
         <p><label><input type=\"checkbox\" checked> Opens only once</label></p>"
            .to_owned(),
    ]
    .concat()
}

fn states() -> String {
    line(&[
        state_html("Draft", Icon::Draft, Tone::Plain),
        state_html("Sent", Icon::Clock, Tone::Info),
        state_html("Ready", Icon::Check, Tone::Good),
        state_html("Not confirmed", Icon::Warn, Tone::Warn),
        state_html("Expired", Icon::Calendar, Tone::Bad),
    ])
}

fn list() -> String {
    let row = |name: &str, below: &str, state: String, detail: &str| {
        let action = |which, words: &str, delete: &str| {
            format!("<a href=\"#\" class=\"row-action\"{delete} aria-label=\"{words} {name}\">{}</a>", action_label(which, words))
        };
        let actions = action(Icon::Draft, "Edit", "")
            + &action(Icon::Save, "Download", "")
            + &action(Icon::Clock, "History", "")
            + &action(Icon::Bin, "Delete", " data-delete");
        vec![format!("<a href=\"#\">{name}</a><div>{below}</div>"), "Staff".to_owned(), state, detail.to_owned(), actions]
    };
    let rows = [
        row(
            "Lease amendment, 210 Mill Street",
            "Dec 27, 2026, 1:28 PM",
            state_html("Ready to open", Icon::Check, Tone::Good),
            "Expires Dec 31, 2026",
        ),
        row(
            "Retainer agreement, Northfield Holdings",
            "Dec 16, 2026, 5:00 AM",
            state_html("Transcription failed", Icon::Cross, Tone::Bad),
            "Expires Jan 4, 2027",
        ),
    ];
    let columns = [Column::Name("Title"), Column::Fact("Role"), Column::State("State"), Column::Detail("Link"), Column::Actions("Actions")];
    format!(
        "{}<form class=\"list-filter\"><span class=\"search-box\">{}<input type=\"search\" aria-label=\"Find by title\" placeholder=\"Find by title\"></span>{}\
         <p class=\"list-sort\"><label for=\"c-sort\">Sort by</label><select id=\"c-sort\"><option>Newest first</option></select></p></form>{}",
        // A page has one h1. This one is an example.
        counted_heading("Drafts", "2", "2 drafts").replace("h1", "h3"),
        icon(Icon::Find),
        Button::soft("Find"),
        table("list-h", &columns, rows)
    ) + &editable()
}

/// A list where the fields of an item open below its row.
fn editable() -> String {
    let row = |n: usize, name: &str, number: &str, open| {
        let remove = action_label(Icon::Bin, "Remove");
        let cells = vec![
            name.to_owned(),
            number.to_owned(),
            "416-555-0100".to_owned(),
            format!("<a href=\"#\" class=\"row-action\" data-delete aria-label=\"Remove {name}\">{remove}</a>"),
        ];
        let input = format!("<input id=\"c-lawyer-{n}\" value=\"{name}\">");
        (cells, Editor { name: name.to_owned(), fields: field(&format!("c-lawyer-{n}"), "Lawyer", &input, ""), open })
    };
    let columns = [Column::Name("Name"), Column::Fact("LSO number"), Column::Detail("Telephone"), Column::Actions("Actions")];
    let rows = [row(1, "Harper Bell", "12345A", true), row(2, "Quinn Reyes", "P67890", false)];
    format!("<h3 id=\"c-lawyers\">Lawyers</h3>{}", edit_table("c-lawyers", &columns, rows))
}

fn data_table() -> String {
    use super::ui::data::{
        Column::{Number, Text},
        table,
    };
    let columns =
        [Text("Matter"), Text("Responsible lawyer"), Text("Last entry"), Number("Hours"), Number("Rate"), Number("Amount"), Number("Adjustment")];
    let rows = [
        ("Lease renewal", "Harper Bell", "Dec 18", "12.50", "240.00", "3,000.00"),
        ("Estate planning", "Quinn Reyes", "Dec 17", "4.25", "320.00", "1,360.00"),
        ("Purchase agreement", "Alexandra Montgomery", "Dec 16", "32.75", "400.00", "13,100.00"),
        ("Mediation", "Harper Bell", "Dec 15", "3.00", "240.00", "720.00"),
        ("Title review", "Quinn Reyes", "Dec 14", "1.50", "320.00", "480.00"),
        ("Contract review", "Alexandra Montgomery", "Dec 13", "2.00", "400.00", "800.00"),
        ("Refinancing", "Harper Bell", "Dec 12", "5.75", "240.00", "1,380.00"),
        ("Trust review", "Quinn Reyes", "Dec 11", "7.00", "320.00", "2,240.00"),
        ("Closing", "Harper Bell", "Dec 10", "6.25", "240.00", "1,500.00"),
    ]
    .map(|(matter, lawyer, date, hours, rate, amount)| {
        let edit = format!(r#"<input aria-label="Adjustment for {matter}" inputmode="decimal" size="8" value="0.00">"#);
        [matter.into(), lawyer.into(), date.into(), hours.into(), rate.into(), amount.into(), edit]
    });
    format!(
        r#"<h3 id="c-work">Work by matter (CAD)</h3>{}<h3>Empty</h3>{}<h3>Loading</h3>{}<h3>Error</h3>{}"#,
        table("c-work", columns, rows),
        empty("No entries for this period. Choose another period to see work."),
        Message::info("Loading entries…"),
        Message::bad("Entries could not be loaded. Check your connection and try again.")
    )
}

fn rows() -> String {
    format!(
        "<ul class=\"rows\"><li class=\"row sign-recip-row\"><span class=\"avatar\" aria-hidden=\"true\">HB</span>\
         <span class=\"grow\"><strong>Harper Bell</strong><small>harper@example.com</small></span>\
         <span class=\"row-actions\">{}</span></li><li>{}</li><li>{}</li></ul>",
        Button::icon(Icon::Bin, "Remove Harper Bell"),
        Button::frame("row", &format!("{}<span class=\"grow\">Signature</span>{}", icon(Icon::Draft), icon(Icon::Plus))),
        Button::frame("row", &format!("{}<span class=\"grow\">Date</span>{}", icon(Icon::Calendar), icon(Icon::Plus))).attr("aria-pressed", "true"),
    )
}

fn groups() -> String {
    format!(
        "{}<dl><dt>Filing destination</dt><dd>Synthetic Destination</dd><dt>Email</dt><dd>Ready</dd></dl>\
         <details class=\"reveal\"><summary class=\"quiet-button\">{}Add member</summary>{}</details>\
         <ol class=\"setup-steps\"><li><details class=\"setup-step\" open><summary><span class=\"grow\">Firm details</span>{}</summary>\
         <div class=\"setup-step-body\"><p>The fields of the step.</p></div></details></li></ol>",
        settings_list(&[("#", "Firm details", "Example Law"), ("#", "People", "Manage people and access")]),
        icon(Icon::Plus),
        field("c-member", "Name", "<input id=\"c-member\">", ""),
        state_html("Done", Icon::Check, Tone::Good)
    )
}

/// Every component. A part without an example stands in one of the screens, or a script makes it.
fn parts() -> Vec<Part> {
    vec![
        part(
            "Buttons",
            "One main button for each screen. An icon button has a name and the same words as a tooltip.",
            &["main-button", "soft-button", "quiet-button", "danger-button", "icon-button", "link-button", "file-button", "icon"],
            buttons(),
        ),
        part(
            "Assistant conversation",
            "Group each speaker with their message. Keep source links beside the answer and the question within reach.",
            &["assistant-citation", "assistant-compose", "assistant-conversation", "assistant-frame", "assistant-message", "assistant-self", "assistant-transcript"],
            super::ui::chat_message("You", "How much notice is required?")
                + &super::ui::chat_message("Assistant", "Give 30 days’ written notice. [1]")
                + r#"<a class="assistant-citation" href="chat-cited#passage">[1] Agreement · page 2</a>"#,
        ),
        part("Messages", "About the page or the last action. An empty message takes no room.", &["message"], messages()),
        part("Empty list and help text", "An empty list says so in words.", &["empty", "muted"], empty("No lawyers yet.") + "<p class=\"muted\">Help text.</p>"),
        part("Form fields", "The label is above the control. Help or an error is below it.", &["field", "field-row", "error", "sign-error"], fields()),
        part("Responsive rows", "Give related fields room according to their contents. Keep actions beside the value.", &["property-row", "compact-facts"], layout::example()),
        part("Status labels", "An icon and a word. The colour only repeats them.", &["state"], states()),
        part(
            "Lists",
            "The whole row opens the item. The state is at the right edge, before the actions. In a narrow list the details go under the name.",
            &[
                "table-scroll", "list-table", "cell-name", "cell-fact", "cell-state", "cell-detail", "cell-actions", "narrow", "row-action",
                "action-label", "row-edit", "row-editor", "list-head", "list-filter", "list-sort", "search-box",
            ],
            list(),
        ),
        part(
            "Scrollable data table",
            "Keep the first column and headings in view. Scroll to compare values or edit an adjustment.",
            &["data-frame", "data-scroll", "data-table", "data-number"],
            data_table(),
        ),
        part(
            "Rows in a panel",
            "People, files and fields are rows, not cards.",
            &["rows", "row", "grow", "avatar", "sign-recip-row", "row-actions", "section-head", "section-name", "link-settings"],
            rows(),
        ),
        part(
            "Groups, settings and facts",
            "A heading and space make a group. There is no border around it.",
            &["card", "settings-list", "status", "setup-steps", "setup-step", "setup-step-body", "step-fact", "reveal"],
            groups(),
        ),
        part(
            "Page frame",
            "The rail is on the left, or at the bottom of a phone. It is around this page.",
            &[
                "staff-shell", "app-rail", "brand", "rail-account", "rail-active", "rail-extra", "rail-group", "rail-head", "rail-label", "rail-toggle", "firm-name",
                "rail-tool", "rail-tools", "skip", "product-main", "product-rail-icon", "visually-hidden", "long-name", "short-name", "offline",
            ],
            String::new(),
        ),
        part(
            "Workspace panels",
            "An open panel has one close control. The icons of its strip open a closed one. Open the Sign and Share screens to see them.",
            &[
                "product-grid", "page-grid", "product-panel", "product-panel-heading", "product-panel-open", "product-preview",
                "product-preview-content", "product-signed-in", "product-strip", "product-tablist", "product-taskbar", "product-taskbar-panels",
                "register-panel", "product-tools", "product-workspace", "product-actions", "task-head", "share-preview-content",
            ],
            String::new(),
        ),
        part(
            "Tool strip",
            "The tools of the app and of the open item. It is on the right of this page. On a phone, a tool with a state is a bar above the menu.",
            &["activity-overlay", "activity-button", "activity-controls", "tool-strip", "tool-panel", "strip-app-tools", "strip-button", "strip-item-tools", "strip-desktop-tool", "strip-phone-tool"],
            String::new(),
        ),
        part(
            "Document pages and fields",
            "Paper stays light in dark mode. Open the Sign screen to see the drop zone.",
            &[
                "sign-drop-zone", "sign-drop-link", "sign-drop-hint", "is-dragging", "sign-page", "sign-overlay", "sign-field", "sign-field--selected", "sign-pager",
                "pager", "page-number", "page-tile", "preview-navigator",
            ],
            String::new(),
        ),
        part(
            "Document text",
            "The text of a document, with its own line breaks. It wraps and never runs. Open the Convert screens to see it in place.",
            &["document-text"],
            "<div class=\"document-text\">## 4. Rent\n\nThe tenant pays 2,150.00 dollars on the first day of each month.</div>".to_owned(),
        ),
        part("Question dialog", "The shell script makes it before unfinished work would go.", &["ask-dialog"], String::new()),
        part(
            "Home, search and recordings",
            "The lists of Home and Search, and the player of a recording.",
            &["workspace-item", "workspace-items", "search-hits", "capture-playback"],
            "<ul class=\"workspace-items\"><li><a class=\"workspace-item\" href=\"#\"><strong>Request signatures</strong><span>Prepare a document for signing</span></a></li></ul>".to_owned(),
        ),
        part(
            "Draft",
            "The list by case, the case and the fields of a document, its outline and its versions. A group says how much of it is filled in.",
            &[
                "draft-actions", "draft-buttons", "draft-case", "draft-changes", "draft-keys", "draft-kinds", "draft-list", "draft-list-groups",
                "draft-menu", "draft-missing", "draft-outline", "draft-paragraphs", "draft-research", "draft-row", "draft-versions", "list-find",
                "list-new",
            ],
            super::draft::example(),
        ),
        part("Plugin values", "Text from a plugin. It wraps and never runs.", &["plugin-value", "plugin-result"], "<p class=\"plugin-value\">Line one\nLine two</p>".to_owned()),
    ]
}

/// The frame of a signed-in person who can use everything.
fn shell() -> Shell {
    let mut shell = Shell::guest();
    shell.firm = FirmName::Set("Example Law".to_owned());
    (shell.share, shell.sign, shell.drafts, shell.records) = (true, true, true, true);
    (shell.draft, shell.capture, shell.record, shell.convert, shell.plugins) = (true, true, true, true, true);
    shell.tag = Some("catalog".to_owned());
    shell
}

mod applications;
mod chat;
mod layout;
mod sign_mockups;

const SCREENS: [(&str, &str); 43] = [
    ("parts", "All parts"),
    ("layout", "Fields and settings"),
    ("chat", "Chat walkthrough"),
    ("chat-draft", "Assistant in Draft"),
    ("sign", "Sign workspace"),
    ("share", "Share workspace"),
    ("convert", "Convert: choose a file"),
    ("convert-selected", "Convert: replace a file"),
    ("convert-waiting", "Convert: wait"),
    ("convert-problem", "Convert: no text"),
    ("convert-pdf", "Convert: PDF result"),
    ("convert-word", "Convert: Word result"),
    ("application-assistant", "Assistant settings"),
    ("application-research", "Research settings"),
    ("plugin", "Manage a plugin"),
    ("personal-ai", "My AI connections"),
    ("firm-ai", "Firm AI"),
    ("mock-1-not-registered", "Sign approval: Register for Sign"),
    ("mock-2-check-email", "Sign approval: Enter the email code"),
    ("mock-3-wrong-code", "Sign approval: Incorrect email code"),
    ("mock-4-set-up-email", "Sign approval: Set up outgoing email"),
    ("mock-5-active", "Sign approval: Signing allowance"),
    ("mock-6-limit-reached", "Sign approval: Allowance reached"),
    ("mock-7-turn-off", "Sign approval: Confirm turning off Sign"),
    ("mock-8-move", "Sign approval: Move Sign"),
    ("mock-9-get-started", "Sign approval: Get started"),
    ("mock-10-get-started-code", "Sign approval: Get started with a code pending"),
    ("mock-11-staff-not-ready", "Sign approval: Signing is unavailable to staff"),
    ("mock-12-code-email", "Sign approval: Registration code email"),
    ("mock-13-first-send-notice", "Sign approval: First-send review"),
    ("mock-14-signer-copy-email", "Sign approval: Signer copy email"),
    ("mock-15-sender-copy-email", "Sign approval: Sender copy email"),
    ("mock-16-expired-code", "Sign approval: Expired email code"),
    ("mock-17-change-email", "Sign approval: Change administrator email"),
    ("mock-18-change-email-code", "Sign approval: Confirm changed email"),
    ("mock-19-move-confirm", "Sign approval: Confirm moving Sign"),
    ("mock-20-under-review", "Sign approval: Registration under review"),
    ("mock-21-unavailable", "Sign approval: Signing setup unavailable"),
    ("mock-22-suspended", "Sign approval: Registration suspended"),
    ("mock-23-attempts-used", "Sign approval: Code attempts used"),
    ("mock-24-staff-limit", "Sign approval: Staff allowance reached"),
    ("mock-25-reviewed-draft", "Sign approval: Review after acknowledgment"),
    ("mock-26-saved-draft", "Sign approval: Saved draft"),
];

/// A page of the app with the real frame. The modules of Sign and Share do not run here, so their pages start open.
fn screen(name: &str) -> Option<Response> {
    let (current, main) = match name {
        "layout" => ("home", layout::example()),
        "parts" => {
            let parts: String = parts()
                .iter()
                .enumerate()
                .map(|(at, part)| {
                    let Part { name, rule, classes, example } = part;
                    format!(
                        "<section class=\"card\" aria-labelledby=\"part-{at}\"><h2 id=\"part-{at}\">{name}</h2><p class=\"muted\">{rule}</p>{example}\
                         <details><summary>Classes</summary><p>{}</p></details></section>",
                        classes.join(", ")
                    )
                })
                .collect();
            ("home", format!("<h1>Component catalog</h1>{parts}"))
        }
        "sign" => ("sign", SIGN_WORKSPACE.replace("id=\"sign-workspace\" hidden", "id=\"sign-workspace\"")),
        "share" => ("share", share_compose("https://share.example.invalid", "").replace("id=\"share-compose\" hidden", "id=\"share-compose\"")),
        "convert" | "convert-selected" | "convert-waiting" | "convert-problem" | "convert-pdf" | "convert-word" => {
            ("convert", super::convert::example(name))
        }
        "chat" | "chat-first" | "chat-cited" | "chat-draft" | "chat-wait" | "chat-stop" | "chat-blocked" | "chat-preview" => {
            ("chat", chat::example(name))
        }
        "application-assistant" => ("/app/admin/plugins", applications::assistant()),
        "application-research" => ("/app/admin/plugins", applications::research()),
        "plugin" => ("/app/admin/plugins", super::plugins::example()),
        "personal-ai" => ("settings", super::assistant_plugin::personal_example()),
        "firm-ai" => ("/app/admin/ai", super::assistant_admin::catalogue_example()),
        _ => sign_mockups::screen(name)?,
    };
    // Without its module, the note that a page needs JavaScript would stay.
    let main = ["sign", "share", "convert"].iter().fold(main, |main, app| main.replace(&format!("id=\"{app}-needs-js\""), "hidden"));
    Some(page(StatusCode::OK, "Component catalog", current, &shell(), &main))
}

/// The style sheet with one colour scheme, so that light and dark can stand side by side.
fn styles(scheme: &str) -> String {
    let dark = if scheme == "dark" { "all" } else { "not all" };
    SHELL_CSS.replace("(prefers-color-scheme: dark)", dark).replace("color-scheme: light dark", &format!("color-scheme: {scheme}"))
}

async fn view(Path((scheme, name)): Path<(String, String)>) -> Response {
    if !matches!(scheme.as_str(), "light" | "dark") {
        return StatusCode::NOT_FOUND.into_response();
    }
    if name == "shell.css" {
        return ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], styles(&scheme)).into_response();
    }
    let Some(response) = screen(&name) else { return StatusCode::NOT_FOUND.into_response() };
    let (mut head, body) = response.into_parts();
    let Ok(body) = axum::body::to_bytes(body, usize::MAX).await else { return StatusCode::INTERNAL_SERVER_ERROR.into_response() };
    let body = String::from_utf8_lossy(&body).replace("href=\"/app/shell.css\"", &format!("href=\"/view/{scheme}/shell.css\""));
    // The overview shows the pages in frames. The app forbids that.
    head.headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("default-src 'self'; frame-ancestors 'self'"));
    if let Some(policy) = preview_form_policy(&name) {
        head.headers.append(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(policy));
    }
    head.headers.remove(header::CONTENT_LENGTH);
    Response::from_parts(head, body.into())
}

fn preview_form_policy(name: &str) -> Option<&'static str> {
    match name {
        // The walkthrough forms navigate to another read-only view on this origin.
        "mock-13-first-send-notice" | "mock-26-saved-draft" => Some("form-action 'self'"),
        "layout" | "personal-ai" | "firm-ai" | "application-assistant" | "plugin" => Some("form-action 'none'"),
        name if name.starts_with("mock-") => Some("form-action 'none'"),
        _ => None,
    }
}

async fn overview(name: Option<Path<String>>) -> Response {
    let name = name.map_or_else(|| "parts".to_owned(), |Path(name)| name);
    let Some((_, title)) = SCREENS.iter().find(|(screen, _)| *screen == name) else { return StatusCode::NOT_FOUND.into_response() };
    let links: String = SCREENS
        .iter()
        .map(|(screen, title)| format!("<li><a href=\"/{screen}\"{}>{title}</a></li>", if *screen == name { " aria-current=\"page\"" } else { "" }))
        .collect();
    let views: String = [("light", "Light", ""), ("dark", "Dark", ""), ("light", "Tablet", "tablet"), ("light", "Phone", "phone"), ("dark", "Phone, dark", "phone")]
        .iter()
        .map(|(scheme, label, size)| {
            format!("<figure class=\"{size}\"><figcaption>{label}</figcaption><iframe src=\"/view/{scheme}/{name}\" title=\"{title}, {label}\"></iframe></figure>")
        })
        .collect();
    Html(format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Component catalog</title><link rel=\"stylesheet\" href=\"/catalog.css\"></head>\
         <body><h1>Component catalog</h1><p>These are the real parts of the staff app, with synthetic data. DESIGN.md has the rules.</p>\
         <nav aria-label=\"Screens\"><ul>{links}</ul></nav><div class=\"views\">{views}</div></body></html>"
    ))
    .into_response()
}

async fn asset(Path(name): Path<String>) -> Response {
    let (kind, body): (&str, &'static [u8]) = match name.as_str() {
        "shell.js" => ("text/javascript; charset=utf-8", SHELL_JS.as_bytes()),
        "linchpin-favicon.svg" => ("image/svg+xml", BRAND_MARK.as_bytes()),
        "fonts/Geist-Regular.woff2" => ("font/woff2", GEIST_REGULAR_WOFF2),
        "fonts/Geist-Medium.woff2" => ("font/woff2", GEIST_MEDIUM_WOFF2),
        "fonts/Geist-SemiBold.woff2" => ("font/woff2", GEIST_SEMIBOLD_WOFF2),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    ([(header::CONTENT_TYPE, kind)], body).into_response()
}

pub fn routes() -> Router {
    let frame = ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], include_str!("../../assets/catalog.css"));
    Router::new()
        .route("/", get(overview))
        .route("/{screen}", get(overview))
        .route("/catalog.css", get(move || async move { frame }))
        .route("/view/{scheme}/{name}", get(view))
        .route("/app/{*name}", get(asset))
}

#[cfg(test)]
mod rules;

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Body, http::Request};
    use tower::ServiceExt;

    async fn get(path: &str) -> (StatusCode, String) {
        let reply = routes().oneshot(Request::builder().uri(path).body(Body::empty()).unwrap()).await.unwrap();
        let status = reply.status();
        (status, String::from_utf8_lossy(&axum::body::to_bytes(reply.into_body(), usize::MAX).await.unwrap()).into_owned())
    }

    #[tokio::test]
    async fn each_screen_shows_the_real_page() {
        for (name, _) in SCREENS {
            let (status, frames) = get(&format!("/{name}")).await;
            assert_eq!(status, StatusCode::OK);
            assert!(frames.contains(&format!("src=\"/view/dark/{name}\"")), "{frames}");
            let (status, body) = get(&format!("/view/dark/{name}")).await;
            assert_eq!(status, StatusCode::OK);
            assert!(body.contains("class=\"app-rail\"") && body.contains("href=\"/view/dark/shell.css\""), "{name}");
        }
        for name in ["personal-ai", "firm-ai", "application-assistant", "application-research"] {
            let (_, body) = get(&format!("/view/light/{name}")).await;
            let body = body.split_once("<main ").unwrap().1.split_once("</main>").unwrap().0;
            assert!(body.contains(r#"class="list-table"#), "{name}");
            assert!(body.matches(r#"class="main-button"#).count() <= 1, "{name}");
        }
        let (_, sign) = get("/view/light/sign").await;
        assert!(sign.contains("id=\"sign-workspace\">"), "without its module the workspace must start open");
        let (_, share) = get("/view/light/share").await;
        assert!(share.contains("id=\"share-compose\" data-"), "without its module the workspace must start open");
        assert_eq!(get("/nothing").await.0, StatusCode::NOT_FOUND);
    }

    /// Light and dark stand side by side, so neither can follow the setting of the computer.
    #[test]
    fn each_view_has_one_colour_scheme() {
        for scheme in ["light", "dark"] {
            let css = styles(scheme);
            assert!(css.contains(&format!("color-scheme: {scheme};")) && !css.contains("prefers-color-scheme"), "{scheme}");
        }
    }
}
