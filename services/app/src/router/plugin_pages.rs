//! Staff plugin pages: server-rendered, usable without JavaScript.
//!
//! A page shows the controls of an approved manifest. Only a pressed action
//! button sends values to a plugin. A write action first shows its exact values
//! and destination, and then uses the plugin service's single-use confirmation
//! for exactly those request bytes. Plugin text is always shown as plain text.

use super::plugins::{Page, Stop, Submitted, Undelivered, alert, app_of, deliver, valid_digest, valid_id};
use super::ui::{Button, ENTER, Message, empty, field};
use super::{AppState, Shell, exact_origin, gate, html_escape, missing, navigation, page, session_tag};
use crate::plugins::{PluginExchange, Upstream};
use crate::share::{ForwardError, Method, Reply};
use axum::{
    Form, Json, Router,
    extract::{DefaultBodyLimit, Path, RawQuery, State},
    http::{HeaderMap, StatusCode, header},
    response::IntoResponse,
    routing::get,
};
use linchpin_plugin_contract::{
    Effect, Manifest,
    manifest::{Action, ChoiceOption, Control, RowField},
    wire::{Item, Response as WireResponse, Section, WireError, WireResult, parse_request, parse_response},
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

const HOME: &str = "/app/plugins";
const SERVICE: &str = "/staff/v1/plugins";
const CONFIRMATION: &str = "linchpin-plugin-confirmation";
const REVISION: &str = "linchpin-plugin-revision";
const CHANGED: &str = "The plugin or its destination changed after you opened this page. Nothing was sent. Open the plugin again, check the page, and then start again.";
const PAUSED: &str = "Plugins are paused. Contact your administrator.";
/// The wire limit for one text value.
pub(super) const MAX_TEXT: usize = 4096;
/// A 64 KiB request can take three form bytes for each byte. The rest is for field names.
const FORM_LIMIT: usize = 256 * 1024;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(HOME, get(list))
        .route("/app/plugins/api/apps", get(apps))
        .route("/app/plugins/{package}", get(open).post(submit).layer(DefaultBodyLimit::max(FORM_LIMIT)))
}

// ── request guard ────────────────────────────────────────────────────────────

/// The plugin service, for one signed-in person.
pub(super) struct Client {
    session: String,
    exchange: Arc<dyn PluginExchange>,
    plugins: Arc<super::plugins::PluginState>,
}

/// An admitted staff request, with everything a page needs.
struct Staff {
    headers: HeaderMap,
    shell: Shell,
    client: Client,
    admin: bool,
}

/// Why a list or a manifest cannot be shown.
pub(super) enum Unread {
    /// The firm does not have External Plugins.
    NotActivated,
    Problem(StatusCode, &'static str),
}

impl Staff {
    /// Checks in order: session, origin (for a submitted form), configuration.
    async fn open(s: &AppState, headers: HeaderMap, change: bool) -> Result<Self, Stop> {
        let (session, admin) = gate(s, &headers).await.map_err(Stop)?;
        let shell = Shell::read(s).await.signed_in(&session);
        if change && !exact_origin(&headers, &s.expected_hostname) {
            let body = format!("<h1>Plugins</h1>{}", alert("Request refused. Cross-origin requests are not accepted."));
            return Err(Stop(Box::new(page(StatusCode::FORBIDDEN, "Plugins", "plugins", &shell, &body))));
        }
        let Some(client) = Client::new(s, session) else { return Err(Stop(Box::new(missing(&shell)))) };
        Ok(Self { headers, shell, client, admin })
    }

    fn respond(&self, status: StatusCode, heading: &str, body: &str) -> axum::response::Response {
        let main = format!("<h1>{}</h1>{body}", html_escape(heading));
        navigation(page(status, "Plugins", "plugins", &self.current_shell(), &main), &self.headers, &session_tag(&self.client.session))
    }

    fn current_shell(&self) -> Shell {
        let mut shell = self.shell.clone();
        shell.plugins = self.client.plugins.staff_visible();
        shell
    }

    fn stop(&self, status: StatusCode, message: &str) -> Stop {
        let back = format!("{}<p><a href=\"{HOME}\">Back to Plugins</a></p>", alert(message));
        Stop(Box::new(self.respond(status, "Plugins", &back)))
    }

    fn unread(&self, why: Unread) -> Stop {
        match why {
            Unread::NotActivated => Stop(Box::new(missing(&self.current_shell()))),
            Unread::Problem(status, message) => self.stop(status, message),
        }
    }

    async fn view(&self, package: &str) -> Result<View, Stop> {
        self.client.view(package).await.map_err(|why| self.unread(why))
    }
}

const UNEXPECTED: Unread = Unread::Problem(StatusCode::BAD_GATEWAY, "The plugin service returned an unexpected response.");

#[derive(Deserialize)]
struct Usable {
    packages: Vec<Entry>,
}

#[derive(Deserialize)]
pub(super) struct Entry {
    pub package: String,
    pub label: String,
    /// An older service does not send this. Then the plugin is in no app.
    #[serde(default)]
    pub apps: Vec<String>,
}

impl Client {
    /// `None` if this server has no staff plugins.
    pub(super) fn new(s: &AppState, session: String) -> Option<Self> {
        let plugins = s.plugins.clone()?;
        Some(Self { session, exchange: plugins.staff.clone()?, plugins })
    }

