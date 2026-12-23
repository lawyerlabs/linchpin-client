//! Firm address and lawyer roster on the Firm details page. Server-rendered, no JavaScript.
//! Labels and limits come from the Draft contract; writes go through `FirmSettingsStore`.

use super::{Action, AppState, Shell, admin_gate, html_escape, origin_ok, page, read_firm_name, session_tag};
use crate::firm_settings::{FirmSettings, LawyerDraft, SettingsError};
use axum::{
    Form,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};

#[derive(serde::Deserialize)]
pub(crate) struct AddressForm {
    address: String,
}
#[derive(serde::Deserialize)]
pub(crate) struct AddressConfirm {
    address: String,
    review: String,
}
#[derive(serde::Deserialize)]
pub(crate) struct LawyerForm {
    name: String,
    lso_number: String,
    phone: String,
    email: String,
}
#[derive(serde::Deserialize)]
pub(crate) struct LawyerConfirm {
    name: String,
    lso_number: String,
    phone: String,
    email: String,
    review: String,
}
#[derive(serde::Deserialize)]
pub(crate) struct EditForm {
    id: String,
    name: String,
    lso_number: String,
    phone: String,
    email: String,
    expected_name: String,
    expected_lso_number: String,
    expected_phone: String,
    expected_email: String,
}
#[derive(serde::Deserialize)]
pub(crate) struct EditConfirm {
    id: String,
    name: String,
    lso_number: String,
    phone: String,
    email: String,
    expected_name: String,
    expected_lso_number: String,
    expected_phone: String,
    expected_email: String,
    review: String,
}
#[derive(serde::Deserialize)]
pub(crate) struct RemoveForm {
    id: String,
    expected_name: String,
    expected_lso_number: String,
    expected_phone: String,
    expected_email: String,
}
#[derive(serde::Deserialize)]
pub(crate) struct RemoveConfirm {
    id: String,
    expected_name: String,
    expected_lso_number: String,
    expected_phone: String,
    expected_email: String,
    review: String,
}

fn draft(f: &LawyerForm) -> LawyerDraft {
    LawyerDraft {
        name: f.name.trim().to_owned(),
        lso_number: f.lso_number.trim().to_owned(),
        phone: f.phone.trim().to_owned(),
        email: f.email.trim().to_owned(),
    }
}
fn draft_from(c: &LawyerConfirm) -> LawyerDraft {
    LawyerDraft {
        name: c.name.trim().to_owned(),
        lso_number: c.lso_number.trim().to_owned(),
        phone: c.phone.trim().to_owned(),
        email: c.email.trim().to_owned(),
    }
}
fn expected(e: &EditForm) -> LawyerDraft {
    LawyerDraft {
        name: e.expected_name.clone(),
        lso_number: e.expected_lso_number.clone(),
        phone: e.expected_phone.clone(),
        email: e.expected_email.clone(),
    }
}
fn expected_c(e: &EditConfirm) -> LawyerDraft {
    LawyerDraft {
        name: e.expected_name.clone(),
        lso_number: e.expected_lso_number.clone(),
        phone: e.expected_phone.clone(),
        email: e.expected_email.clone(),
    }
}
fn expected_r(r: &RemoveForm) -> LawyerDraft {
    LawyerDraft {
        name: r.expected_name.clone(),
        lso_number: r.expected_lso_number.clone(),
        phone: r.expected_phone.clone(),
        email: r.expected_email.clone(),
    }
}
fn expected_rc(r: &RemoveConfirm) -> LawyerDraft {
    LawyerDraft {
        name: r.expected_name.clone(),
        lso_number: r.expected_lso_number.clone(),
        phone: r.expected_phone.clone(),
        email: r.expected_email.clone(),
    }
}
fn new_draft(e: &EditForm) -> LawyerDraft {
    LawyerDraft {
        name: e.name.trim().to_owned(),
        lso_number: e.lso_number.trim().to_owned(),
        phone: e.phone.trim().to_owned(),
        email: e.email.trim().to_owned(),
    }
}
fn new_draft_c(e: &EditConfirm) -> LawyerDraft {
    LawyerDraft {
        name: e.name.trim().to_owned(),
        lso_number: e.lso_number.trim().to_owned(),
        phone: e.phone.trim().to_owned(),
        email: e.email.trim().to_owned(),
    }
}

