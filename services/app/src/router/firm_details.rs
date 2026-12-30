//! The firm name, address and lawyers: one form with one Save, on the Firm details page and in Get started.
//! Server-rendered, no JavaScript. The form carries each value as the page showed it, so that a save never
//! undoes the change of another administrator.

use super::icons::Icon;
use super::ui::{Button, Column, Editor, Message, action_label, edit_table, empty, field};
use super::{Action, AppState, admin_gate, exact_origin, html_escape, navigation, page, session_tag};
use super::{Shell, read_firm_name};
use crate::firm_settings::{
    FirmDetails, FirmSettings, Lawyer, LawyerDraft, SettingsError, field_meta, validate_address, validate_firm_name, validate_lawyer,
};
use axum::{
    Form,
    extract::{Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use std::collections::{BTreeSet, HashMap};

const PAGE: &str = "/app/admin/firm";
/// The parts of a lawyer: the form name and the field in the Draft contract.
const PARTS: [(&str, &str); 4] = [("name", "lawyer_name"), ("lso_number", "lawyer_lso_number"), ("phone", "lawyer_phone"), ("email", "lawyer_email")];

type Fields = HashMap<String, String>;

/// One control: what the person typed, and what the page showed before.
#[derive(Clone, Default)]
struct Entry {
    value: String,
    was: String,
}

impl Entry {
    fn shown(value: &str) -> Self {
        Self { value: value.to_owned(), was: value.to_owned() }
    }
    /// Browsers send line breaks as CRLF. Stored values use LF.
    fn typed(fields: &Fields, name: &str) -> Self {
        let get = |name: &str| fields.get(name).map(|value| value.replace("\r\n", "\n")).unwrap_or_default();
        Self { value: get(name), was: get(&format!("was.{name}")) }
    }
    fn changed(&self) -> bool {
        self.value.trim() != self.was
    }
    /// Starts again from `current`, and keeps what the person changed.
    fn rebase(&mut self, typed: &Self) {
        if typed.changed() {
            self.value = typed.value.clone();
        }
    }
}

type Parts = [Entry; 4];

fn draft(parts: &Parts, pick: fn(&Entry) -> &String) -> LawyerDraft {
    let [name, lso_number, phone, email] = parts.each_ref().map(|part| pick(part).trim().to_owned());
    LawyerDraft { name, lso_number, phone, email }
}

#[derive(Clone, Default)]
struct Values {
    name: Entry,
    address: Entry,
    lawyers: Vec<(String, Parts)>,
    new: Parts,
}

impl Values {
    fn shown(settings: &FirmSettings) -> Self {
        let lawyer = |l: &Lawyer| (l.id.clone(), [&l.name, &l.lso_number, &l.phone, &l.email].map(|part| Entry::shown(part)));
        Self {
            name: Entry::shown(settings.firm_name.as_deref().unwrap_or_default()),
            address: Entry::shown(settings.firm_address.as_deref().unwrap_or_default()),
            lawyers: settings.lawyers.iter().map(lawyer).collect(),
            new: Parts::default(),
        }
    }

    fn typed(fields: &Fields) -> Self {
        let parts = |prefix: &str| PARTS.map(|(part, _)| Entry::typed(fields, &format!("{prefix}.{part}")));
        // The order of the page. An ID that the store does not have makes the save stale.
        let order = fields.get("lawyers").map(String::as_str).unwrap_or_default();
        let mut seen = BTreeSet::new();
        let ids = order.split(' ').filter(|id| crate::firm_sign::valid_hex32(id) && seen.insert(*id));
        Self {
            name: Entry::typed(fields, "name"),
            address: Entry::typed(fields, "address"),
            lawyers: ids.map(|id| (id.to_owned(), parts(&format!("lawyer.{id}")))).collect(),
            new: parts("new"),
        }
    }

    /// The stored values, with each change that the person made. The changes for a removed lawyer go to the new one.
    fn rebased(&self, settings: &FirmSettings) -> Self {
        let mut next = Self::shown(settings);
        next.name.rebase(&self.name);
        next.address.rebase(&self.address);
        next.new = self.new.clone();
        for (id, typed) in &self.lawyers {
            if let Some((_, parts)) = next.lawyers.iter_mut().find(|(current, _)| current == id) {
                parts.iter_mut().zip(typed).for_each(|(part, typed)| part.rebase(typed));
            } else if typed.iter().any(Entry::changed) && !next.adds() {
                next.new = typed.clone().map(|part| Entry { value: part.value, was: String::new() });
            }
        }
        next
    }

    fn adds(&self) -> bool {
        self.new.iter().any(|part| !part.value.trim().is_empty())
    }

    /// The values that the page showed.
    fn was(&self) -> FirmDetails {
        let set = |value: &str| (!value.is_empty()).then(|| value.to_owned());
        FirmDetails {
            name: set(&self.name.was),
            address: set(&self.address.was),
            lawyers: self.lawyers.iter().map(|(id, parts)| draft(parts, |part| &part.was).to_lawyer(id.clone())).collect(),
        }
    }

    /// The values to save, or every problem with the control that has it.
    fn check(&self) -> Result<(FirmDetails, Option<LawyerDraft>), Errors> {
        let mut errors = Errors::new();
        let mut problem = |control: String, error: SettingsError| {
            let message = match error {
                SettingsError::InvalidField(e) => e.message,
                _ => SAVE_FAILED.to_owned(),
            };
            errors.push((control, message));
        };
        let name = self.name.value.trim().to_owned();
        if let Err(why) = validate_firm_name(&name) {
            let message = if name.is_empty() { "Enter the firm name.".to_owned() } else { format!("The {why}.") };
            problem("name".into(), SettingsError::InvalidField(crate::firm_settings::ValidationError { field: "name", message }));
        }
        // A firm can save its name before it has the address. It cannot remove a saved address.
        let address = if self.address.value.trim().is_empty() && self.address.was.is_empty() {
            None
        } else {
            validate_address(&self.address.value).map_err(|e| problem("address".into(), e)).ok()
        };
        let mut check = |prefix: String, parts: &Parts| {
            let typed = draft(parts, |part| &part.value);
            validate_lawyer(&typed)
                .map_err(|e| {
                    let part = if let SettingsError::InvalidField(e) = &e { e.field } else { "name" };
                    problem(format!("{prefix}.{part}"), e);
                })
                .unwrap_or(typed)
        };
        let lawyers: Vec<Lawyer> = self.lawyers.iter().map(|(id, parts)| check(format!("lawyer.{id}"), parts).to_lawyer(id.clone())).collect();
        let added = self.adds().then(|| check("new".into(), &self.new));
        let mut numbers = BTreeSet::new();
        let rows = lawyers.iter().map(|l| (format!("lawyer.{}", l.id), &l.lso_number)).chain(added.iter().map(|l| ("new".into(), &l.lso_number)));
        for (prefix, number) in rows {
            if !number.is_empty() && !numbers.insert(number.to_ascii_lowercase()) {
                errors.push((format!("{prefix}.lso_number"), "Another lawyer already has this LSO number.".into()));
            }
        }
        if errors.is_empty() { Ok((FirmDetails { name: Some(name), address, lawyers }, added)) } else { Err(errors) }
    }
}

type Errors = Vec<(String, String)>;

const SAVE_FAILED: &str = "Linchpin could not save the firm details. Try again.";

/// The controls of the form. `control` is the form name, and its ID starts with "firm-".
struct Controls<'a>(&'a Errors);

impl Controls<'_> {
    fn has_error(&self, prefix: &str) -> bool {
        self.0.iter().any(|(control, _)| control.starts_with(prefix))
    }

    fn input(&self, control: &str, key: Option<&str>, entry: &Entry) -> String {
        let id = format!("firm-{control}");
        let (label, help, max, _) = match key {
            Some(key) => field_meta(key),
            None => ("Firm name".to_owned(), String::new(), Some(crate::firm_settings::FIRM_NAME_MAX_CHARS), None),
        };
        let error = self.0.iter().find(|(name, _)| name == control).map(|(_, message)| message);
        let aria = if error.is_some() { format!(" aria-invalid=\"true\" aria-describedby=\"err-{id}\"") } else { String::new() };
        let value = html_escape(&entry.value);
        let common = format!("id=\"{id}\" name=\"{control}\" maxlength=\"{}\" autocomplete=\"off\"{aria}", max.unwrap_or(400));
        // No control here is "required": a browser cannot show that message in a closed section. The server checks each one.
        let element = if control == "address" {
            format!("<textarea {common} rows=\"5\">\n{value}</textarea>")
        } else {
            format!("<input {common} type=\"text\" value=\"{value}\">")
        };
        let mut note = if help.is_empty() { String::new() } else { format!("<p class=\"muted\">{}</p>", html_escape(&help)) };
        if let Some(message) = error {
            note += &Message::bad(&html_escape(message)).id(&format!("err-{id}")).to_string();
        }
        let was = format!("<input type=\"hidden\" name=\"was.{control}\" value=\"{}\">", html_escape(&entry.was));
        field(&id, &html_escape(&label), &element, &note) + &was
    }

    fn lawyer(&self, prefix: &str, parts: &Parts) -> String {
        let fields: String = PARTS.iter().zip(parts).map(|((part, key), entry)| self.input(&format!("{prefix}.{part}"), Some(key), entry)).collect();
        format!("<div class=\"field-row\">{fields}</div>")
    }
}