    async fn send(&self, method: Method, path: String, body: String, headers: Vec<(&'static str, String)>) -> Result<Reply, Undelivered> {
        let request = Upstream { method, path: path.clone(), content_type: "application/json", bearer: String::new(), headers, body: body.into() };
        let installs = self.plugins.not_activated.installs();
        let reply = deliver(&self.exchange, &self.plugins.forward, &self.session, request).await?;
        self.plugins.observe(installs, &path, &reply);
        Ok(reply)
    }

    /// Reads a list or a manifest. This never reaches a plugin backend.
    async fn read<T: DeserializeOwned>(&self, path: String) -> Result<T, Unread> {
        let unavailable = StatusCode::SERVICE_UNAVAILABLE;
        let reply = self.send(Method::Get, path, String::new(), vec![]).await.map_err(|error| match error {
            Undelivered::SessionRefused => Unread::Problem(StatusCode::FORBIDDEN, "Auth refused this session. Sign in again."),
            Undelivered::AuthUnreachable => Unread::Problem(unavailable, "Auth cannot be reached. Try again later."),
            Undelivered::Forward(ForwardError::TooLarge) => UNEXPECTED,
            Undelivered::Forward(_) => Unread::Problem(unavailable, "The plugin service cannot be reached. Try again later."),
        })?;
        if reply.status == 200 {
            return serde_json::from_slice(&reply.body).map_err(|_| UNEXPECTED);
        }
        Err(match error_code(&reply) {
            Some("module_not_activated") => Unread::NotActivated,
            // The service answers `unavailable` when it cannot verify the activation.
            Some("module_inactive" | "unavailable") => Unread::Problem(unavailable, PAUSED),
            // The same answer for an unknown plugin and for one without access.
            Some("not_authorized" | "not_found" | "operation_unavailable") => {
                Unread::Problem(StatusCode::FORBIDDEN, "You cannot use this plugin. Ask your administrator for access.")
            }
            _ => UNEXPECTED,
        })
    }

    /// The plugins that this person can use.
    pub(super) async fn usable(&self) -> Result<Vec<Entry>, Unread> {
        let mut usable: Usable = self.read(SERVICE.to_owned()).await?;
        usable.packages.retain(|entry| valid_id(&entry.package) && app_of(&entry.package).is_none());
        Ok(usable.packages)
    }

    pub(super) async fn view(&self, package: &str) -> Result<View, Unread> {
        #[derive(Deserialize)]
        struct Wire {
            #[serde(default)]
            digest: String,
            manifest: Value,
            destination: String,
            setup_required: bool,
            revision: String,
        }
        // An app has its own pages. It is not a plugin that staff run here.
        if !valid_id(package) || app_of(package).is_some() {
            return Err(Unread::Problem(StatusCode::NOT_FOUND, "That plugin was not found."));
        }
        let wire: Wire = self.read(format!("{SERVICE}/{package}")).await?;
        let manifest = Manifest::parse(wire.manifest.to_string().as_bytes())
            .ok()
            .filter(|manifest| manifest.id() == package && valid_digest(&wire.revision))
            .ok_or(UNEXPECTED)?;
        Ok(View { digest: wire.digest, manifest, destination: wire.destination, setup_required: wire.setup_required, revision: wire.revision })
    }
}

pub(super) struct View {
    pub digest: String,
    pub manifest: Manifest,
    pub destination: String,
    pub setup_required: bool,
    /// The service's ID for the manifest and destination that the page shows. Each action names it.
    pub revision: String,
}

// ── list ─────────────────────────────────────────────────────────────────────

/// The Tools section of Sign or Share that opens the plugins of that app. It is empty if there are no
/// staff plugin pages. The app does not ask the plugin service here, so a plugin fault cannot delay or
/// break Sign or Share. The section stays hidden until the shell script learns from [`apps`] that this person
/// has a plugin for `app`. `noreferrer` keeps the open page's address from the plugin page, and the new
/// tab keeps unfinished work.
pub(super) fn tools_entry(shell: &Shell, app: &str, name: &str) -> String {
    if !shell.plugins {
        return String::new();
    }
    format!(
        "<details data-product-tab data-plugin-app=\"{app}\"><summary>Plugins</summary>\
         <p><a href=\"{HOME}?app={app}\" target=\"_blank\" rel=\"noopener noreferrer\">Plugins for {name} (opens in a new tab)</a></p>\
         <p>Linchpin sends nothing from this page to a plugin.</p></details>"
    )
}

/// The apps that the plugins of this person declare. The shell script asks after the page opens. Any fault is a
/// refusal, and then Sign and Share show no plugins; the Plugins page says why.
async fn apps(State(s): State<AppState>, headers: HeaderMap) -> Page {
    let staff = Staff::open(&s, headers, false).await?;
    let usable = staff.client.usable().await.map_err(|why| staff.unread(why))?;
    let apps: BTreeSet<String> = usable.into_iter().flat_map(|entry| entry.apps).collect();
    Ok(([(header::CACHE_CONTROL, "no-store"), (header::X_CONTENT_TYPE_OPTIONS, "nosniff")], Json(apps)).into_response())
}

/// Lists the plugins that this person can use. `?app=sign` and `?app=share` keep only the plugins whose
/// approved manifest declares that app.
async fn list(State(s): State<AppState>, RawQuery(query): RawQuery, headers: HeaderMap) -> Page {
    let app = match query.as_deref() {
        Some("app=sign") => Some(("sign", "Sign")),
        Some("app=share") => Some(("share", "Share")),
        _ => None,
    };
    let staff = Staff::open(&s, headers, false).await?;
    let usable = staff.client.usable().await.map_err(|why| staff.unread(why))?;
    let rows = usable
        .iter()
        .filter(|entry| app.is_none_or(|(id, _)| entry.apps.iter().any(|declared| declared == id)))
        .map(|entry| format!("<li><a href=\"{HOME}/{}\">{}</a></li>", entry.package, html_escape(&entry.label)))
        .collect::<String>();
    let place = app.map_or(String::new(), |(_, name)| format!(" for {name}"));
    let mut body = if rows.is_empty() {
        let next = if let (Some((_, name)), false) = (app, usable.is_empty()) {
            &format!("The plugins that you can use do not work in {name}.")
        } else if staff.admin {
            "Give yourself access in Manage plugins."
        } else {
            "Ask your administrator for access."
        };
        empty(&format!("You cannot use any plugins{place} yet. {next}"))
    } else {
        format!("<ul class=\"settings-list\">{rows}</ul>")
    };
    if app.is_some() {
        body.push_str(&format!("<p><a href=\"{HOME}\">All plugins</a></p>"));
    }
    if staff.admin {
        body.push_str("<p><a href=\"/app/admin/plugins\">Manage plugins</a></p>");
    }
    Ok(staff.respond(StatusCode::OK, &format!("Plugins{place}"), &body))
}

// ── form values ──────────────────────────────────────────────────────────────

/// Submitted form fields by name. `:` is not allowed in an ID, so names cannot collide.
pub(super) type Values = BTreeMap<String, String>;

pub(super) fn field_name(id: &str) -> String {
    format!("f:{id}")
}

fn count_name(id: &str) -> String {
    format!("n:{id}")
}

fn cell_name(id: &str, row: usize, field: &str) -> String {
    format!("r:{id}:{row}:{field}")
}

fn value<'a>(values: &'a Values, name: &str) -> &'a str {
    values.get(name).map_or("", String::as_str)
}