/// Contract label, help and maxlength for a field; falls back to a plain label.
fn meta(key: &str) -> (String, String, usize) {
    use std::sync::OnceLock;
    static C: OnceLock<Option<linchpin_draft_contract::Contract>> = OnceLock::new();
    let c = C.get_or_init(|| linchpin_draft_contract::Contract::load().ok());
    match c.as_ref().and_then(|c| c.shared(key)) {
        Some(f) => (f.label.clone(), f.help.clone(), f.max_chars.unwrap_or(200)),
        None => (key.to_owned(), String::new(), 200),
    }
}

async fn read_settings(s: &AppState) -> Option<FirmSettings> {
    let store = s.firm_settings.clone()?;
    tokio::task::spawn_blocking(move || store.read()).await.ok()?.ok()
}

async fn gate(s: &AppState, headers: &HeaderMap) -> Result<(String, String), Box<Response>> {
    let (t, u) = admin_gate(s, headers).await?;
    if !origin_ok(headers, &s.expected_hostname) {
        return Err(Box::new((StatusCode::FORBIDDEN, "cross-origin request refused").into_response()));
    }
    Ok((t, u))
}

fn lawyer_fields(prefix: &str, d: &LawyerDraft, error: bool) -> String {
    let aria = if error { " aria-describedby=\"lawyer-error\"" } else { "" };
    let mut out = String::new();
    for (key, value) in [("lawyer_name", &d.name), ("lawyer_lso_number", &d.lso_number), ("lawyer_phone", &d.phone), ("lawyer_email", &d.email)] {
        let (label, help, max) = meta(key);
        let id = format!("{prefix}-{key}");
        out.push_str(&format!(
            "<p><label for=\"{id}\">{label}</label>{help_p}<br><input id=\"{id}\" name=\"{}\" type=\"text\" required maxlength=\"{max}\" autocomplete=\"off\" value=\"{value}\"{aria}></p>",
            key, help_p = if help.is_empty() { String::new() } else { format!(" <span class=\"muted\">{}</span>", html_escape(&help)) },
            value = html_escape(value),
        ));
    }
    out
}

struct Typed {
    address: Option<String>,
    add: Option<LawyerDraft>,
    edit: Option<(String, LawyerDraft, LawyerDraft)>, // id, expected, typed
}

