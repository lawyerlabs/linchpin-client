//! Firm address and lawyer roster on the Firm details page. Server-rendered, no JavaScript.
//! Labels and limits come from the Draft contract; writes go through `FirmSettingsStore`.

use super::{Action, AppState, Shell, admin_gate, html_escape, origin_ok, page, read_firm_name, session_tag};
use crate::firm_settings::{FirmSettings, LawyerDraft, SettingsError, ValidationError, field_meta, validate_address, validate_lawyer};
use axum::{
    Form,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};

/// Shared lawyer values, as rendered in every lawyer form.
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
    expected_name: String,
    expected_lso_number: String,
    expected_phone: String,
    expected_email: String,
}
#[derive(Debug, serde::Deserialize)]
pub(crate) struct EditConfirm {
    id: String,
    #[serde(flatten)]
    values: LawyerValues,
    expected_name: String,
    expected_lso_number: String,
    expected_phone: String,
    expected_email: String,
    review: String,
}
#[derive(Debug, serde::Deserialize)]
pub(crate) struct RemoveForm {
    id: String,
    expected_name: String,
    expected_lso_number: String,
    expected_phone: String,
    expected_email: String,
}
#[derive(Debug, serde::Deserialize)]
pub(crate) struct RemoveConfirm {
    id: String,
    expected_name: String,
    expected_lso_number: String,
    expected_phone: String,
    expected_email: String,
    review: String,
}