fn row_count(values: &Values, id: &str, max: u8) -> usize {
    value(values, &count_name(id)).parse().unwrap_or(1).clamp(1, usize::from(max))
}

/// The label of an action's button. The manifest has at least one button for each action.
fn button_label<'a>(manifest: &'a Manifest, action: &str) -> &'a str {
    let label = manifest.pane().iter().find_map(|control| match control {
        Control::Button { label, action: id } if id == action => Some(label.as_str()),
        _ => None,
    });
    label.unwrap_or("Run")
}

fn check_text<'a>(label: &str, text: &'a str) -> Result<&'a str, String> {
    if text.len() <= MAX_TEXT { Ok(text) } else { Err(format!("\"{label}\" is too long. A text value has a maximum of 4096 bytes.")) }
}

fn check_choice<'a>(label: &str, options: &[ChoiceOption], chosen: &'a str) -> Result<&'a str, String> {
    if options.iter().any(|option| option.id == chosen) { Ok(chosen) } else { Err(format!("Choose an option for \"{label}\".")) }
}

/// The rows that are not empty.
fn rows(values: &Values, id: &str, label: &str, max_rows: u8, fields: &[RowField]) -> Result<Vec<Value>, String> {
    let mut rows = vec![];
    for row in 0..row_count(values, id, max_rows) {
        let cell = |field: &str| value(values, &cell_name(id, row, field));
        let mut cells = Map::new();
        if fields.iter().all(|field| cell(row_field(field).0).is_empty()) {
            continue;
        }
        for field in fields {
            let (id, name) = row_field(field);
            let name = format!("{label}, row {}, {name}", row + 1);
            let checked = match field {
                RowField::Text { .. } => check_text(&name, cell(id))?,
                RowField::Choice { options, .. } => check_choice(&name, options, cell(id))?,
            };
            cells.insert(id.to_owned(), checked.into());
        }
        rows.push(Value::Object(cells));
    }
    Ok(rows)
}

fn row_field(field: &RowField) -> (&str, &str) {
    match field {
        RowField::Text { id, label } | RowField::Choice { id, label, .. } => (id, label),
    }
}