fn render(settings: &Option<FirmSettings>, error: Option<&str>, typed: Typed, saved: bool) -> String {
    let Some(settings) = settings else {
        return "<section class=\"card\" aria-labelledby=\"h-details\"><h2 id=\"h-details\">Firm address and lawyers</h2>\
                 <p role=\"alert\">Firm address and lawyers are unavailable. They are not empty; try again later.</p></section>"
            .to_owned();
    };
    let err_html = error.map_or(String::new(), |m| format!("<p id=\"lawyer-error\" role=\"alert\" class=\"error\">{}</p>", html_escape(m)));
    let saved_html = if saved { "<p id=\"details-saved\" role=\"status\">Saved.</p>" } else { "" };
    let address = typed.address.clone().unwrap_or_else(|| settings.firm_address.clone().unwrap_or_default());
    let (addr_label, addr_help, addr_max) = meta("lawyer_address");
    let aria = if error.is_some() { " aria-describedby=\"lawyer-error\"" } else { "" };
    let mut out = format!(
        "<section class=\"card\" aria-labelledby=\"h-details\"><h2 id=\"h-details\">Firm address and lawyers</h2>{saved_html}{err_html}\
         <form method=\"post\" action=\"/app/admin/firm/address\" data-guard>\
         <p><label for=\"firm-address\">{addr_label}</label>{help}</p>\
         <p><textarea id=\"firm-address\" name=\"address\" required maxlength=\"{addr_max}\" rows=\"5\"{aria}>{address}</textarea></p>\
         <p><button type=\"submit\">Save firm address</button></p></form>",
        help = if addr_help.is_empty() { String::new() } else { format!(" <span class=\"muted\">{}</span>", html_escape(&addr_help)) },
        address = html_escape(&address),
    );
    out.push_str("<h3>Lawyers</h3>");
    if settings.lawyers.is_empty() {
        out.push_str("<p>No lawyers yet.</p>");
    }
    for l in &settings.lawyers {
        let _ = l;
        let current = LawyerDraft::from_lawyer(l);
        let (exp, typed_draft) = match &typed.edit {
            Some((id, e, t)) if *id == l.id => (e.clone(), t.clone()),
            _ => (current.clone(), current.clone()),
        };
        let fields_line = lawyer_fields(&format!("lawyer-{}", l.id), &typed_draft, error.is_some());
        out.push_str(&format!(
            "<h4>{}</h4><p>{} · {} · {}</p>\
             <form method=\"post\" action=\"/app/admin/firm/lawyer/edit\" data-guard>\
             <input type=\"hidden\" name=\"id\" value=\"{}\">\
             <input type=\"hidden\" name=\"expected_name\" value=\"{}\">\
             <input type=\"hidden\" name=\"expected_lso_number\" value=\"{}\">\
             <input type=\"hidden\" name=\"expected_phone\" value=\"{}\">\
             <input type=\"hidden\" name=\"expected_email\" value=\"{}\">\
             {}<p><button type=\"submit\">Save changes to this lawyer</button></p></form>\
             <form method=\"post\" action=\"/app/admin/firm/lawyer/remove\" data-guard>\
             <input type=\"hidden\" name=\"id\" value=\"{}\">\
             <input type=\"hidden\" name=\"expected_name\" value=\"{}\">\
             <input type=\"hidden\" name=\"expected_lso_number\" value=\"{}\">\
             <input type=\"hidden\" name=\"expected_phone\" value=\"{}\">\
             <input type=\"hidden\" name=\"expected_email\" value=\"{}\">\
             <p><button type=\"submit\">Remove this lawyer</button></p></form>",
            html_escape(&l.name),
            html_escape(&l.lso_number),
            html_escape(&l.phone),
            html_escape(&l.email),
            html_escape(&l.id),
            html_escape(&exp.name),
            html_escape(&exp.lso_number),
            html_escape(&exp.phone),
            html_escape(&exp.email),
            fields_line,
            html_escape(&l.id),
            html_escape(&current.name),
            html_escape(&current.lso_number),
            html_escape(&current.phone),
            html_escape(&current.email),
        ));
    }
    let add = typed.add.unwrap_or_default();
    out.push_str(&format!(
        "<h3>Add a lawyer</h3><form method=\"post\" action=\"/app/admin/firm/lawyer/add\" data-guard>{}<p><button type=\"submit\">Add lawyer</button></p></form></section>",
        lawyer_fields("lawyer-add", &add, error.is_some()),
    ));
    out
}

fn typed_for_address(a: &str) -> Typed {
    Typed { address: Some(a.to_owned()), add: None, edit: None }
}
fn typed_for_add(d: &LawyerDraft) -> Typed {
    Typed { address: None, add: Some(d.clone()), edit: None }
}
fn typed_for_edit(id: &str, e: &LawyerDraft, t: &LawyerDraft) -> Typed {
    Typed { address: None, add: None, edit: Some((id.to_owned(), e.clone(), t.clone())) }
}

async fn details_page(s: &AppState, status: StatusCode, error: Option<&str>, typed: Typed, saved: bool) -> Response {
    let settings = read_settings(s).await;
    let firm = read_firm_name(s).await;
    page(status, "Firm details", "admin", &Shell::new(s, firm), &format!("<h1>Admin</h1>{}", render(&settings, error, typed, saved)))
}