impl EditForm {
    fn expected(&self) -> LawyerDraft {
        LawyerDraft {
            name: self.expected_name.clone(),
            lso_number: self.expected_lso_number.clone(),
            phone: self.expected_phone.clone(),
            email: self.expected_email.clone(),
        }
    }
}
impl EditConfirm {
    fn expected(&self) -> LawyerDraft {
        LawyerDraft {
            name: self.expected_name.clone(),
            lso_number: self.expected_lso_number.clone(),
            phone: self.expected_phone.clone(),
            email: self.expected_email.clone(),
        }
    }
}
impl RemoveForm {
    fn expected(&self) -> LawyerDraft {
        LawyerDraft {
            name: self.expected_name.clone(),
            lso_number: self.expected_lso_number.clone(),
            phone: self.expected_phone.clone(),
            email: self.expected_email.clone(),
        }
    }
}
impl RemoveConfirm {
    fn expected(&self) -> LawyerDraft {
        LawyerDraft {
            name: self.expected_name.clone(),
            lso_number: self.expected_lso_number.clone(),
            phone: self.expected_phone.clone(),
            email: self.expected_email.clone(),
        }
    }
}
impl AddressForm {
    fn expected(&self) -> Option<String> {
        if self.expected_set == "1" { Some(self.expected_address.clone()) } else { None }
    }
}
impl AddressConfirm {
    fn expected(&self) -> Option<String> {
        if self.expected_set == "1" { Some(self.expected_address.clone()) } else { None }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StoreState {
    NotConfigured,
    Unavailable,
}

struct View {
    state: Result<FirmSettings, StoreState>,
    error: Option<ValidationError>,
    /// Typed address, if the user submitted one.
    address: Option<String>,
    /// Typed add-form values.
    add: Option<LawyerDraft>,
    /// (lawyer id, typed new values) for the edit form being corrected.
    edit: Option<(String, LawyerDraft)>,
    note: Option<String>,
    saved: bool,
}

impl View {
    fn empty() -> Self {
        Self { state: Ok(FirmSettings::default()), error: None, address: None, add: None, edit: None, note: None, saved: false }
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

fn err_html(field: &str, error: &Option<ValidationError>) -> String {
    match error.as_ref().filter(|e| e.field == field) {
        Some(e) => format!("<p id=\"err-{field}\" role=\"alert\" class=\"error\">{}</p>", html_escape(&e.message)),
        None => String::new(),
    }
}
fn aria(field: &str, error: &Option<ValidationError>) -> String {
    if error.as_ref().is_some_and(|e| e.field == field) { format!(" aria-invalid=\"true\" aria-describedby=\"err-{field}\"") } else { String::new() }
}

fn lawyer_inputs(prefix: &str, d: &LawyerDraft, error: &Option<ValidationError>) -> String {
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
        out.push_str(&err_html(input, error));
        out.push_str(&format!(
            "<p><label for=\"{id}\">{label}</label>{help_p}<br><input id=\"{id}\" name=\"{input}\" type=\"text\" required maxlength=\"{}\" autocomplete=\"off\" value=\"{}\"{}></p>",
            max.unwrap_or(200),
            html_escape(value),
            aria(input, error),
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

fn render(view: &View) -> String {
    let banner = match &view.state {
        Err(StoreState::NotConfigured) => {
            "<p role=\"alert\">Firm settings are not configured. Firm settings exist only when Sign is configured.</p>".to_owned()
        }
        Err(StoreState::Unavailable) => "<p role=\"alert\">Firm address and lawyers are unavailable.</p>".to_owned(),
        Ok(_) => String::new(),
    };
    let settings = view.state.clone().unwrap_or_default();
    let saved_html =
        if view.saved { "<p id=\"details-saved\" role=\"status\">Saved.</p><p><a href=\"/app/admin/firm\">Back to Firm details</a></p>" } else { "" };
    let note_html = view.note.as_ref().map_or(String::new(), |n| format!("<p role=\"status\">{}</p>", html_escape(n)));
    let (addr_label, addr_help, addr_max, _) = field_meta("lawyer_address");
    let help_p = if addr_help.is_empty() { String::new() } else { format!(" <span class=\"muted\">{}</span>", html_escape(&addr_help)) };
    let address = view.address.clone().unwrap_or_else(|| settings.firm_address.clone().unwrap_or_default());
    let (exp_set, exp_addr) = match &settings.firm_address {
        Some(a) => ("1", html_escape(a)),
        None => ("0", String::new()),
    };
    let mut out = format!(
        "<section class=\"card\" aria-labelledby=\"h-details\"><h2 id=\"h-details\">Firm address and lawyers</h2>{banner}{saved_html}{note_html}{}",
        err_html("address", &view.error),
    );
    out.push_str(&format!(
        "<form method=\"post\" action=\"/app/admin/firm/address\" data-guard>\
         <input type=\"hidden\" name=\"expected_address\" value=\"{exp_addr}\"><input type=\"hidden\" name=\"expected_set\" value=\"{exp_set}\">\
         <p><label for=\"firm-address\">{addr_label}</label>{help_p}</p>\
         <p><textarea id=\"firm-address\" name=\"address\" required maxlength=\"{}\" rows=\"5\"{}>{}</textarea></p>\
         <p><button type=\"submit\">Save firm address</button></p></form>",
        addr_max.unwrap_or(400),
        aria("address", &view.error),
        html_escape(&address),
    ));
    out.push_str("<h3>Lawyers</h3>");
    if settings.lawyers.is_empty() {
        out.push_str("<p>No lawyers yet.</p>");
    }
    for l in &settings.lawyers {
        let current = LawyerDraft::from_lawyer(l);
        let typed = view.edit.as_ref().filter(|(id, _)| *id == l.id).map(|(_, t)| t.clone()).unwrap_or_else(|| current.clone());
        out.push_str(&format!(
            "<h4>{}</h4><p>{} · {} · {}</p>\
             <form method=\"post\" action=\"/app/admin/firm/lawyer/edit\" data-guard>\
             <input type=\"hidden\" name=\"id\" value=\"{}\">{}\
             {}<p><button type=\"submit\">Save changes to {name} ({lso})</button></p></form>\
             <form method=\"post\" action=\"/app/admin/firm/lawyer/remove\" data-guard>\
             <input type=\"hidden\" name=\"id\" value=\"{}\">{}\
             <p><button type=\"submit\">Remove {name} ({lso})</button></p></form>",
            html_escape(&l.name),
            html_escape(&l.lso_number),
            html_escape(&l.phone),
            html_escape(&l.email),
            html_escape(&l.id),
            hidden_expected(&current),
            lawyer_inputs(&format!("lawyer-{}", l.id), &typed, &view.error),
            html_escape(&l.id),
            hidden_expected(&current),
            name = html_escape(&l.name),
            lso = html_escape(&l.lso_number),
        ));
    }
    let add = view.add.clone().unwrap_or_default();
    out.push_str(&format!(
        "<h3>Add a lawyer</h3>{}<form method=\"post\" action=\"/app/admin/firm/lawyer/add\" data-guard>{}<p><button type=\"submit\">Add lawyer</button></p></form></section>",
        err_html("name", &view.error),
        lawyer_inputs("lawyer-add", &add, &view.error),
    ));
    out
}

async fn details_page(s: &AppState, status: StatusCode, mut view: View) -> Response {
    let state = read_view(s).await;
    // Keep typed input and error; refresh stored values (and expected values) from the store.
    view.state = state;
    let firm = read_firm_name(s).await;
    page(status, "Firm details", "admin", &Shell::new(s, firm), &format!("<h1>Firm details</h1>{}", render(&view)))
}

fn store_error_view(e: &SettingsError, fallback_field: &'static str) -> ValidationError {
    match e {
        SettingsError::InvalidField(v) => v.clone(),
        SettingsError::DuplicateLso => ValidationError { field: "lso_number", message: "Another lawyer already has this LSO number.".into() },
        SettingsError::TooLarge => {
            ValidationError { field: fallback_field, message: "The firm settings record is too large to save. Remove a lawyer and try again.".into() }
        }
        _ => ValidationError { field: fallback_field, message: "Could not save. The stored record could not be read.".into() },
    }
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

pub(crate) async fn address(State(s): State<AppState>, headers: HeaderMap, Form(f): Form<AddressForm>) -> Response {
    let (token, _) = match gate(&s, &headers).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let address = match validate_address(&f.address) {
        Ok(a) => a,
        Err(SettingsError::InvalidField(e)) => {
            let mut v = View::empty();
            v.error = Some(e);
            v.address = Some(f.address.clone());
            return details_page(&s, StatusCode::UNPROCESSABLE_ENTITY, v).await;
        }
        Err(_) => {
            let mut v = View::empty();
            v.error = Some(ValidationError { field: "address", message: "Could not check the address.".into() });
            v.address = Some(f.address.clone());
            return details_page(&s, StatusCode::SERVICE_UNAVAILABLE, v).await;
        }
    };
    let expected = f.expected();
    let Some(review) = s.firm_reviews.issue(session_tag(&token), Action::Address { address: address.clone(), expected: expected.clone() }) else {
        let mut v = View::empty();
        v.error = Some(ValidationError { field: "address", message: "Could not start confirmation.".into() });
        v.address = Some(f.address.clone());
        return details_page(&s, StatusCode::SERVICE_UNAVAILABLE, v).await;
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
    let Some(store) = s.firm_settings.clone() else {
        let mut v = View::empty();
        v.error = Some(ValidationError { field: "address", message: "Firm settings are not configured.".into() });
        v.address = Some(f.address.clone());
        return details_page(&s, StatusCode::SERVICE_UNAVAILABLE, v).await;
    };
    let address = match validate_address(&f.address) {
        Ok(a) => a,
        Err(SettingsError::InvalidField(e)) => {
            let mut v = View::empty();
            v.error = Some(e);
            v.address = Some(f.address.clone());
            return details_page(&s, StatusCode::UNPROCESSABLE_ENTITY, v).await;
        }
        Err(_) => {
            let mut v = View::empty();
            v.address = Some(f.address.clone());
            return details_page(&s, StatusCode::SERVICE_UNAVAILABLE, v).await;
        }
    };
    let expected = f.expected();
    if !s.firm_reviews.take(&f.review, &session_tag(&token), &Action::Address { address: address.clone(), expected: expected.clone() }) {
        let mut v = View::empty();
        v.error =
            Some(ValidationError { field: "address", message: "This confirmation has expired or does not match. Enter the address again.".into() });
        v.address = Some(f.address.clone());
        return details_page(&s, StatusCode::CONFLICT, v).await;
    }
    let actor = user.clone();
    let result = tokio::task::spawn_blocking(move || store.set_firm_address(&address, &expected, &actor)).await;
    match result {
        Ok(Ok(_)) => {
            log::info!("firm address updated by {user}");
            let mut v = View::empty();
            v.saved = true;
            details_page(&s, StatusCode::OK, v).await
        }
        Ok(Err(SettingsError::Stale)) => {
            let mut v = View::empty();
            v.error = Some(ValidationError {
                field: "address",
                message:
                    "The firm address has changed since you started. Your entry is kept below with the current address as the new starting point."
                        .into(),
            });
            v.address = Some(f.address.clone());
            details_page(&s, StatusCode::CONFLICT, v).await
        }
        Ok(Err(e)) => {
            let mut v = View::empty();
            v.error = Some(store_error_view(&e, "address"));
            v.address = Some(f.address.clone());
            details_page(&s, StatusCode::UNPROCESSABLE_ENTITY, v).await
        }
        Err(_) => {
            let mut v = View::empty();
            v.address = Some(f.address.clone());
            details_page(&s, StatusCode::SERVICE_UNAVAILABLE, v).await
        }
    }
}

pub(crate) async fn lawyer_add(State(s): State<AppState>, headers: HeaderMap, Form(f): Form<AddForm>) -> Response {
    let (token, _) = match gate(&s, &headers).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let draft = match validate_lawyer(&f.values.draft()) {
        Ok(d) => d,
        Err(SettingsError::InvalidField(e)) => {
            let mut v = View::empty();
            v.error = Some(e);
            v.add = Some(f.values.draft());
            return details_page(&s, StatusCode::UNPROCESSABLE_ENTITY, v).await;
        }
        Err(_) => {
            let mut v = View::empty();
            v.add = Some(f.values.draft());
            return details_page(&s, StatusCode::SERVICE_UNAVAILABLE, v).await;
        }
    };
    let Some(review) = s.firm_reviews.issue(session_tag(&token), Action::LawyerAdd(draft.clone())) else {
        let mut v = View::empty();
        v.add = Some(draft);
        return details_page(&s, StatusCode::SERVICE_UNAVAILABLE, v).await;
    };
    let hidden = format!("{}<input type=\"hidden\" name=\"review\" value=\"{review}\">", hidden_values(&draft));
    confirm_response(&s, "Confirm adding a lawyer", &lawyer_rows(&draft), "/app/admin/firm/lawyer/add/confirm", &hidden, "Confirm add lawyer").await
}

pub(crate) async fn lawyer_add_confirm(State(s): State<AppState>, headers: HeaderMap, Form(f): Form<AddConfirm>) -> Response {
    let (token, user) = match gate(&s, &headers).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let Some(store) = s.firm_settings.clone() else {
        let mut v = View::empty();
        v.error = Some(ValidationError { field: "name", message: "Firm settings are not configured.".into() });
        v.add = Some(f.values.draft());
        return details_page(&s, StatusCode::SERVICE_UNAVAILABLE, v).await;
    };
    let draft = match validate_lawyer(&f.values.draft()) {
        Ok(d) => d,
        Err(SettingsError::InvalidField(e)) => {
            let mut v = View::empty();
            v.error = Some(e);
            v.add = Some(f.values.draft());
            return details_page(&s, StatusCode::UNPROCESSABLE_ENTITY, v).await;
        }
        Err(_) => {
            let mut v = View::empty();
            v.add = Some(f.values.draft());
            return details_page(&s, StatusCode::SERVICE_UNAVAILABLE, v).await;
        }
    };
    if !s.firm_reviews.take(&f.review, &session_tag(&token), &Action::LawyerAdd(draft.clone())) {
        let mut v = View::empty();
        v.error = Some(ValidationError { field: "name", message: "This confirmation has expired or does not match. Enter the lawyer again.".into() });
        v.add = Some(draft);
        return details_page(&s, StatusCode::CONFLICT, v).await;
    }
    let actor = user.clone();
    let value = draft.clone();
    let result = tokio::task::spawn_blocking(move || store.add_lawyer(&value, &actor)).await;
    match result {
        Ok(Ok(_)) => {
            log::info!("lawyer added by {user}");
            let mut v = View::empty();
            v.saved = true;
            details_page(&s, StatusCode::OK, v).await
        }
        Ok(Err(e)) => {
            let mut v = View::empty();
            v.error = Some(store_error_view(&e, "name"));
            v.add = Some(draft);
            details_page(&s, StatusCode::UNPROCESSABLE_ENTITY, v).await
        }
        Err(_) => {
            let mut v = View::empty();
            v.add = Some(draft);
            details_page(&s, StatusCode::SERVICE_UNAVAILABLE, v).await
        }
    }
}

pub(crate) async fn lawyer_edit(State(s): State<AppState>, headers: HeaderMap, Form(f): Form<EditForm>) -> Response {
    let (token, _) = match gate(&s, &headers).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let new = match validate_lawyer(&f.values.draft()) {
        Ok(d) => d,
        Err(SettingsError::InvalidField(e)) => {
            let mut v = View::empty();
            v.error = Some(e);
            v.edit = Some((f.id.clone(), f.values.draft()));
            return details_page(&s, StatusCode::UNPROCESSABLE_ENTITY, v).await;
        }
        Err(_) => {
            let mut v = View::empty();
            v.edit = Some((f.id.clone(), f.values.draft()));
            return details_page(&s, StatusCode::SERVICE_UNAVAILABLE, v).await;
        }
    };
    let expected = f.expected();
    let Some(review) =
        s.firm_reviews.issue(session_tag(&token), Action::LawyerEdit { id: f.id.clone(), expected: expected.clone(), new: new.clone() })
    else {
        let mut v = View::empty();
        v.edit = Some((f.id.clone(), new));
        return details_page(&s, StatusCode::SERVICE_UNAVAILABLE, v).await;
    };
    let rows = format!(
        "{}{}{}{}{}{}{}",
        row("Lawyer", &format!("{} ({})", expected.name, expected.lso_number)),
        row(&field_meta("lawyer_name").0, &format!("{} → {}", expected.name, new.name)),
        row(&field_meta("lawyer_lso_number").0, &format!("{} → {}", expected.lso_number, new.lso_number)),
        row(&field_meta("lawyer_phone").0, &format!("{} → {}", expected.phone, new.phone)),
        row(&field_meta("lawyer_email").0, &format!("{} → {}", expected.email, new.email)),
        "",
        "",
    );
    let hidden = format!(
        "<input type=\"hidden\" name=\"id\" value=\"{}\">{}{}{}<input type=\"hidden\" name=\"review\" value=\"{review}\">",
        html_escape(&f.id),
        hidden_values(&new),
        hidden_expected(&expected),
        "",
    );
    confirm_response(&s, "Confirm changes to this lawyer", &rows, "/app/admin/firm/lawyer/edit/confirm", &hidden, "Confirm changes").await
}

pub(crate) async fn lawyer_edit_confirm(State(s): State<AppState>, headers: HeaderMap, Form(f): Form<EditConfirm>) -> Response {
    let (token, user) = match gate(&s, &headers).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let Some(store) = s.firm_settings.clone() else {
        let mut v = View::empty();
        v.edit = Some((f.id.clone(), f.values.draft()));
        return details_page(&s, StatusCode::SERVICE_UNAVAILABLE, v).await;
    };
    let new = match validate_lawyer(&f.values.draft()) {
        Ok(d) => d,
        Err(SettingsError::InvalidField(e)) => {
            let mut v = View::empty();
            v.error = Some(e);
            v.edit = Some((f.id.clone(), f.values.draft()));
            return details_page(&s, StatusCode::UNPROCESSABLE_ENTITY, v).await;
        }
        Err(_) => {
            let mut v = View::empty();
            v.edit = Some((f.id.clone(), f.values.draft()));
            return details_page(&s, StatusCode::SERVICE_UNAVAILABLE, v).await;
        }
    };
    let expected = f.expected();
    if !s.firm_reviews.take(&f.review, &session_tag(&token), &Action::LawyerEdit { id: f.id.clone(), expected: expected.clone(), new: new.clone() }) {
        let mut v = View::empty();
        v.error = Some(ValidationError { field: "name", message: "This confirmation has expired or does not match. Enter the lawyer again.".into() });
        v.edit = Some((f.id.clone(), new));
        return details_page(&s, StatusCode::CONFLICT, v).await;
    }
    let actor = user.clone();
    let id = f.id.clone();
    let value = new.clone();
    let result = tokio::task::spawn_blocking(move || store.update_lawyer(&id, &expected, &value, &actor)).await;
    match result {
        Ok(Ok(_)) => {
            log::info!("lawyer updated by {user}");
            let mut v = View::empty();
            v.saved = true;
            details_page(&s, StatusCode::OK, v).await
        }
        Ok(Err(SettingsError::Stale)) => {
            // Fresh read in details_page supplies current expected values; typed input kept.
            let mut v = View::empty();
            v.error = Some(ValidationError {
                field: "name",
                message: "This lawyer has changed since you started. Your entry is kept below with the current values as the new starting point."
                    .into(),
            });
            v.edit = Some((f.id.clone(), new));
            details_page(&s, StatusCode::CONFLICT, v).await
        }
        Ok(Err(e)) => {
            let mut v = View::empty();
            v.error = Some(store_error_view(&e, "name"));
            v.edit = Some((f.id.clone(), new));
            details_page(&s, StatusCode::UNPROCESSABLE_ENTITY, v).await
        }
        Err(_) => {
            let mut v = View::empty();
            v.edit = Some((f.id.clone(), new));
            details_page(&s, StatusCode::SERVICE_UNAVAILABLE, v).await
        }
    }
}

pub(crate) async fn lawyer_remove(State(s): State<AppState>, headers: HeaderMap, Form(f): Form<RemoveForm>) -> Response {
    let (token, _) = match gate(&s, &headers).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let expected = f.expected();
    let Some(review) = s.firm_reviews.issue(session_tag(&token), Action::LawyerRemove { id: f.id.clone(), expected: expected.clone() }) else {
        return details_page(&s, StatusCode::SERVICE_UNAVAILABLE, View::empty()).await;
    };
    let hidden = format!(
        "<input type=\"hidden\" name=\"id\" value=\"{}\">{}{}<input type=\"hidden\" name=\"review\" value=\"{review}\">",
        html_escape(&f.id),
        hidden_expected(&expected),
        "",
    );
    confirm_response(&s, "Remove this lawyer", &lawyer_rows(&expected), "/app/admin/firm/lawyer/remove/confirm", &hidden, "Confirm removal").await
}

pub(crate) async fn lawyer_remove_confirm(State(s): State<AppState>, headers: HeaderMap, Form(f): Form<RemoveConfirm>) -> Response {
    let (token, user) = match gate(&s, &headers).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let Some(store) = s.firm_settings.clone() else {
        return details_page(&s, StatusCode::SERVICE_UNAVAILABLE, View::empty()).await;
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
    let result = tokio::task::spawn_blocking(move || store.remove_lawyer(&id, &value, &actor)).await;
    match result {
        Ok(Ok(_)) => {
            log::info!("lawyer removed by {user}");
            let mut v = View::empty();
            v.saved = true;
            details_page(&s, StatusCode::OK, v).await
        }
        Ok(Err(SettingsError::Stale)) => {
            // If gone, typed values go into the Add form; if changed, fresh expected values are rendered.
            let mut v = View::empty();
            let gone = match read_view(&s).await {
                Ok(cur) => !cur.lawyers.iter().any(|l| l.id == f.id),
                Err(_) => false,
            };
            if gone {
                v.add = Some(expected);
                v.note = Some("That lawyer has been removed. Their details are in the Add a lawyer form below.".into());
            } else {
                v.note = Some("This lawyer has changed since you started. The form below uses the current values.".into());
            }
            details_page(&s, StatusCode::CONFLICT, v).await
        }
        Ok(Err(_)) | Err(_) => details_page(&s, StatusCode::SERVICE_UNAVAILABLE, View::empty()).await,
    }
}