fn form(values: &Values, errors: &Errors, from: From) -> String {
    let controls = Controls(errors);
    let ids: Vec<&str> = values.lawyers.iter().map(|(id, _)| id.as_str()).collect();
    let columns =
        [Column::Name("Name"), Column::Fact("LSO number"), Column::Detail("Telephone"), Column::Detail("Email"), Column::Actions("Actions")];
    // The row has the saved values. The typed ones are in the fields below it.
    let rows = values.lawyers.iter().map(|(id, parts)| {
        let prefix = format!("lawyer.{id}");
        let mut cells = parts.each_ref().map(|part| html_escape(&part.was)).to_vec();
        let name = cells[0].clone();
        cells.push(format!(
            "<a href=\"/app/admin/firm/lawyer/remove?id={id}\" class=\"row-action\" data-delete aria-label=\"Remove {name}\">{}</a>",
            action_label(Icon::Bin, "Remove")
        ));
        let open = controls.has_error(&prefix) || parts.iter().any(Entry::changed);
        (cells, Editor { name, fields: controls.lawyer(&prefix, parts), open })
    });
    let lawyers = if values.lawyers.is_empty() { empty("No lawyers yet.") } else { edit_table("h-lawyers", &columns, rows) };
    let open = if values.adds() { " open" } else { "" };
    format!(
        "<form method=\"post\" action=\"/app/admin/firm/save\" data-guard>{from}<input type=\"hidden\" name=\"lawyers\" value=\"{ids}\">\
         <div class=\"field-row\">{name}{address}</div><h3 id=\"h-lawyers\">Lawyers</h3>{lawyers}\
         <details class=\"reveal\"{open}><summary class=\"quiet-button\">{plus}Add a lawyer</summary>{new}</details>\
         <p>{save}</p></form>",
        from = from.field(),
        ids = ids.join(" "),
        name = controls.input("name", None, &values.name),
        address = controls.input("address", Some("lawyer_address"), &values.address),
        plus = super::icons::icon(Icon::Plus),
        new = controls.lawyer("new", &values.new),
        save = Button::main("Save firm details").submit()
    )
}