/// Section for the Firm details page. Unavailable store shows unavailable, never empty.
pub(crate) async fn section(s: &AppState) -> String {
    let settings = read_settings(s).await;
    render(&settings, None, Typed { address: None, add: None, edit: None }, false)
}

async fn confirm_response(s: &AppState, heading: &str, text: &str, action: &str, hidden: &str, button: &str) -> Response {
    let firm = read_firm_name(s).await;
    let body = format!(
        "<h1>Admin</h1><section class=\"card\" aria-labelledby=\"h-confirm\"><h2 id=\"h-confirm\">{heading}</h2><p>{text}</p>\
         <form method=\"post\" action=\"{action}\" data-guard>{hidden}<p><button type=\"submit\">{button}</button> <a href=\"/app/admin/firm\">Cancel</a></p></form></section>",
        heading = html_escape(heading),
        action = html_escape(action),
        button = html_escape(button),
    );
    page(StatusCode::OK, "Admin", "admin", &Shell::new(s, firm), &body)
}

fn hidden_lawyer(d: &LawyerDraft) -> String {
    format!(
        "<input type=\"hidden\" name=\"name\" value=\"{}\"><input type=\"hidden\" name=\"lso_number\" value=\"{}\"><input type=\"hidden\" name=\"phone\" value=\"{}\"><input type=\"hidden\" name=\"email\" value=\"{}\">",
        html_escape(&d.name),
        html_escape(&d.lso_number),
        html_escape(&d.phone),
        html_escape(&d.email),
    )
}
fn hidden_expected(e: &LawyerDraft) -> String {
    format!(
        "<input type=\"hidden\" name=\"expected_name\" value=\"{}\"><input type=\"hidden\" name=\"expected_lso_number\" value=\"{}\"><input type=\"hidden\" name=\"expected_phone\" value=\"{}\"><input type=\"hidden\" name=\"expected_email\" value=\"{}\">",
        html_escape(&e.name),
        html_escape(&e.lso_number),
        html_escape(&e.phone),
        html_escape(&e.email),
    )
}

fn validate_draft(d: &LawyerDraft) -> Result<(), String> {
    // Pre-check emptiness; the store validates formats on confirm.
    for (key, v) in [("lawyer_name", &d.name), ("lawyer_lso_number", &d.lso_number), ("lawyer_phone", &d.phone), ("lawyer_email", &d.email)] {
        if v.trim().is_empty() {
            return Err(format!("{} is required.", meta(key).0));
        }
    }
    Ok(())
}

pub(crate) async fn address(State(s): State<AppState>, headers: HeaderMap, Form(f): Form<AddressForm>) -> Response {
    let (token, _) = match gate(&s, &headers).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    if s.firm_settings.is_none() {
        return details_page(&s, StatusCode::SERVICE_UNAVAILABLE, Some("Firm settings store is unavailable."), typed_for_address(&f.address), false)
            .await;
    }
    let address = f.address.replace("\r\n", "\n").trim().to_owned();
    if address.is_empty() {
        return details_page(&s, StatusCode::UNPROCESSABLE_ENTITY, Some("Address is required."), typed_for_address(&f.address), false).await;
    }
    let Some(review) = s.firm_reviews.issue(session_tag(&token), Action::Address(address.clone())) else {
        return details_page(
            &s,
            StatusCode::SERVICE_UNAVAILABLE,
            Some("Could not start confirmation. Try again."),
            typed_for_address(&f.address),
            false,
        )
        .await;
    };
    confirm_response(
        &s,
        "Confirm firm address",
        &format!("Save this address?<br><pre>{}</pre>", html_escape(&address)),
        "/app/admin/firm/address/confirm",
        &format!(
            "<input type=\"hidden\" name=\"address\" value=\"{}\"><input type=\"hidden\" name=\"review\" value=\"{review}\">",
            html_escape(&address)
        ),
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
        return details_page(&s, StatusCode::SERVICE_UNAVAILABLE, Some("Firm settings store is unavailable."), typed_for_address(&f.address), false)
            .await;
    };
    let address = f.address.replace("\r\n", "\n").trim().to_owned();
    if address.is_empty() {
        return details_page(&s, StatusCode::UNPROCESSABLE_ENTITY, Some("Address is required."), typed_for_address(&f.address), false).await;
    }
    if !s.firm_reviews.take(&f.review, &session_tag(&token), &Action::Address(address.clone())) {
        return details_page(
            &s,
            StatusCode::CONFLICT,
            Some("This confirmation has expired or does not match. Enter the address again."),
            typed_for_address(&f.address),
            false,
        )
        .await;
    }
    let actor = user.clone();
    let result = tokio::task::spawn_blocking(move || store.set_firm_address(&address, &actor)).await;
    match result {
        Ok(Ok(_)) => {
            log::info!("firm address updated by {user}");
            details_page(&s, StatusCode::OK, None, Typed { address: None, add: None, edit: None }, true).await
        }
        Ok(Err(SettingsError::InvalidMsg(m))) => {
            details_page(&s, StatusCode::UNPROCESSABLE_ENTITY, Some(&m), typed_for_address(&f.address), false).await
        }
        _ => {
            details_page(
                &s,
                StatusCode::SERVICE_UNAVAILABLE,
                Some("Could not save the firm address. Try again."),
                typed_for_address(&f.address),
                false,
            )
            .await
        }
    }
}

