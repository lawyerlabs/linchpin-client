//! Firm address and lawyer roster on the Firm details page. Server-rendered, no JavaScript.

use super::{Action, AppState, Shell, admin_gate, html_escape, origin_ok, page, read_firm_name, session_tag};
use crate::firm_settings::{FirmSettings, LawyerDraft, SettingsError, ValidationError, field_meta, validate_address, validate_lawyer};
use axum::{
    Form,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};

#[derive(Debug, serde::Deserialize)]
pub(crate) struct LawyerValues {
    name: String,
    lso_number: String,
    phone: String,
    email: String,
}
impl LawyerValues {
    fn draft(&self) -> LawyerDraft {
        LawyerDraft { name: self.name.clone(), lso_number: self.lso_number.clone(), phone: self.phone.clone(), email: self.email.clone() }
    }
}

#[derive(Debug, serde::Deserialize)]
pub(crate) struct Expected {
    expected_name: String,
    expected_lso_number: String,
    expected_phone: String,
    expected_email: String,
}
impl Expected {
    /// The one conversion from expected_* form fields to a `LawyerDraft`.
    fn draft(&self) -> LawyerDraft {
        LawyerDraft {
            name: self.expected_name.clone(),
            lso_number: self.expected_lso_number.clone(),
            phone: self.expected_phone.clone(),
            email: self.expected_email.clone(),
        }
    }
}

/// Browsers send line breaks in hidden/textarea fields as CRLF; stored values use LF.
fn norm_line_breaks(s: &str) -> String {
    s.replace("\r\n", "\n")
}