/// The page that has the form, so that a save returns to it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum From {
    Page,
    Onboarding,
}

impl From {
    pub(super) fn read(value: Option<&str>) -> Self {
        if value == Some("onboarding") { Self::Onboarding } else { Self::Page }
    }
    pub(super) fn back(self, step: &str) -> String {
        match self {
            Self::Page => String::new(),
            Self::Onboarding => format!(r#"<p><a href="/app/admin/onboarding?step={step}#step-{step}">Back to setup</a></p>"#),
        }
    }
    pub(super) fn field(self) -> &'static str {
        match self {
            Self::Page => "",
            Self::Onboarding => "<input type=\"hidden\" name=\"from\" value=\"onboarding\">",
        }
    }
}

async fn read(s: &AppState) -> Result<FirmSettings, &'static str> {
    let store = s.firm_settings.clone().ok_or("Firm settings are not configured on this server.")?;
    const UNREADABLE: &str = "Linchpin cannot read the firm details. Your saved details are not changed.";
    tokio::task::spawn_blocking(move || store.read()).await.map_err(|_| UNREADABLE)?.map_err(|_| UNREADABLE)
}

/// The form with the saved values, or why it cannot open.
async fn saved_form(s: &AppState, from: From) -> String {
    match read(s).await {
        Ok(settings) => form(&Values::shown(&settings), &Errors::new(), from),
        Err(why) => Message::warn(why).to_string(),
    }
}