/// Builds the exact request bytes for an action. The same values always give the same bytes,
/// so a changed value no longer matches the service's confirmation. The error is safe to show.
pub(super) fn build_request(manifest: &Manifest, action: &Action, values: &Values) -> Result<String, String> {
    let mut inputs = Map::new();
    for control in manifest.pane() {
        let (id, input) = match control {
            Control::Text { id, label } if action.inputs().contains(id) => (id, check_text(label, value(values, &field_name(id)))?.into()),
            Control::Choice { id, label, options } if action.inputs().contains(id) => {
                (id, check_choice(label, options, value(values, &field_name(id)))?.into())
            }
            Control::Rows { id, label, max_rows, fields } if action.inputs().contains(id) => {
                (id, Value::Array(rows(values, id, label, *max_rows, fields)?))
            }
            _ => continue,
        };
        inputs.insert(id.clone(), input);
    }
    let request = json!({"version": 2, "operation": action.operation(), "inputs": inputs}).to_string();
    match parse_request(request.as_bytes(), manifest, action.id()) {
        Ok(_) => Ok(request),
        Err(WireError::TooLarge) => Err("The values are too large. One request has a maximum of 64 KiB.".to_owned()),
        Err(_) => Err("The values do not match this plugin.".to_owned()),
    }
}

// ── plugin page ──────────────────────────────────────────────────────────────

/// What the page says about the last submitted action.
pub(super) struct Notice {
    pub status: StatusCode,
    /// Trusted HTML. Plugin text in it is already escaped.
    pub html: String,
}

impl Notice {
    pub(super) fn problem(status: StatusCode, message: &str) -> Self {
        Self { status, html: alert(message) }
    }
}

struct PageState<'a> {
    values: &'a Values,
    /// The action that `notice` is about.
    notice: Option<(&'a str, Notice)>,
    /// The rows control that got a new row.
    added: Option<&'a str>,
}

pub(super) fn options_html(options: &[ChoiceOption], chosen: &str) -> String {
    let rest = options
        .iter()
        .map(|option| {
            let selected = if option.id == chosen { " selected" } else { "" };
            format!("<option value=\"{}\"{selected}>{}</option>", html_escape(&option.id), html_escape(&option.label))
        })
        .collect::<String>();
    format!("<option value=\"\">Choose an option</option>{rest}")
}

fn input_html(name: &str, label: &str, options: Option<&[ChoiceOption]>, values: &Values, focus: bool) -> String {
    let (name_html, label, focus) = (html_escape(name), html_escape(label), if focus { " autofocus" } else { "" });
    let control = match options {
        Some(options) => format!("<select id=\"{name_html}\" name=\"{name_html}\"{focus}>{}</select>", options_html(options, value(values, name))),
        None => format!(
            "<input type=\"text\" id=\"{name_html}\" name=\"{name_html}\" value=\"{}\" maxlength=\"{MAX_TEXT}\" autocomplete=\"off\"{focus}>",
            html_escape(value(values, name))
        ),
    };
    field(&name_html, &label, &control, "")
}

fn rows_html(id: &str, label: &str, max_rows: u8, fields: &[RowField], values: &Values, added: bool) -> String {
    let count = row_count(values, id, max_rows);
    let rows = (0..count)
        .map(|row| {
            let cells = fields
                .iter()
                .enumerate()
                .map(|(at, field)| {
                    let (field_id, name) = row_field(field);
                    let options = match field {
                        RowField::Text { .. } => None,
                        RowField::Choice { options, .. } => Some(options.as_slice()),
                    };
                    input_html(&cell_name(id, row, field_id), name, options, values, added && row + 1 == count && at == 0)
                })
                .collect::<String>();
            let remove = if count > 1 {
                Button::icon(super::icons::Icon::Minus, &format!("Remove {label}, row {}", row + 1))
                    .sends("remove", &format!("{id}:{row}"))
                    .to_string()
            } else {
                String::new()
            };
            format!("<fieldset><legend>{}, row {}</legend>{cells}{remove}</fieldset>", html_escape(label), row + 1)
        })
        .collect::<String>();
    let more = if count < usize::from(max_rows) {
        format!("<p>{} Empty rows are not sent. Maximum {max_rows} rows.</p>", Button::add(&format!("Add a row to {label}")).sends("add", id))
    } else {
        format!("<p>Empty rows are not sent. This is the maximum of {max_rows} rows.</p>")
    };
    format!("{rows}<input type=\"hidden\" name=\"{}\" value=\"{count}\">{more}", count_name(id))
}