#[derive(Debug, serde::Deserialize)]
pub(crate) struct AddressForm {
    address: String,
    expected_address: String,
    expected_set: String,
}
#[derive(Debug, serde::Deserialize)]
pub(crate) struct AddressConfirm {
    address: String,
    expected_address: String,
    expected_set: String,
    review: String,
}
impl AddressForm {
    fn expected(&self) -> Option<String> {
        (self.expected_set == "1").then(|| norm_line_breaks(&self.expected_address))
    }
}
impl AddressConfirm {
    fn expected(&self) -> Option<String> {
        (self.expected_set == "1").then(|| norm_line_breaks(&self.expected_address))
    }
}
#[derive(Debug, serde::Deserialize)]
pub(crate) struct AddForm {
    #[serde(flatten)]
    values: LawyerValues,
}
#[derive(Debug, serde::Deserialize)]
pub(crate) struct AddConfirm {
    #[serde(flatten)]
    values: LawyerValues,
    review: String,
}
#[derive(Debug, serde::Deserialize)]
pub(crate) struct EditForm {
    id: String,
    #[serde(flatten)]
    values: LawyerValues,
    #[serde(flatten)]
    expected: Expected,
}
impl EditForm {
    fn expected(&self) -> LawyerDraft {
        self.expected.draft()
    }
}
#[derive(Debug, serde::Deserialize)]
pub(crate) struct EditConfirm {
    id: String,
    #[serde(flatten)]
    values: LawyerValues,
    #[serde(flatten)]
    expected: Expected,
    review: String,
}
impl EditConfirm {
    fn expected(&self) -> LawyerDraft {
        self.expected.draft()
    }
}
#[derive(Debug, serde::Deserialize)]
pub(crate) struct RemoveForm {
    id: String,
    #[serde(flatten)]
    expected: Expected,
}
impl RemoveForm {
    fn expected(&self) -> LawyerDraft {
        self.expected.draft()
    }
}
#[derive(Debug, serde::Deserialize)]
pub(crate) struct RemoveConfirm {
    id: String,
    #[serde(flatten)]
    expected: Expected,
    review: String,
}
impl RemoveConfirm {
    fn expected(&self) -> LawyerDraft {
        self.expected.draft()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StoreState {
    NotConfigured,
    Unavailable,
}

/// Which form an error belongs to.
#[derive(Clone, PartialEq, Eq)]
enum Target {
    Address,
    Add,
    Edit(String),
}
impl Target {
    fn prefix(&self) -> String {
        match self {
            Target::Address => "address".into(),
            Target::Add => "lawyer-add".into(),
            // The ID comes from the submitted form, so escape it for use in HTML attributes.
            Target::Edit(id) => format!("lawyer-{}", html_escape(id)),
        }
    }
}

#[derive(Default)]
struct Typed {
    address: Option<String>,
    add: Option<LawyerDraft>,
    edit: Option<(String, LawyerDraft)>,
}

struct View {
    state: Result<FirmSettings, StoreState>,
    error: Option<(Target, ValidationError)>,
    typed: Typed,
    note: Option<String>,
    saved: bool,
}
impl View {
    fn new(error: Option<(Target, ValidationError)>, typed: Typed) -> Self {
        Self { state: Ok(FirmSettings::default()), error, typed, note: None, saved: false }
    }
    fn empty() -> Self {
        Self::new(None, Typed::default())
    }
}

async fn read_view(s: &AppState) -> Result<FirmSettings, StoreState> {
    let Some(store) = s.firm_settings.clone() else { return Err(StoreState::NotConfigured) };
    tokio::task::spawn_blocking(move || store.read()).await.map_err(|_| StoreState::Unavailable)?.map_err(|_| StoreState::Unavailable)
}

async fn gate(s: &AppState, headers: &HeaderMap) -> Result<(String, String), Box<Response>> {
    let (t, u) = admin_gate(s, headers).await?;
    if !origin_ok(headers, &s.expected_hostname) {
        return Err(Box::new((StatusCode::FORBIDDEN, "cross-origin request refused").into_response()));
    }
    Ok((t, u))
}

/// Maps a validation/store error to (status, View error) for one form.
fn fail(status: StatusCode, target: Target, e: SettingsError, typed: Typed) -> (StatusCode, View) {
    let err = match e {
        SettingsError::InvalidField(_) | SettingsError::DuplicateLso | SettingsError::TooLarge => (status, store_error_view(&e, &target)),
        other => (StatusCode::SERVICE_UNAVAILABLE, store_error_view(&other, &target)),
    };
    (err.0, View::new(Some((target, err.1)), typed))
}
fn store_error_view(e: &SettingsError, target: &Target) -> ValidationError {
    let field = match target {
        Target::Address => "address",
        _ => "name",
    };
    match e {
        SettingsError::InvalidField(v) => v.clone(),
        SettingsError::DuplicateLso => ValidationError { field: "lso_number", message: "Another lawyer already has this LSO number.".into() },
        SettingsError::TooLarge => {
            ValidationError { field, message: "The firm settings record is too large to save. Remove a lawyer and try again.".into() }
        }
        _ => ValidationError { field, message: "Could not save. The stored record could not be read.".into() },
    }
}
fn busy(target: Target, typed: Typed) -> (StatusCode, View) {
    let field = if matches!(target, Target::Address) { "address" } else { "name" };
    (StatusCode::SERVICE_UNAVAILABLE, View::new(Some((target, ValidationError { field, message: "The server is busy. Try again.".into() })), typed))
}

fn msg_view(status: StatusCode, target: Target, field: &'static str, message: &str, typed: Typed) -> (StatusCode, View) {
    (status, View::new(Some((target, ValidationError { field, message: message.into() })), typed))
}
fn err_html(prefix: &str, field: &str, error: &Option<(Target, ValidationError)>) -> String {
    match error.as_ref().filter(|(t, e)| t.prefix() == prefix && e.field == field) {
        Some((_, e)) => format!("<p id=\"err-{prefix}-{field}\" role=\"alert\" class=\"error\">{}</p>", html_escape(&e.message)),
        None => String::new(),
    }
}
fn aria(prefix: &str, field: &str, error: &Option<(Target, ValidationError)>) -> String {
    if error.as_ref().is_some_and(|(t, e)| t.prefix() == prefix && e.field == field) {
        format!(" aria-invalid=\"true\" aria-describedby=\"err-{prefix}-{field}\"")
    } else {
        String::new()
    }
}
fn lawyer_inputs(prefix: &str, d: &LawyerDraft, error: &Option<(Target, ValidationError)>) -> String {
    let mut out = String::new();
    for (input, key, value) in [
        ("name", "lawyer_name", &d.name),
        ("lso_number", "lawyer_lso_number", &d.lso_number),
        ("phone", "lawyer_phone", &d.phone),
        ("email", "lawyer_email", &d.email),
    ] {
        let (label, help, max, _) = field_meta(key);
        let id = format!("{prefix}-{input}");
        let help_p = if help.is_empty() { String::new() } else { format!(" <span class=\"muted\">{}</span>", html_escape(&help)) };
        out.push_str(&err_html(prefix, input, error));
        out.push_str(&format!(
            "<p><label for=\"{id}\">{label}</label>{help_p}<br><input id=\"{id}\" name=\"{input}\" type=\"text\" required maxlength=\"{}\" autocomplete=\"off\" value=\"{}\"{}></p>",
            max.unwrap_or(200),
            html_escape(value),
            aria(prefix, input, error),
        ));
    }
    out
}
fn hidden_expected(d: &LawyerDraft) -> String {
    format!(
        "<input type=\"hidden\" name=\"expected_name\" value=\"{}\"><input type=\"hidden\" name=\"expected_lso_number\" value=\"{}\"><input type=\"hidden\" name=\"expected_phone\" value=\"{}\"><input type=\"hidden\" name=\"expected_email\" value=\"{}\">",
        html_escape(&d.name),
        html_escape(&d.lso_number),
        html_escape(&d.phone),
        html_escape(&d.email),
    )
}
fn hidden_values(d: &LawyerDraft) -> String {
    format!(
        "<input type=\"hidden\" name=\"name\" value=\"{}\"><input type=\"hidden\" name=\"lso_number\" value=\"{}\"><input type=\"hidden\" name=\"phone\" value=\"{}\"><input type=\"hidden\" name=\"email\" value=\"{}\">",
        html_escape(&d.name),
        html_escape(&d.lso_number),
        html_escape(&d.phone),
        html_escape(&d.email),
    )
}

fn address_form(settings: Option<&FirmSettings>, view: &View) -> String {
    let (label, help, max, _) = field_meta("lawyer_address");
    let help_p = if help.is_empty() { String::new() } else { format!(" <span class=\"muted\">{}</span>", html_escape(&help)) };
    let value = view.typed.address.clone().unwrap_or_else(|| settings.and_then(|s| s.firm_address.clone()).unwrap_or_default());
    let (exp_set, exp_addr) = match settings.and_then(|s| s.firm_address.as_ref()) {
        Some(a) => ("1", html_escape(a)),
        None => ("0", String::new()),
    };
    format!(
        "{}<form method=\"post\" action=\"/app/admin/firm/address\" data-guard>\
         <input type=\"hidden\" name=\"expected_address\" value=\"{exp_addr}\"><input type=\"hidden\" name=\"expected_set\" value=\"{exp_set}\">\
         <p><label for=\"firm-address\">{label}</label>{help_p}</p>\
         <p><textarea id=\"firm-address\" name=\"address\" required maxlength=\"{}\" rows=\"5\"{}>{}</textarea></p>\
         <p><button type=\"submit\">Save firm address</button></p></form>",
        err_html("address", "address", &view.error),
        max.unwrap_or(400),
        aria("address", "address", &view.error),
        html_escape(&value),
    )
}
fn add_form(view: &View) -> String {
    let d = view.typed.add.clone().unwrap_or_default();
    format!(
        "<h3>Add a lawyer</h3><form method=\"post\" action=\"/app/admin/firm/lawyer/add\" data-guard>{}<p><button type=\"submit\">Add lawyer</button></p></form>",
        lawyer_inputs("lawyer-add", &d, &view.error),
    )
}
fn edit_form(id: &str, current: &LawyerDraft, typed: Option<&LawyerDraft>, view: &View) -> String {
    let prefix = Target::Edit(id.to_owned()).prefix();
    let shown = typed.cloned().unwrap_or_else(|| current.clone());
    format!(
        "<form method=\"post\" action=\"/app/admin/firm/lawyer/edit\" data-guard><input type=\"hidden\" name=\"id\" value=\"{}\">{}{}<p><button type=\"submit\">Save changes to {name} ({lso})</button></p></form>",
        html_escape(id),
        hidden_expected(current),
        lawyer_inputs(&prefix, &shown, &view.error),
        name = html_escape(&current.name),
        lso = html_escape(&current.lso_number),
    )
}
fn remove_form(id: &str, current: &LawyerDraft) -> String {
    format!(
        "<form method=\"post\" action=\"/app/admin/firm/lawyer/remove\" data-guard><input type=\"hidden\" name=\"id\" value=\"{}\">{}\
         <p><button type=\"submit\">Remove {name} ({lso})</button></p></form>",
        html_escape(id),
        hidden_expected(current),
        name = html_escape(&current.name),
        lso = html_escape(&current.lso_number),
    )
}

fn render(view: &View) -> String {
    let banner = match &view.state {
        Err(StoreState::NotConfigured) => {
            "<p role=\"alert\">Firm settings are not configured. Firm settings exist only when Sign is configured.</p>".to_owned()
        }
        Err(StoreState::Unavailable) => "<p role=\"alert\">Firm address and lawyers are unavailable.</p>".to_owned(),
        Ok(_) => String::new(),
    };
    let saved_html = if view.saved { "<p id=\"details-saved\" role=\"status\">Saved.</p>" } else { "" };
    let note_html = view.note.as_ref().map_or(String::new(), |n| format!("<p role=\"status\">{}</p>", html_escape(n)));
    let back = if view.error.is_some() || view.note.is_some() { "<p><a href=\"/app/admin/firm\">Back to Firm details</a></p>" } else { "" };
    let mut out = format!(
        "<section class=\"card\" aria-labelledby=\"h-details\"><h2 id=\"h-details\">Firm address and lawyers</h2>{banner}{saved_html}{note_html}{back}"
    );
    match &view.state {
        Err(_) => {
            // Banner only, plus the one form the user submitted, with typed values.
            if view.typed.address.is_some() {
                out.push_str(&address_form(None, view));
            }
            if view.typed.add.is_some() {
                out.push_str(&add_form(view));
            }
            if let Some((id, typed)) = &view.typed.edit {
                out.push_str(&format!("<h4>Editing lawyer</h4>{}", edit_form(id, typed, Some(typed), view)));
            }
        }
        Ok(settings) => {
            out.push_str(&address_form(Some(settings), view));
            out.push_str("<h3>Lawyers</h3>");
            if settings.lawyers.is_empty() {
                out.push_str("<p>No lawyers yet.</p>");
            }
            for l in &settings.lawyers {
                let current = LawyerDraft::from_lawyer(l);
                let typed = view.typed.edit.as_ref().filter(|(id, _)| *id == l.id).map(|(_, t)| t.clone());
                out.push_str(&format!(
                    "<h4>{}</h4><p>{} · {} · {}</p>",
                    html_escape(&l.name),
                    html_escape(&l.lso_number),
                    html_escape(&l.phone),
                    html_escape(&l.email)
                ));
                out.push_str(&edit_form(&l.id, &current, typed.as_ref(), view));
                out.push_str(&remove_form(&l.id, &current));
            }
            out.push_str(&add_form(view));
        }
    }
    out.push_str("</section>");
    out
}

async fn details_page(s: &AppState, status: StatusCode, mut view: View) -> Response {
    view.state = read_view(s).await;
    // The lawyer was removed during the edit: keep the typed values in the Add form.
    if let Ok(settings) = &view.state
        && let Some((_, typed)) = view.typed.edit.take_if(|(id, _)| !settings.lawyers.iter().any(|l| l.id == *id))
    {
        view.typed.add = Some(typed);
        view.note = Some("That lawyer was removed. Your entry is in the Add a lawyer form below.".into());
        view.error = view.error.map(|(_, e)| (Target::Add, e));
    }
    let firm = read_firm_name(s).await;
    page(status, "Firm details", "admin", &Shell::new(s, firm), &format!("<h1>Firm details</h1>{}", render(&view)))
}
async fn respond(s: &AppState, result: (StatusCode, View)) -> Response {
    details_page(s, result.0, result.1).await
}

pub(crate) async fn section(s: &AppState) -> String {
    let mut view = View::empty();
    view.state = read_view(s).await;
    render(&view)
}

async fn confirm_response(s: &AppState, heading: &str, rows: &str, action: &str, hidden: &str, button: &str) -> Response {
    let firm = read_firm_name(s).await;
    let body = format!(
        "<h1>Firm details</h1><section class=\"card\" aria-labelledby=\"h-confirm\"><h2 id=\"h-confirm\">{}</h2><dl>{}</dl>\
         <form method=\"post\" action=\"{}\" data-guard>{}<p><button type=\"submit\">{}</button> <a href=\"/app/admin/firm\">Cancel</a></p></form></section>",
        html_escape(heading),
        rows,
        html_escape(action),
        hidden,
        html_escape(button),
    );
    page(StatusCode::OK, "Firm details", "admin", &Shell::new(s, firm), &body)
}
fn row(label: &str, value: &str) -> String {
    format!("<dt>{label}</dt><dd>{}</dd>", html_escape(value).replace('\n', "<br>"))
}
fn lawyer_rows(d: &LawyerDraft) -> String {
    format!(
        "{}{}{}{}",
        row(&field_meta("lawyer_name").0, &d.name),
        row(&field_meta("lawyer_lso_number").0, &d.lso_number),
        row(&field_meta("lawyer_phone").0, &d.phone),
        row(&field_meta("lawyer_email").0, &d.email),
    )
}
fn change_rows(expected: &LawyerDraft, new: &LawyerDraft) -> String {
    format!(
        "{}{}{}{}",
        row(&field_meta("lawyer_name").0, &format!("{} → {}", expected.name, new.name)),
        row(&field_meta("lawyer_lso_number").0, &format!("{} → {}", expected.lso_number, new.lso_number)),
        row(&field_meta("lawyer_phone").0, &format!("{} → {}", expected.phone, new.phone)),
        row(&field_meta("lawyer_email").0, &format!("{} → {}", expected.email, new.email)),
    )
}

pub(crate) async fn address(State(s): State<AppState>, headers: HeaderMap, Form(f): Form<AddressForm>) -> Response {
    let (token, _) = match gate(&s, &headers).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let typed = Typed { address: Some(f.address.clone()), ..Default::default() };
    let address = match validate_address(&f.address) {
        Ok(a) => a,
        Err(e) => return respond(&s, fail(StatusCode::UNPROCESSABLE_ENTITY, Target::Address, e, typed)).await,
    };
    let expected = f.expected();
    let Some(review) = s.firm_reviews.issue(session_tag(&token), Action::Address { address: address.clone(), expected: expected.clone() }) else {
        return respond(&s, busy(Target::Address, typed)).await;
    };
    let hidden = format!(
        "<input type=\"hidden\" name=\"address\" value=\"{}\"><input type=\"hidden\" name=\"expected_address\" value=\"{}\"><input type=\"hidden\" name=\"expected_set\" value=\"{}\"><input type=\"hidden\" name=\"review\" value=\"{review}\">",
        html_escape(&address),
        expected.as_deref().map(html_escape).unwrap_or_default(),
        if expected.is_some() { "1" } else { "0" },
    );
    confirm_response(
        &s,
        "Confirm firm address",
        &row(&field_meta("lawyer_address").0, &address),
        "/app/admin/firm/address/confirm",
        &hidden,
        "Confirm firm address",
    )
    .await
}

pub(crate) async fn address_confirm(State(s): State<AppState>, headers: HeaderMap, Form(f): Form<AddressConfirm>) -> Response {
    let (token, user) = match gate(&s, &headers).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let typed = Typed { address: Some(f.address.clone()), ..Default::default() };
    let Some(store) = s.firm_settings.clone() else {
        return respond(
            &s,
            (
                StatusCode::SERVICE_UNAVAILABLE,
                View::new(Some((Target::Address, ValidationError { field: "address", message: "Firm settings are not configured.".into() })), typed),
            ),
        )
        .await;
    };
    let address = match validate_address(&f.address) {
        Ok(a) => a,
        Err(e) => return respond(&s, fail(StatusCode::UNPROCESSABLE_ENTITY, Target::Address, e, typed)).await,
    };
    let expected = f.expected();
    if !s.firm_reviews.take(&f.review, &session_tag(&token), &Action::Address { address: address.clone(), expected: expected.clone() }) {
        return respond(
            &s,
            (
                StatusCode::CONFLICT,
                View::new(
                    Some((
                        Target::Address,
                        ValidationError {
                            field: "address",
                            message: "This confirmation has expired or does not match. Enter the address again.".into(),
                        },
                    )),
                    typed,
                ),
            ),
        )
        .await;
    }
    let actor = user.clone();
    match tokio::task::spawn_blocking(move || store.set_firm_address(&address, &expected, &actor)).await {
        Ok(Ok(_)) => {
            log::info!("firm address updated by {user}");
            let mut v = View::empty();
            v.saved = true;
            details_page(&s, StatusCode::OK, v).await
        }
        Ok(Err(SettingsError::Stale)) => {
            respond(
                &s,
                msg_view(
                    StatusCode::CONFLICT,
                    Target::Address,
                    "address",
                    "The firm address has changed since you started. Your entry is kept below with the current address as the new starting point.",
                    typed,
                ),
            )
            .await
        }
        Ok(Err(e)) => respond(&s, fail(StatusCode::UNPROCESSABLE_ENTITY, Target::Address, e, typed)).await,
        Err(_) => respond(&s, busy(Target::Address, typed)).await,
    }
}

pub(crate) async fn lawyer_add(State(s): State<AppState>, headers: HeaderMap, Form(f): Form<AddForm>) -> Response {
    let (token, _) = match gate(&s, &headers).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let typed = Typed { add: Some(f.values.draft()), ..Default::default() };
    let draft = match validate_lawyer(&f.values.draft()) {
        Ok(d) => d,
        Err(e) => return respond(&s, fail(StatusCode::UNPROCESSABLE_ENTITY, Target::Add, e, typed)).await,
    };
    let Some(review) = s.firm_reviews.issue(session_tag(&token), Action::LawyerAdd(draft.clone())) else {
        return respond(&s, busy(Target::Add, Typed { add: Some(draft), ..Default::default() })).await;
    };
    let hidden = format!("{}<input type=\"hidden\" name=\"review\" value=\"{review}\">", hidden_values(&draft));
    confirm_response(&s, "Confirm adding a lawyer", &lawyer_rows(&draft), "/app/admin/firm/lawyer/add/confirm", &hidden, "Confirm add lawyer").await
}

pub(crate) async fn lawyer_add_confirm(State(s): State<AppState>, headers: HeaderMap, Form(f): Form<AddConfirm>) -> Response {
    let (token, user) = match gate(&s, &headers).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let typed = Typed { add: Some(f.values.draft()), ..Default::default() };
    let Some(store) = s.firm_settings.clone() else {
        return respond(
            &s,
            (
                StatusCode::SERVICE_UNAVAILABLE,
                View::new(Some((Target::Add, ValidationError { field: "name", message: "Firm settings are not configured.".into() })), typed),
            ),
        )
        .await;
    };
    let draft = match validate_lawyer(&f.values.draft()) {
        Ok(d) => d,
        Err(e) => return respond(&s, fail(StatusCode::UNPROCESSABLE_ENTITY, Target::Add, e, typed)).await,
    };
    if !s.firm_reviews.take(&f.review, &session_tag(&token), &Action::LawyerAdd(draft.clone())) {
        return respond(
            &s,
            (
                StatusCode::CONFLICT,
                View::new(
                    Some((
                        Target::Add,
                        ValidationError { field: "name", message: "This confirmation has expired or does not match. Enter the lawyer again.".into() },
                    )),
                    Typed { add: Some(draft), ..Default::default() },
                ),
            ),
        )
        .await;
    }
    let actor = user.clone();
    let value = draft.clone();
    match tokio::task::spawn_blocking(move || store.add_lawyer(&value, &actor)).await {
        Ok(Ok(_)) => {
            log::info!("lawyer added by {user}");
            let mut v = View::empty();
            v.saved = true;
            details_page(&s, StatusCode::OK, v).await
        }
        Ok(Err(e)) => respond(&s, fail(StatusCode::UNPROCESSABLE_ENTITY, Target::Add, e, Typed { add: Some(draft), ..Default::default() })).await,
        Err(_) => respond(&s, busy(Target::Add, Typed { add: Some(draft), ..Default::default() })).await,
    }
}

pub(crate) async fn lawyer_edit(State(s): State<AppState>, headers: HeaderMap, Form(f): Form<EditForm>) -> Response {
    let (token, _) = match gate(&s, &headers).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let typed = Typed { edit: Some((f.id.clone(), f.values.draft())), ..Default::default() };
    let new = match validate_lawyer(&f.values.draft()) {
        Ok(d) => d,
        Err(e) => return respond(&s, fail(StatusCode::UNPROCESSABLE_ENTITY, Target::Edit(f.id.clone()), e, typed)).await,
    };
    let expected = f.expected();
    let Some(review) =
        s.firm_reviews.issue(session_tag(&token), Action::LawyerEdit { id: f.id.clone(), expected: expected.clone(), new: new.clone() })
    else {
        return respond(&s, busy(Target::Edit(f.id.clone()), Typed { edit: Some((f.id.clone(), new)), ..Default::default() })).await;
    };
    let hidden = format!(
        "<input type=\"hidden\" name=\"id\" value=\"{}\">{}{}<input type=\"hidden\" name=\"review\" value=\"{review}\">",
        html_escape(&f.id),
        hidden_values(&new),
        hidden_expected(&expected),
    );
    confirm_response(
        &s,
        "Confirm changes to this lawyer",
        &change_rows(&expected, &new),
        "/app/admin/firm/lawyer/edit/confirm",
        &hidden,
        "Confirm changes",
    )
    .await
}

pub(crate) async fn lawyer_edit_confirm(State(s): State<AppState>, headers: HeaderMap, Form(f): Form<EditConfirm>) -> Response {
    let (token, user) = match gate(&s, &headers).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let typed = Typed { edit: Some((f.id.clone(), f.values.draft())), ..Default::default() };
    let Some(store) = s.firm_settings.clone() else {
        return respond(
            &s,
            (
                StatusCode::SERVICE_UNAVAILABLE,
                View::new(
                    Some((Target::Edit(f.id.clone()), ValidationError { field: "name", message: "Firm settings are not configured.".into() })),
                    typed,
                ),
            ),
        )
        .await;
    };
    let new = match validate_lawyer(&f.values.draft()) {
        Ok(d) => d,
        Err(e) => return respond(&s, fail(StatusCode::UNPROCESSABLE_ENTITY, Target::Edit(f.id.clone()), e, typed)).await,
    };
    let expected = f.expected();
    if !s.firm_reviews.take(&f.review, &session_tag(&token), &Action::LawyerEdit { id: f.id.clone(), expected: expected.clone(), new: new.clone() }) {
        return respond(
            &s,
            (
                StatusCode::CONFLICT,
                View::new(
                    Some((
                        Target::Edit(f.id.clone()),
                        ValidationError { field: "name", message: "This confirmation has expired or does not match. Enter the lawyer again.".into() },
                    )),
                    Typed { edit: Some((f.id.clone(), new)), ..Default::default() },
                ),
            ),
        )
        .await;
    }
    let actor = user.clone();
    let id = f.id.clone();
    let value = new.clone();
    match tokio::task::spawn_blocking(move || store.update_lawyer(&id, &expected, &value, &actor)).await {
        Ok(Ok(_)) => {
            log::info!("lawyer updated by {user}");
            let mut v = View::empty();
            v.saved = true;
            details_page(&s, StatusCode::OK, v).await
        }
        Ok(Err(SettingsError::Stale)) => match read_view(&s).await {
            Ok(cur) if !cur.lawyers.iter().any(|l| l.id == f.id) => {
                // Lawyer removed during edit: typed values go in the Add form.
                let mut v = View::new(None, Typed { add: Some(new), ..Default::default() });
                v.note = Some("That lawyer was removed. Your entry is in the Add a lawyer form below.".into());
                details_page(&s, StatusCode::CONFLICT, v).await
            }
            Ok(_) => {
                respond(
                    &s,
                    msg_view(
                        StatusCode::CONFLICT,
                        Target::Edit(f.id.clone()),
                        "name",
                        "This lawyer has changed since you started. Your entry is kept below with the current values as the new starting point.",
                        Typed { edit: Some((f.id.clone(), new)), ..Default::default() },
                    ),
                )
                .await
            }
            Err(_) => {
                respond(
                    &s,
                    msg_view(
                        StatusCode::SERVICE_UNAVAILABLE,
                        Target::Edit(f.id.clone()),
                        "name",
                        "Could not check the current lawyer list.",
                        Typed { edit: Some((f.id.clone(), new)), ..Default::default() },
                    ),
                )
                .await
            }
        },
        Ok(Err(e)) => {
            respond(
                &s,
                fail(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Target::Edit(f.id.clone()),
                    e,
                    Typed { edit: Some((f.id.clone(), new)), ..Default::default() },
                ),
            )
            .await
        }
        Err(_) => respond(&s, busy(Target::Edit(f.id.clone()), Typed { edit: Some((f.id.clone(), new)), ..Default::default() })).await,
    }
}

pub(crate) async fn lawyer_remove(State(s): State<AppState>, headers: HeaderMap, Form(f): Form<RemoveForm>) -> Response {
    let (token, _) = match gate(&s, &headers).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let expected = f.expected();
    let Some(review) = s.firm_reviews.issue(session_tag(&token), Action::LawyerRemove { id: f.id.clone(), expected: expected.clone() }) else {
        let mut v = View::empty();
        v.note = Some("Could not start confirmation. Try again.".into());
        return details_page(&s, StatusCode::SERVICE_UNAVAILABLE, v).await;
    };
    let hidden = format!(
        "<input type=\"hidden\" name=\"id\" value=\"{}\">{}\n<input type=\"hidden\" name=\"review\" value=\"{review}\">",
        html_escape(&f.id),
        hidden_expected(&expected)
    );
    confirm_response(&s, "Remove this lawyer", &lawyer_rows(&expected), "/app/admin/firm/lawyer/remove/confirm", &hidden, "Confirm removal").await
}

pub(crate) async fn lawyer_remove_confirm(State(s): State<AppState>, headers: HeaderMap, Form(f): Form<RemoveConfirm>) -> Response {
    let (token, user) = match gate(&s, &headers).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let Some(store) = s.firm_settings.clone() else {
        let mut v = View::empty();
        v.note = Some("Firm settings are not configured.".into());
        return details_page(&s, StatusCode::SERVICE_UNAVAILABLE, v).await;
    };
    let expected = f.expected();
    if !s.firm_reviews.take(&f.review, &session_tag(&token), &Action::LawyerRemove { id: f.id.clone(), expected: expected.clone() }) {
        let mut v = View::empty();
        v.note = Some("This confirmation has expired or does not match. Start the removal again.".into());
        return details_page(&s, StatusCode::CONFLICT, v).await;
    }
    let actor = user.clone();
    let id = f.id.clone();
    let value = expected.clone();
    match tokio::task::spawn_blocking(move || store.remove_lawyer(&id, &value, &actor)).await {
        Ok(Ok(_)) => {
            log::info!("lawyer removed by {user}");
            let mut v = View::empty();
            v.saved = true;
            details_page(&s, StatusCode::OK, v).await
        }
        Ok(Err(SettingsError::Stale)) => match read_view(&s).await {
            Ok(cur) if !cur.lawyers.iter().any(|l| l.id == f.id) => {
                let mut v = View::empty();
                v.note = Some("That lawyer has already been removed.".into());
                details_page(&s, StatusCode::CONFLICT, v).await
            }
            Ok(_) => {
                let mut v = View::empty();
                v.note = Some("This lawyer has changed since you started. The form below uses the current values.".into());
                details_page(&s, StatusCode::CONFLICT, v).await
            }
            Err(_) => {
                let mut v = View::empty();
                v.note = Some("Could not check the current lawyer list.".into());
                details_page(&s, StatusCode::SERVICE_UNAVAILABLE, v).await
            }
        },
        Ok(Err(e)) => {
            let mut v = View::empty();
            v.note = Some(store_error_view(&e, &Target::Edit(f.id.clone())).message);
            details_page(&s, StatusCode::SERVICE_UNAVAILABLE, v).await
        }
        Err(_) => {
            let mut v = View::empty();
            v.note = Some("The server is busy. Try again.".into());
            details_page(&s, StatusCode::SERVICE_UNAVAILABLE, v).await
        }
    }
}