pub(crate) async fn lawyer_add(State(s): State<AppState>, headers: HeaderMap, Form(f): Form<LawyerForm>) -> Response {
    let (token, _) = match gate(&s, &headers).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    if s.firm_settings.is_none() {
        return details_page(&s, StatusCode::SERVICE_UNAVAILABLE, Some("Firm settings store is unavailable."), typed_for_add(&draft(&f)), false)
            .await;
    }
    let d = draft(&f);
    if let Err(m) = validate_draft(&d) {
        return details_page(&s, StatusCode::UNPROCESSABLE_ENTITY, Some(&m), typed_for_add(&d), false).await;
    }
    let Some(review) = s.firm_reviews.issue(session_tag(&token), Action::LawyerAdd(d.clone())) else {
        return details_page(&s, StatusCode::SERVICE_UNAVAILABLE, Some("Could not start confirmation. Try again."), typed_for_add(&d), false).await;
    };
    confirm_response(
        &s,
        "Confirm adding a lawyer",
        &format!("Add {} to the lawyer list?", html_escape(&d.name)),
        "/app/admin/firm/lawyer/add/confirm",
        &format!("{}<input type=\"hidden\" name=\"review\" value=\"{review}\">", hidden_lawyer(&d)),
        "Confirm add lawyer",
    )
    .await
}

pub(crate) async fn lawyer_add_confirm(State(s): State<AppState>, headers: HeaderMap, Form(f): Form<LawyerConfirm>) -> Response {
    let (token, user) = match gate(&s, &headers).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let Some(store) = s.firm_settings.clone() else {
        return details_page(&s, StatusCode::SERVICE_UNAVAILABLE, Some("Firm settings store is unavailable."), typed_for_add(&draft_from(&f)), false)
            .await;
    };
    let d = draft_from(&f);
    if let Err(m) = validate_draft(&d) {
        return details_page(&s, StatusCode::UNPROCESSABLE_ENTITY, Some(&m), typed_for_add(&d), false).await;
    }
    if !s.firm_reviews.take(&f.review, &session_tag(&token), &Action::LawyerAdd(d.clone())) {
        return details_page(
            &s,
            StatusCode::CONFLICT,
            Some("This confirmation has expired or does not match. Enter the lawyer again."),
            typed_for_add(&d),
            false,
        )
        .await;
    }
    let actor = user.clone();
    let (dn, dl, dp, de) = (d.name.clone(), d.lso_number.clone(), d.phone.clone(), d.email.clone());
    let result = tokio::task::spawn_blocking(move || store.add_lawyer(&dn, &dl, &dp, &de, &actor)).await;
    match result {
        Ok(Ok(_)) => {
            log::info!("lawyer added by {user}");
            details_page(&s, StatusCode::OK, None, Typed { address: None, add: None, edit: None }, true).await
        }
        Ok(Err(SettingsError::InvalidMsg(m))) => details_page(&s, StatusCode::UNPROCESSABLE_ENTITY, Some(&m), typed_for_add(&d), false).await,
        _ => details_page(&s, StatusCode::SERVICE_UNAVAILABLE, Some("Could not add the lawyer. Try again."), typed_for_add(&d), false).await,
    }
}