fn plugin_page(staff: &Staff, view: &View, state: PageState<'_>) -> axum::response::Response {
    let manifest = &view.manifest;
    let destination = html_escape(&view.destination);
    let status = state.notice.as_ref().map_or(StatusCode::OK, |(_, notice)| notice.status);
    let mut notice = state.notice;
    let mut pane = String::new();
    // A page has one main button: the first action.
    let mut look: fn(&str) -> Button = Button::main;
    for (at, control) in manifest.pane().iter().enumerate() {
        pane.push_str(&match control {
            Control::Text { id, label } => input_html(&field_name(id), label, None, state.values, false),
            Control::Choice { id, label, options } => input_html(&field_name(id), label, Some(options), state.values, false),
            Control::Rows { id, label, max_rows, fields } => rows_html(id, label, *max_rows, fields, state.values, state.added == Some(id.as_str())),
            Control::Button { label, action } => {
                let effect = match manifest.action(action).map(Action::effect) {
                    Some(Effect::Read) => "This action reads data. It sends the values to",
                    _ => "This action changes data. You confirm the values before they are sent to",
                };
                format!(
                    "<p>{} \
                     <span id=\"to-{at}\">{effect} <code>{destination}</code>.</span></p>",
                    std::mem::replace(&mut look, Button::soft)(label)
                        .sends("run", action)
                        .attr("aria-describedby", &format!("to-{at}"))
                        .disabled(view.setup_required)
                )
            }
            Control::Status { label, action } => {
                let body = match notice.take_if(|(about, _)| *about == action.as_str()) {
                    Some((_, notice)) => return_focus(&notice.html),
                    None => "<p>No result on this page.</p>".to_owned(),
                };
                format!("<section class=\"card\" aria-labelledby=\"status-{at}\"><h2 id=\"status-{at}\">{}</h2>{body}</section>", html_escape(label))
            }
        });
    }
    // An action without a status control still shows its result.
    let result = notice.map_or(String::new(), |(_, notice)| {
        format!("<section class=\"card\" aria-labelledby=\"result\"><h2 id=\"result\">Result</h2>{}</section>", return_focus(&notice.html))
    });
    let setup = if view.setup_required {
        Message::info("<strong>Key missing.</strong> A required key is missing, or a key change is not finished. Contact your administrator.")
            .to_string()
    } else {
        String::new()
    };
    let body = format!(
        "<p>This is version {}. Nothing is sent to the plugin until you press an action button.</p>{setup}{result}\
         <form method=\"post\" action=\"{HOME}/{}\" data-guard>{ENTER}<input type=\"hidden\" name=\"revision\" value=\"{}\">{pane}</form>\
         <p><a href=\"{HOME}\">Back to Plugins</a></p>",
        html_escape(manifest.version()),
        manifest.id(),
        view.revision,
    );
    staff.respond(status, manifest.label(), &body)
}

/// Moves keyboard focus to the result when the page loads.
fn return_focus(html: &str) -> String {
    format!("<div class=\"plugin-result\" tabindex=\"-1\" autofocus>{html}</div>")
}

async fn open(State(s): State<AppState>, headers: HeaderMap, Path(package): Path<String>) -> Page {
    let staff = Staff::open(&s, headers, false).await?;
    let view = staff.view(&package).await?;
    Ok(plugin_page(&staff, &view, PageState { values: &Values::new(), notice: None, added: None }))
}

// ── actions ──────────────────────────────────────────────────────────────────