#[derive(serde::Deserialize)]
pub(super) struct DoneQuery {
    from: Option<String>,
    done: Option<String>,
}

pub(super) async fn show(State(s): State<AppState>, headers: HeaderMap, Query(q): Query<DoneQuery>) -> Response {
    let (token, _) = match admin_gate(&s, &headers).await {
        Ok(admin) => admin,
        Err(r) => return *r,
    };
    let note = match q.done.as_deref() {
        Some("saved") => Message::good("Firm details saved.").to_string(),
        Some("removed") => Message::good("Lawyer removed.").to_string(),
        _ => String::new(),
    };
    let from = From::read(q.from.as_deref());
    let body = note + &from.back("firm") + &saved_form(&s, from).await;
    navigation(firm_page(&s, &token, StatusCode::OK, &body).await, &headers, &session_tag(&token))
}

async fn firm_page(s: &AppState, token: &str, status: StatusCode, body: &str) -> Response {
    let shell = Shell::new(s, read_firm_name(s).await).signed_in(token);
    page(status, "Firm details", PAGE, &shell, &format!("<h1>Firm details</h1><section class=\"card\">{body}</section>"))
}

fn redirect(to: &str) -> Response {
    (StatusCode::SEE_OTHER, [(header::LOCATION, to)]).into_response()
}

async fn gate(s: &AppState, headers: &HeaderMap) -> Result<(String, String), Box<Response>> {
    let admin = admin_gate(s, headers).await?;
    if !exact_origin(headers, &s.expected_hostname) {
        return Err(Box::new((StatusCode::FORBIDDEN, "cross-origin request refused").into_response()));
    }
    Ok(admin)
}

/// `POST /app/admin/firm/save`: checks everything, then saves everything in one write.
pub(super) async fn save(State(s): State<AppState>, headers: HeaderMap, Form(fields): Form<Fields>) -> Response {
    let (token, user) = match gate(&s, &headers).await {
        Ok(admin) => admin,
        Err(r) => return *r,
    };
    let from = From::read(fields.get("from").map(String::as_str));
    let typed = Values::typed(&fields);
    let answer = async |status, note: Message, values: &Values, errors: &Errors| {
        let body = format!("{note}{}{}", from.back("firm"), form(values, errors, from));
        firm_page(&s, &token, status, &body).await
    };
    let Some(store) = s.firm_settings.clone() else {
        return answer(StatusCode::SERVICE_UNAVAILABLE, Message::warn("Firm settings are not configured on this server."), &typed, &Errors::new())
            .await;
    };
    let (new, added) = match typed.check() {
        Ok(checked) => checked,
        Err(errors) => {
            let note = Message::bad("Nothing is saved yet. Correct the marked fields, then save again.").focused();
            return answer(StatusCode::UNPROCESSABLE_ENTITY, note, &typed, &errors).await;
        }
    };
    let (was, actor) = (typed.was(), user.clone());
    let saved = tokio::task::spawn_blocking(move || store.save_details(&was, new, added.as_ref(), &actor)).await;
    match saved {
        Ok(Ok(_)) => {
            log::info!("firm details updated by {user}");
            redirect(match from {
                From::Page => "/app/admin/firm?done=saved",
                From::Onboarding => "/app/admin/onboarding?done=firm",
            })
        }
        Ok(Err(SettingsError::Stale)) => match read(&s).await {
            Ok(settings) => {
                let note = Message::warn(
                    "Another administrator changed the firm details after you opened this page. Nothing is saved yet. Your changes are below with the current details. Check them, then save again.",
                )
                .focused();
                answer(StatusCode::CONFLICT, note, &typed.rebased(&settings), &Errors::new()).await
            }
            Err(why) => answer(StatusCode::SERVICE_UNAVAILABLE, Message::bad(why).focused(), &typed, &Errors::new()).await,
        },
        Ok(Err(error)) => {
            let message = match error {
                SettingsError::TooLarge => "The firm settings record is full. Your change was not saved.".to_owned(),
                SettingsError::InvalidField(e) => html_escape(&e.message),
                _ => SAVE_FAILED.to_owned(),
            };
            answer(StatusCode::SERVICE_UNAVAILABLE, Message::bad(&message).focused(), &typed, &Errors::new()).await
        }
        Err(_) => answer(StatusCode::SERVICE_UNAVAILABLE, Message::bad(SAVE_FAILED).focused(), &typed, &Errors::new()).await,
    }
}