pub(crate) async fn lawyer_edit(State(s): State<AppState>, headers: HeaderMap, Form(f): Form<EditForm>) -> Response {
    let (token, _) = match gate(&s, &headers).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    if s.firm_settings.is_none() {
        return details_page(
            &s,
            StatusCode::SERVICE_UNAVAILABLE,
            Some("Firm settings store is unavailable."),
            typed_for_edit(&f.id, &expected(&f), &new_draft(&f)),
            false,
        )
        .await;
    }
    let (e, n) = (expected(&f), new_draft(&f));
    if let Err(m) = validate_draft(&n) {
        return details_page(&s, StatusCode::UNPROCESSABLE_ENTITY, Some(&m), typed_for_edit(&f.id, &e, &n), false).await;
    }
    let Some(review) = s.firm_reviews.issue(session_tag(&token), Action::LawyerEdit { id: f.id.clone(), expected: e.clone(), new: n.clone() }) else {
        return details_page(
            &s,
            StatusCode::SERVICE_UNAVAILABLE,
            Some("Could not start confirmation. Try again."),
            typed_for_edit(&f.id, &e, &n),
            false,
        )
        .await;
    };
    confirm_response(
        &s,
        "Confirm changes to this lawyer",
        &format!("Save changes for {}?", html_escape(&n.name)),
        "/app/admin/firm/lawyer/edit/confirm",
        &format!(
            "<input type=\"hidden\" name=\"id\" value=\"{}\">{}{}<input type=\"hidden\" name=\"review\" value=\"{review}\">",
            html_escape(&f.id),
            hidden_lawyer(&n),
            hidden_expected(&e)
        ),
        "Confirm changes",
    )
    .await
}

pub(crate) async fn lawyer_edit_confirm(State(s): State<AppState>, headers: HeaderMap, Form(f): Form<EditConfirm>) -> Response {
    let (token, user) = match gate(&s, &headers).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let Some(store) = s.firm_settings.clone() else {
        return details_page(
            &s,
            StatusCode::SERVICE_UNAVAILABLE,
            Some("Firm settings store is unavailable."),
            typed_for_edit(&f.id, &expected_c(&f), &new_draft_c(&f)),
            false,
        )
        .await;
    };
    let (e, n) = (expected_c(&f), new_draft_c(&f));
    if let Err(m) = validate_draft(&n) {
        return details_page(&s, StatusCode::UNPROCESSABLE_ENTITY, Some(&m), typed_for_edit(&f.id, &e, &n), false).await;
    }
    if !s.firm_reviews.take(&f.review, &session_tag(&token), &Action::LawyerEdit { id: f.id.clone(), expected: e.clone(), new: n.clone() }) {
        return details_page(
            &s,
            StatusCode::CONFLICT,
            Some("This confirmation has expired or does not match. Enter the lawyer again."),
            typed_for_edit(&f.id, &e, &n),
            false,
        )
        .await;
    }
    let exp_lawyer = e.to_lawyer(f.id.clone());
    let id = f.id.clone();
    let actor = user.clone();
    let (dn, dl, dp, de) = (n.name.clone(), n.lso_number.clone(), n.phone.clone(), n.email.clone());
    let result = tokio::task::spawn_blocking(move || store.update_lawyer(&id, &exp_lawyer, &dn, &dl, &dp, &de, &actor)).await;
    match result {
        Ok(Ok(_)) => {
            log::info!("lawyer updated by {user}");
            details_page(&s, StatusCode::OK, None, Typed { address: None, add: None, edit: None }, true).await
        }
        Ok(Err(SettingsError::Stale)) => {
            details_page(
                &s,
                StatusCode::CONFLICT,
                Some("This lawyer has changed or been removed since the page was shown. Reload the page and try again."),
                typed_for_edit(&f.id, &e, &n),
                false,
            )
            .await
        }
        Ok(Err(SettingsError::InvalidMsg(m))) => {
            details_page(&s, StatusCode::UNPROCESSABLE_ENTITY, Some(&m), typed_for_edit(&f.id, &e, &n), false).await
        }
        _ => {
            details_page(&s, StatusCode::SERVICE_UNAVAILABLE, Some("Could not save the lawyer. Try again."), typed_for_edit(&f.id, &e, &n), false)
                .await
        }
    }
}