async fn submit(State(s): State<AppState>, headers: HeaderMap, Path(package): Path<String>, form: Submitted<Vec<(String, String)>>) -> Page {
    let staff = Staff::open(&s, headers, true).await?;
    let refused = || staff.stop(StatusCode::BAD_REQUEST, "The form was not accepted. Nothing was sent.");
    let Form(pairs) = form.map_err(|rejection| match rejection.status() {
        StatusCode::PAYLOAD_TOO_LARGE => staff.stop(StatusCode::PAYLOAD_TOO_LARGE, "The form is too large. Nothing was sent."),
        _ => refused(),
    })?;
    let count = pairs.len();
    let mut values: Values = pairs.into_iter().collect();
    if values.len() != count {
        return Err(refused());
    }
    let (shown, token) = (values.remove("revision").unwrap_or_default(), values.remove("confirmation"));
    let mut steps =
        ["run", "add", "confirm", "change", "remove", "do"].into_iter().filter_map(|name| Some((name, values.remove(name)?))).collect::<Vec<_>>();
    let (Some((step, target)), true) = (steps.pop(), steps.is_empty()) else { return Err(refused()) };

    let view = staff.view(&package).await?;
    let show = |notice, added| Ok(plugin_page(&staff, &view, PageState { values: &values, notice, added }));
    if shown != view.revision {
        return show(Some(("", Notice::problem(StatusCode::CONFLICT, CHANGED))), None);
    }
    match step {
        "change" => return show(None, None),
        "do" => {
            if target != "refresh" {
                return Err(refused());
            }
            return show(None, None);
        }
        "remove" => {
            let mut parts = target.split(':');
            let (Some(id), Some(row_text), None) = (parts.next(), parts.next(), parts.next()) else { return Err(refused()) };
            let Some(row) = row_text.parse::<usize>().ok().filter(|row| row.to_string() == row_text) else { return Err(refused()) };
            let Some((max, fields)) = view.manifest.pane().iter().find_map(|control| match control {
                Control::Rows { id: control_id, max_rows, fields, .. } if *control_id == id => Some((*max_rows, fields)),
                _ => None,
            }) else {
                return Err(refused());
            };
            let count = row_count(&values, id, max);
            if row >= count || count <= 1 || value(&values, &count_name(id)) != count.to_string() {
                return Err(refused());
            }
            for field in fields {
                let key = |index| cell_name(id, index, row_field(field).0);
                values.remove(&key(row));
                for source in row + 1..count {
                    if let Some(value) = values.remove(&key(source)) {
                        values.insert(key(source - 1), value);
                    }
                }
            }
            values.insert(count_name(id), (count - 1).to_string());
            return Ok(plugin_page(&staff, &view, PageState { values: &values, notice: None, added: None }));
        }
        "add" => {
            let max = view.manifest.pane().iter().find_map(|control| match control {
                Control::Rows { id, max_rows, .. } if *id == target => Some(*max_rows),
                _ => None,
            });
            let Some(max) = max else { return Err(refused()) };
            let count = (row_count(&values, &target, max) + 1).min(usize::from(max));
            values.insert(count_name(&target), count.to_string());
            return Ok(plugin_page(&staff, &view, PageState { values: &values, notice: None, added: Some(&target) }));
        }
        _ => {}
    }
    let Some(action) = view.manifest.action(&target) else { return Err(refused()) };
    let request = match build_request(&view.manifest, action, &values) {
        Ok(request) => request,
        Err(problem) => return show(Some((action.id(), Notice::problem(StatusCode::BAD_REQUEST, &format!("{problem} Nothing was sent.")))), None),
    };
    let notice = match (step, action.effect()) {
        ("run", Effect::Read) => staff.client.run(&view, action, request, None).await,
        ("run", Effect::Write) => match staff.client.ask(&view, action, &request).await {
            Ok(token) => return Ok(confirm_page(&staff, &view, action, &values, &token)),
            Err(notice) => notice,
        },
        (_, Effect::Write) => match token.filter(|token| valid_confirmation(token)) {
            Some(token) => staff.client.run(&view, action, request, Some(token)).await,
            None => Notice::problem(StatusCode::CONFLICT, "The confirmation is not valid. Nothing was sent. Start the action again."),
        },
        (_, Effect::Read) => return Err(refused()),
    };
    // Always show the outcome. A write can be sent although the receipt is missing by now.
    show(Some((action.id(), notice)), None)
}