// ── Remove a lawyer: a confirm page, then the removal ────────────────────────

#[derive(serde::Deserialize)]
pub(super) struct RemoveQuery {
    id: String,
}

fn back(message: Message) -> String {
    format!("{message}<p><a href=\"{PAGE}\">Back to Firm details</a></p>")
}

pub(super) async fn remove_confirm(State(s): State<AppState>, headers: HeaderMap, Query(q): Query<RemoveQuery>) -> Response {
    let (token, _) = match admin_gate(&s, &headers).await {
        Ok(admin) => admin,
        Err(r) => return *r,
    };
    let settings = match read(&s).await {
        Ok(settings) => settings,
        Err(why) => return firm_page(&s, &token, StatusCode::SERVICE_UNAVAILABLE, &back(Message::warn(why))).await,
    };
    let Some(lawyer) = settings.lawyers.iter().find(|l| l.id == q.id) else {
        return firm_page(&s, &token, StatusCode::NOT_FOUND, &back(Message::info("That lawyer is not on the list."))).await;
    };
    let expected = LawyerDraft::from_lawyer(lawyer);
    let Some(review) = s.firm_reviews.issue(session_tag(&token), Action::LawyerRemove { id: lawyer.id.clone(), expected }) else {
        let note = back(Message::warn("Linchpin could not start the confirmation. Try again."));
        return firm_page(&s, &token, StatusCode::SERVICE_UNAVAILABLE, &note).await;
    };
    let rows: String = PARTS
        .iter()
        .zip([&lawyer.name, &lawyer.lso_number, &lawyer.phone, &lawyer.email])
        .map(|((_, key), value)| format!("<dt>{}</dt><dd>{}</dd>", html_escape(&field_meta(key).0), html_escape(value)))
        .collect();
    let body = format!(
        "<h2>Remove this lawyer?</h2><dl>{rows}</dl><form method=\"post\" action=\"/app/admin/firm/lawyer/remove\">\
         <input type=\"hidden\" name=\"id\" value=\"{}\"><input type=\"hidden\" name=\"review\" value=\"{review}\">\
         <p>{} <a href=\"{PAGE}\">Cancel</a></p></form>",
        html_escape(&lawyer.id),
        Button::danger("Remove lawyer").submit()
    );
    firm_page(&s, &token, StatusCode::OK, &body).await
}

#[derive(serde::Deserialize)]
pub(super) struct RemoveForm {
    id: String,
    review: String,
}

pub(super) async fn remove(State(s): State<AppState>, headers: HeaderMap, Form(f): Form<RemoveForm>) -> Response {
    let (token, user) = match gate(&s, &headers).await {
        Ok(admin) => admin,
        Err(r) => return *r,
    };
    let settings = match read(&s).await {
        Ok(settings) => settings,
        Err(why) => return firm_page(&s, &token, StatusCode::SERVICE_UNAVAILABLE, &back(Message::warn(why))).await,
    };
    let Some(expected) = settings.lawyers.iter().find(|l| l.id == f.id).map(LawyerDraft::from_lawyer) else {
        return firm_page(&s, &token, StatusCode::CONFLICT, &back(Message::info("That lawyer has already been removed."))).await;
    };
    let action = Action::LawyerRemove { id: f.id.clone(), expected: expected.clone() };
    let stale = || back(Message::warn("The confirmation expired, or the lawyer changed. Start the removal again."));
    // The review has the values that the person saw.
    if !s.firm_reviews.take(&f.review, &session_tag(&token), &action) {
        return firm_page(&s, &token, StatusCode::CONFLICT, &stale()).await;
    }
    let Some(store) = s.firm_settings.clone() else { return StatusCode::SERVICE_UNAVAILABLE.into_response() };
    let actor = user.clone();
    match tokio::task::spawn_blocking(move || store.remove_lawyer(&f.id, &expected, &actor)).await {
        Ok(Ok(_)) => {
            log::info!("lawyer removed by {user}");
            redirect("/app/admin/firm?done=removed")
        }
        Ok(Err(SettingsError::Stale)) => firm_page(&s, &token, StatusCode::CONFLICT, &stale()).await,
        _ => firm_page(&s, &token, StatusCode::SERVICE_UNAVAILABLE, &back(Message::bad(SAVE_FAILED))).await,
    }
}