pub(crate) async fn lawyer_remove(State(s): State<AppState>, headers: HeaderMap, Form(f): Form<RemoveForm>) -> Response {
    let (token, _) = match gate(&s, &headers).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    if s.firm_settings.is_none() {
        return details_page(
            &s,
            StatusCode::SERVICE_UNAVAILABLE,
            Some("Firm settings store is unavailable."),
            Typed { address: None, add: None, edit: None },
            false,
        )
        .await;
    }
    let e = expected_r(&f);
    let Some(review) = s.firm_reviews.issue(session_tag(&token), Action::LawyerRemove { id: f.id.clone(), expected: e.clone() }) else {
        return details_page(
            &s,
            StatusCode::SERVICE_UNAVAILABLE,
            Some("Could not start confirmation. Try again."),
            Typed { address: None, add: None, edit: None },
            false,
        )
        .await;
    };
    confirm_response(
        &s,
        "Remove this lawyer",
        &format!("Remove {} from the lawyer list?", html_escape(&e.name)),
        "/app/admin/firm/lawyer/remove/confirm",
        &format!(
            "<input type=\"hidden\" name=\"id\" value=\"{}\">{}<input type=\"hidden\" name=\"review\" value=\"{review}\">",
            html_escape(&f.id),
            hidden_expected(&e),
        ),
        "Confirm removal",
    )
    .await
}

pub(crate) async fn lawyer_remove_confirm(State(s): State<AppState>, headers: HeaderMap, Form(f): Form<RemoveConfirm>) -> Response {
    let (token, user) = match gate(&s, &headers).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let Some(store) = s.firm_settings.clone() else {
        return details_page(
            &s,
            StatusCode::SERVICE_UNAVAILABLE,
            Some("Firm settings store is unavailable."),
            Typed { address: None, add: None, edit: None },
            false,
        )
        .await;
    };
    let e = expected_rc(&f);
    if !s.firm_reviews.take(&f.review, &session_tag(&token), &Action::LawyerRemove { id: f.id.clone(), expected: e.clone() }) {
        return details_page(
            &s,
            StatusCode::CONFLICT,
            Some("This confirmation has expired or does not match. Start the removal again."),
            Typed { address: None, add: None, edit: None },
            false,
        )
        .await;
    }
    let exp_lawyer = e.to_lawyer(f.id.clone());
    let id = f.id.clone();
    let actor = user.clone();
    let result = tokio::task::spawn_blocking(move || store.remove_lawyer(&id, &exp_lawyer, &actor)).await;
    match result {
        Ok(Ok(_)) => {
            log::info!("lawyer removed by {user}");
            details_page(&s, StatusCode::OK, None, Typed { address: None, add: None, edit: None }, true).await
        }
        Ok(Err(SettingsError::Stale)) => {
            details_page(
                &s,
                StatusCode::CONFLICT,
                Some("This lawyer has changed or been removed since the page was shown. Reload the page and try again."),
                Typed { address: None, add: None, edit: None },
                false,
            )
            .await
        }
        _ => {
            details_page(
                &s,
                StatusCode::SERVICE_UNAVAILABLE,
                Some("Could not remove the lawyer. Try again."),
                Typed { address: None, add: None, edit: None },
                false,
            )
            .await
        }
    }
}