/// The service's token format. Another value could not be sent as a header.
fn valid_confirmation(token: &str) -> bool {
    token.len() == 43 && token.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

impl Client {
    /// Gets the service's confirmation for exactly these request bytes. Nothing reaches the backend.
    async fn ask(&self, view: &View, action: &Action, request: &str) -> Result<String, Notice> {
        #[derive(Deserialize)]
        struct Confirmation {
            confirmation: String,
        }
        let path = format!("{SERVICE}/{}/actions/{}/confirm", view.manifest.id(), action.id());
        let unavailable = || Notice::problem(StatusCode::SERVICE_UNAVAILABLE, "The confirmation cannot start now. Nothing was sent. Try again.");
        let reply = match self.send(Method::Post, path, request.to_owned(), vec![(REVISION, view.revision.clone())]).await {
            Ok(reply) => reply,
            Err(Undelivered::Forward(ForwardError::Unknown | ForwardError::TooLarge)) => return Err(unavailable()),
            Err(error) => return Err(undelivered(action.effect(), &error)),
        };
        if reply.status == 200 {
            return serde_json::from_slice::<Confirmation>(&reply.body)
                .ok()
                .map(|reply| reply.confirmation)
                .filter(|token| valid_confirmation(token))
                .ok_or_else(unavailable);
        }
        Err(match error_code(&reply) {
            Some("rejected") => Notice::problem(
                StatusCode::CONFLICT,
                "You have too many open confirmations. Nothing was sent. Wait five minutes, and then start the action again.",
            ),
            Some("unavailable") | None => unavailable(),
            Some(code) => refusal(action.effect(), code),
        })
    }

    async fn run(&self, view: &View, action: &Action, request: String, confirmation: Option<String>) -> Notice {
        match self.result(view, action, request, confirmation).await {
            Ok(result) => {
                Notice { status: StatusCode::OK, html: format!("<div role=\"status\">{}</div>", result_html(&result, |_, _| String::new())) }
            }
            Err(notice) => notice,
        }
    }

    /// Runs an action. This is the only call that sends values to a plugin.
    pub(super) async fn result(&self, view: &View, action: &Action, request: String, confirmation: Option<String>) -> Result<WireResult, Notice> {
        let path = format!("{SERVICE}/{}/actions/{}", view.manifest.id(), action.id());
        let mut headers = vec![(REVISION, view.revision.clone())];
        headers.extend(confirmation.map(|token| (CONFIRMATION, token)));
        let reply = match self.send(Method::Post, path, request, headers).await {
            Ok(reply) => reply,
            Err(error) => return Err(undelivered(action.effect(), &error)),
        };
        if reply.status != 200 {
            return Err(error_code(&reply).map_or_else(|| incomplete(action.effect()), |code| refusal(action.effect(), code)));
        }
        // Checks the result again here: links, source and time do not depend on the service alone.
        match parse_response(200, &reply.body, action.result(), action.operation(), view.manifest.link_hosts()) {
            Ok(WireResponse::Success(result)) => Ok(result),
            _ => Err(incomplete(action.effect())),
        }
    }
}

// ── outcomes ─────────────────────────────────────────────────────────────────

/// A lost or malformed answer.
fn incomplete(effect: Effect) -> Notice {
    let message = match effect {
        Effect::Read => "No result. The plugin did not return a usable answer. You can try again.",
        Effect::Write => {
            "Outcome unknown. The action was sent, but its result is not known. Check the result in the destination system. Do not send the action again before you check."
        }
    };
    Notice::problem(StatusCode::SERVICE_UNAVAILABLE, message)
}

fn undelivered(effect: Effect, error: &Undelivered) -> Notice {
    let (status, message) = match error {
        Undelivered::SessionRefused => (StatusCode::FORBIDDEN, "Auth refused this session. Nothing was sent. Sign in again."),
        Undelivered::AuthUnreachable => (StatusCode::SERVICE_UNAVAILABLE, "Auth cannot be reached. Nothing was sent. Try again later."),
        Undelivered::Forward(ForwardError::NotSent) => {
            (StatusCode::SERVICE_UNAVAILABLE, "The plugin service cannot be reached. Nothing was sent. Try again later.")
        }
        Undelivered::Forward(ForwardError::Unknown | ForwardError::TooLarge) => return incomplete(effect),
    };
    Notice::problem(status, message)
}

/// The code of a well-formed error reply. Any other reply says nothing about the action's outcome.
fn error_code(reply: &Reply) -> Option<&'static str> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Refusal {
        version: u32,
        error: Code,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Code {
        code: String,
    }
    const CODES: [(u16, &str); 12] = [
        (400, "invalid_input"),
        (401, "not_authorized"),
        (403, "not_authorized"),
        (404, "not_found"),
        (404, "operation_unavailable"),
        (409, "rejected"),
        (409, "plugin_changed"),
        (503, "module_not_activated"),
        (503, "module_inactive"),
        (503, "setup_required"),
        (503, "unavailable"),
        (503, "outcome_unknown"),
    ];
    let refusal = serde_json::from_slice::<Refusal>(&reply.body).ok().filter(|refusal| refusal.version == 2)?;
    CODES.into_iter().find(|(status, code)| *status == reply.status && *code == refusal.error.code).map(|(_, code)| code)
}

/// Maps the service's error code. The reply text itself is never shown.
fn refusal(effect: Effect, code: &str) -> Notice {
    let (status, message) = match (code, effect) {
        ("invalid_input", _) => (StatusCode::BAD_REQUEST, "The plugin did not accept these values. Check them, and then try again."),
        ("not_authorized", _) => (StatusCode::FORBIDDEN, "The action was refused. You do not have access, or the plugin's backend refused it."),
        ("not_found", _) => (StatusCode::NOT_FOUND, "Nothing was found for these values."),
        ("operation_unavailable", _) => (StatusCode::NOT_FOUND, "This action is not available now. Contact your administrator."),
        ("rejected", Effect::Read) => (StatusCode::CONFLICT, "The plugin rejected this request."),
        ("rejected", Effect::Write) => (
            StatusCode::CONFLICT,
            "This request was not accepted. The confirmation was already used, has expired or does not match, or the plugin rejected the action. \
             If you pressed the button more than one time, the first request can be complete. Check the result in the destination system before you start again.",
        ),
        ("plugin_changed", _) => (StatusCode::CONFLICT, CHANGED),
        ("module_not_activated" | "module_inactive", _) => (StatusCode::SERVICE_UNAVAILABLE, PAUSED),
        ("setup_required", _) => {
            (StatusCode::SERVICE_UNAVAILABLE, "Key missing. A required key is missing, or a key change is not finished. Contact your administrator.")
        }
        ("unavailable", Effect::Write) => (
            StatusCode::SERVICE_UNAVAILABLE,
            "The plugin is not available. The action was not accepted. Try again later, or contact your administrator.",
        ),
        _ => return incomplete(effect),
    };
    Notice::problem(status, message)
}

/// Shows a result. Every value is plain text. `parse_response` already removed each link that is not
/// approved. `beside` gives trusted HTML for each item of a section.
pub(super) fn result_html(result: &WireResult, beside: impl Fn(&Section, &Item) -> String) -> String {
    let (title, fields, sections, source) = match result {
        WireResult::Status { .. } => return "<p>The plugin accepted the action.</p>".to_owned(),
        WireResult::Card { title, fields, sections, source } => (title, fields, sections, source),
    };
    let fields =
        fields.iter().map(|field| format!("<dt>{}</dt><dd>{}</dd>", html_escape(&field.label), html_escape(&field.value))).collect::<String>();
    let fields = if fields.is_empty() { fields } else { format!("<dl>{fields}</dl>") };
    let sections = sections
        .iter()
        .map(|section| {
            let items = section
                .items
                .iter()
                .map(|item| match &item.url {
                    Some(url) => {
                        let text = if item.text.trim().is_empty() { url } else { &item.text };
                        format!(
                            "<li><a href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\">{} (opens in a new tab)</a>{}</li>",
                            html_escape(url),
                            html_escape(text),
                            beside(section, item)
                        )
                    }
                    None => format!("<li>{}{}</li>", html_escape(&item.text), beside(section, item)),
                })
                .collect::<String>();
            let items = if items.is_empty() { "<p>None</p>".to_owned() } else { format!("<ul>{items}</ul>") };
            let more = if section.truncated { "<p>This list is not complete. The source has more items.</p>" } else { "" };
            format!("<h4>{}</h4>{items}{more}", html_escape(&section.label))
        })
        .collect::<String>();
    let time = html_escape(&source.fetched_at);
    format!(
        "<h3>{}</h3>{fields}{sections}<p>Source: {}. Operation: {}. Time: <time datetime=\"{time}\">{time}</time>.</p>",
        html_escape(if title.trim().is_empty() { "Result" } else { title }),
        html_escape(&source.name),
        html_escape(&source.operation),
    )
}

// ── confirmation of a write ──────────────────────────────────────────────────

fn exact(text: &str) -> String {
    if text.is_empty() { "(empty)".to_owned() } else { format!("<span class=\"plugin-value\">{}</span>", html_escape(text)) }
}

fn exact_choice(options: &[ChoiceOption], chosen: &str) -> String {
    let label = options.iter().find(|option| option.id == chosen).map_or("", |option| option.label.as_str());
    format!("{} ({})", html_escape(label), html_escape(chosen))
}

/// Every value that the request has, in the order of the page.
fn exact_values(manifest: &Manifest, action: &Action, values: &Values) -> String {
    let mut shown = String::new();
    let mut show = |label: &str, value: &str| shown.push_str(&format!("<dt>{}</dt><dd>{value}</dd>", html_escape(label)));
    for control in manifest.pane() {
        match control {
            Control::Text { id, label } if action.inputs().contains(id) => show(label, &exact(value(values, &field_name(id)))),
            Control::Choice { id, label, options } if action.inputs().contains(id) => {
                show(label, &exact_choice(options, value(values, &field_name(id))));
            }
            Control::Rows { id, label, max_rows, fields } if action.inputs().contains(id) => {
                let mut sent = 0;
                for row in 0..row_count(values, id, *max_rows) {
                    let cell = |field: &RowField| value(values, &cell_name(id, row, row_field(field).0));
                    if fields.iter().all(|field| cell(field).is_empty()) {
                        continue;
                    }
                    sent += 1;
                    for field in fields {
                        let shown = match field {
                            RowField::Text { .. } => exact(cell(field)),
                            RowField::Choice { options, .. } => exact_choice(options, cell(field)),
                        };
                        show(&format!("{label}, row {sent}, {}", row_field(field).1), &shown);
                    }
                }
                if sent == 0 {
                    show(label, "(no rows)");
                }
            }
            _ => {}
        }
    }
    if shown.is_empty() { "<p>This action sends no values.</p>".to_owned() } else { format!("<dl>{shown}</dl>") }
}

fn confirm_page(staff: &Staff, view: &View, action: &Action, values: &Values, token: &str) -> axum::response::Response {
    let manifest = &view.manifest;
    let label = html_escape(button_label(manifest, action.id()));
    let hidden = values
        .iter()
        .chain([(&"revision".to_owned(), &view.revision), (&"confirmation".to_owned(), &token.to_owned())])
        .map(|(name, value)| format!("<input type=\"hidden\" name=\"{}\" value=\"{}\">", html_escape(name), html_escape(value)))
        .collect::<String>();
    let body = format!(
        "<section class=\"card\" aria-labelledby=\"h-confirm\"><h2 id=\"h-confirm\" tabindex=\"-1\" autofocus>Confirm: {label}</h2>\
         <p>This action changes data. Nothing was sent yet. Check the exact values and the destination.</p>{}\
         <form method=\"post\" action=\"{HOME}/{}\">{hidden}<p id=\"to\">Destination: <code>{}</code></p>\
         <p>{} \
         {change_the_values}</p></form>\
         <p>The confirmation works one time and expires after five minutes.</p></section>\
         <p><a href=\"{HOME}/{}\">Cancel</a></p>",
        exact_values(manifest, action, values),
        manifest.id(),
        html_escape(&view.destination),
        Button::main(&format!("Confirm and send: {}", button_label(manifest, action.id())))
            .sends("confirm", action.id())
            .attr("aria-describedby", "to"),
        manifest.id(),
        change_the_values = Button::soft("Change the values").sends("change", "1")
    );
    staff.respond(StatusCode::OK, manifest.label(), &body)
}
