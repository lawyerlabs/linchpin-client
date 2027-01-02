//! Staff-facing conversion of a placeholder Word file into a signed template.
use super::*;
use crate::router::ui::data::{self, Column::Text};

const BASE: &str = "/app/draft/templates/conversion";

async fn publisher(s: &AppState, headers: &HeaderMap, change: bool) -> Result<Staff, super::super::Stop> {
    let staff = Staff::open(s, headers, change).await?;
    staff.need_licence()?;
    let list = listing(&staff.draft, &staff.token, &staff.person).await.map_err(|e| staff.fail(&e))?;
    if !list.publisher {
        return Err(staff.stop(StatusCode::FORBIDDEN, "Only a person who publishes templates can prepare one."));
    }
    Ok(staff)
}

fn valid_uuid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(
            |(i, b)| {
                if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_digit() || (b'a'..=b'f').contains(&b) }
            },
        )
}

/// A confirmation value from the service is 64 lowercase hex characters.
fn valid_confirm(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The confirmation value of a post. It must have the tick and the form of a value from the service.
fn confirmation<'a>(staff: &Staff, value: Option<&'a str>, checked: Option<&str>) -> Result<Option<&'a str>, super::super::Stop> {
    match value {
        Some(value) if checked != Some("yes") || !valid_confirm(value) => Err(staff.bad()),
        value => Ok(value),
    }
}

const CHECKED_LIST: &str = "I checked this list. Nothing in it is about a real client.";
/// For a retry, which shows no list.
const CHECKED_BEFORE: &str = "I checked what Linchpin found. Nothing in it is about a real client.";

fn confirm_box(statement: &str) -> String {
    format!(
        "<p>If you confirm by mistake, client information leaves your firm.</p><p><label><input type=\"checkbox\" name=\"checked\" value=\"yes\" required> {statement}</label></p>"
    )
}

/// A hit that must be corrected in Word before the file can be sent.
fn stopping_kind(kind: &str) -> bool {
    matches!(kind, "no_placeholder" | "tracked_change" | "file_detail")
}

fn upload_form(id: &str, name: &str) -> String {
    format!(
        "<form method=\"post\" action=\"{BASE}/upload\" enctype=\"multipart/form-data\">{}\
         <p><label for=\"template-name\">Template name</label><input id=\"template-name\" name=\"name\" maxlength=\"120\" value=\"{}\" required></p>\
         <p><label for=\"template-file\">Word file</label><input id=\"template-file\" type=\"file\" name=\"docx\" accept=\".docx\" required></p>\
         <p><label><input type=\"checkbox\" name=\"confirmed\" value=\"yes\" required> This file has no information about a real client.</label></p>\
         <p>{}</p></form>",
        hidden("id", id),
        html_escape(name),
        Button::main("Prepare template").submit()
    )
}

fn upload_page(staff: &Staff, id: &str, name: &str, said: &str, status: StatusCode) -> Page {
    let main = format!(
        "<h1>New template</h1>{said}<p>Choose a Word file with placeholders in place of client information. The file and your corrections are sent to LawyerLabs for preparation.</p>\
         <p>Linchpin checks the file before it is sent. It lists pictures and possible client details, and you confirm them. The check can miss names and facts in words.</p>\
         {form}<p><a href=\"{LIST}\">Back to Firm templates</a></p>",
        form = upload_form(id, name)
    );
    Ok(staff.respond(status, &main))
}

/// The form that sends the same file again. The server keeps nothing between the two steps.
fn confirm_form_upload(id: &str, name: &str, file: &[u8], confirm: &str, statement: &str) -> String {
    format!(
        "<form method=\"post\" action=\"{BASE}/upload\" enctype=\"multipart/form-data\">{}{}{}{}\
         <input type=\"hidden\" name=\"file\" value=\"{}\">{}<p>{}</p></form>",
        hidden("id", id),
        hidden("name", name),
        hidden("confirmed", "yes"),
        hidden("confirmed_finds", confirm),
        STANDARD.encode(file),
        confirm_box(statement),
        Button::main("Send file").submit()
    )
}

/// The page that asks a person to confirm, so the person does not choose the file again.
fn confirm_page(staff: &Staff, id: &str, name: &str, above: &str, form: &str, status: StatusCode) -> Page {
    let main = format!(
        "<h1>New template</h1>{above}{form}<h2>Choose a different file</h2>{}<p><a href=\"{LIST}\">Back to Firm templates</a></p>",
        upload_form(id, name)
    );
    Ok(staff.respond(status, &main))
}

pub(crate) async fn new(State(s): State<AppState>, headers: HeaderMap) -> Page {
    let staff = publisher(&s, &headers, false).await?;
    let raw = staff.draft.once.issue().ok_or_else(|| staff.stop(StatusCode::SERVICE_UNAVAILABLE, "Linchpin cannot start this step. Try again."))?;
    let id = format!("{}-{}-{}-{}-{}", &raw[..8], &raw[8..12], &raw[12..16], &raw[16..20], &raw[20..]);
    upload_page(&staff, &id, "", "", StatusCode::OK)
}

/// The list of hits, in words for a person. When `mark_stopping` is set, a
/// hit that must be corrected in Word says so.
fn hits_list(hits: &[Value], mark_stopping: bool) -> String {
    let rows: String = hits
        .iter()
        .map(|hit| {
            let kind_name = hit.get("kind").and_then(Value::as_str).unwrap_or("");
            let kind = match kind_name {
                "no_placeholder" => "No placeholder was found",
                "money" => "Amount of money",
                "email" => "Email address",
                "telephone" => "Telephone number",
                "postal_code" => "Postal code",
                "likely_name" => "Possible name",
                "picture" => "Picture",
                "tracked_change" => "Tracked change",
                "comment" => "Comment",
                "file_detail" => "Field or part that uses the properties or data of the file. Change it to ordinary text",
                "alternate_text" => "Text that is different in other programs",
                _ => "Possible client information",
            };
            let place = hit.get("place").and_then(Value::as_str).unwrap_or("");
            let sentence = hit.get("sentence").and_then(Value::as_str).unwrap_or("");
            let mut row = kind.to_owned();
            if !place.is_empty() {
                row += &format!(" — {}", html_escape(place));
            }
            if !sentence.is_empty() {
                row += &format!(": {}", html_escape(sentence));
            }
            if mark_stopping && stopping_kind(kind_name) {
                row += "<br>Correct this in Word.";
            }
            format!("<li>{row}</li>")
        })
        .collect();
    format!("<ul>{rows}</ul>")
}

fn error(staff: &Staff, fail: &Fail) -> (StatusCode, String) {
    if let Fail::Refused { status, code, message, screening, .. } = fail {
        let status = StatusCode::from_u16(*status).unwrap_or(StatusCode::BAD_GATEWAY);
        if matches!(code.as_str(), "upload_screening" | "message_screening") {
            let (heading, words) = if code.as_str() == "upload_screening" {
                ("The file was not sent", "Correct the file in Word and choose it again. Equal text in the same place is listed one time.")
            } else {
                ("Your correction was not sent", "Correct it and send it again.")
            };
            return (status, format!("<h2>{heading}</h2>{}{}", alert(words), hits_list(&screening.hits, code.as_str() == "upload_screening")));
        }
        if !message.is_empty() {
            return (status, alert(message));
        }
    }
    let (status, words) = fail.explain(&staff.draft, None);
    (status, alert(&words))
}

pub(crate) async fn upload(State(s): State<AppState>, headers: HeaderMap, mut body: Multipart) -> Page {
    let staff = publisher(&s, &headers, true).await?;
    let mut fields = BTreeMap::new();
    while let Some(field) = body.next_field().await.map_err(|_| staff.bad())? {
        let name = field
            .name()
            .filter(|n| matches!(*n, "id" | "name" | "docx" | "file" | "confirmed" | "confirmed_finds" | "checked"))
            .ok_or_else(|| staff.bad())?
            .to_owned();
        let bytes = field.bytes().await.map_err(|_| staff.bad())?;
        if fields.insert(name, bytes).is_some() {
            return Err(staff.bad());
        }
    }
    let text = |key: &str| fields.get(key).and_then(|v| std::str::from_utf8(v).ok());
    let id = text("id").filter(|id| valid_uuid(id)).ok_or_else(|| staff.bad())?;
    let name = text("name").filter(|n| !n.trim().is_empty() && n.chars().count() <= 120).ok_or_else(|| staff.bad())?;
    if text("confirmed") != Some("yes") {
        return Err(staff.bad());
    }
    // Exactly one file source: the chosen file, or the file carried in the
    // confirm form. The server keeps nothing between the two steps.
    let has_docx = fields.contains_key("docx");
    let has_file = fields.contains_key("file");
    if has_docx == has_file {
        return Err(staff.bad());
    }
    let file: Vec<u8> = if has_docx {
        fields["docx"].to_vec()
    } else {
        let encoded = text("file").ok_or_else(|| staff.bad())?;
        STANDARD.decode(encoded).map_err(|_| staff.bad())?
    };
    if file.is_empty() || file.len() > 10 * 1024 * 1024 {
        return Err(staff.bad());
    }
    if fields.contains_key("confirmed_finds") != text("confirmed_finds").is_some() {
        return Err(staff.bad());
    }
    let confirmed_finds = confirmation(&staff, text("confirmed_finds"), text("checked"))?;
    let mut request = json!({"caller": staff.person, "id": id, "name": name, "docx": STANDARD.encode(&file), "confirmed": true});
    if let Some(value) = confirmed_finds {
        request["confirmed_finds"] = value.into();
    }
    // An answer that the page cannot show is a result that is not known.
    let shown = staff.call::<Value>("templates/conversions/upload", request).await;
    match shown.and_then(|conversion| show(&staff, id, &conversion, "", "").map_err(|_| Fail::Unexpected)) {
        Ok(page) => Ok(page),
        Err(fail) => {
            let (status, said) = error(&staff, &fail);
            if let Fail::Refused { code, screening, .. } = &fail
                && code == "upload_screening"
                && valid_confirm(&screening.confirm)
            {
                let above =
                    format!("<h2>Check what was found</h2><p>The file was not sent. Look at each item.</p>{}", hits_list(&screening.hits, false));
                let form = confirm_form_upload(id, name, &file, &screening.confirm, CHECKED_LIST);
                return confirm_page(&staff, id, name, &above, &form, status);
            }
            if fail.unsure()
                && let Some(value) = confirmed_finds
            {
                let above = format!("<h2>Send the file again</h2>{said}<p>The result is not known. This form keeps the same conversion.</p>");
                let form = confirm_form_upload(id, name, &file, value, CHECKED_BEFORE);
                return confirm_page(&staff, id, name, &above, &form, status);
            }
            let retry = if fail.unsure() {
                format!("{said}<p>The result is not known. To retry, choose the same file and name; this form keeps the same conversion.</p>")
            } else {
                said
            };
            upload_page(&staff, id, name, &retry, status)
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FormData {
    id: String,
    revision: Option<u64>,
    text: Option<String>,
    keep_blanks_as_text: Option<String>,
    confirmed_finds: Option<String>,
    checked: Option<String>,
}

fn check<'a>(staff: &Staff, body: &'a FormData) -> Result<&'a str, super::super::Stop> {
    if valid_uuid(&body.id) { Ok(&body.id) } else { Err(staff.bad()) }
}

fn form_start(action: &str, id: &str, revision: Option<u64>) -> String {
    let revision = revision.map(|r| hidden("revision", &r.to_string())).unwrap_or_default();
    format!("<form method=\"post\" action=\"{BASE}/{action}\">{}{revision}", hidden("id", id))
}

fn carry_correction(text: &str) -> String {
    let text = html_escape(text).replace('\r', "&#13;").replace('\n', "&#10;");
    format!("<input type=\"hidden\" name=\"text\" value=\"{text}\">")
}

fn correction_form(id: &str, revision: u64, text: &str) -> String {
    format!(
        "{}<p><label for=\"correction\">Correction</label><textarea id=\"correction\" name=\"text\" maxlength=\"1000\" required>\n{}</textarea></p><p>{}</p></form>",
        form_start("message", id, Some(revision)),
        html_escape(text),
        Button::soft("Retry correction").submit()
    )
}

/// The form that sends the correction as it was checked, with a second form to change it.
fn confirm_forms_message(id: &str, revision: u64, text: &str, confirm: &str, statement: &str) -> String {
    format!(
        "{}{}{}{}<p>{}</p></form><h2>Change the correction</h2>{}",
        form_start("message", id, Some(revision)),
        carry_correction(text),
        hidden("confirmed_finds", confirm),
        confirm_box(statement),
        Button::main("Send correction").submit(),
        correction_form(id, revision, text)
    )
}

fn show(staff: &Staff, id: &str, conversion: &Value, said: &str, correction: &str) -> Page {
    if conversion["id"].as_str() != Some(id) {
        return Err(staff.fail(&Fail::Unexpected));
    }
    let mut main = format!("<h1>Prepare template</h1>{said}");
    let state = conversion["state"].as_str().unwrap_or("");
    for key in ["notices", "changes"] {
        if let Some(items) = conversion[key].as_array() {
            for item in items.iter().filter_map(Value::as_str) {
                main += &format!("<p>{}</p>", html_escape(item));
            }
        }
    }
    if let Some(reply) = conversion["reply"].as_str().filter(|s| !s.is_empty()) {
        main += &format!("<p>{}</p>", html_escape(reply));
    }
    if let Some(message) = conversion["error"]["message"].as_str() {
        main += &alert(message);
    }
    if !correction.is_empty() && matches!(state, "accepted" | "failed") {
        main += &format!(
            "<p>This correction was not sent. Copy it if you need it.</p><p><label for=\"saved-correction\">Your correction</label><textarea id=\"saved-correction\" readonly>\n{}</textarea></p>",
            html_escape(correction)
        );
    }
    match state {
        "preparing" => {
            main += &format!(
                "<p>LawyerLabs is preparing your template.</p>{}{}<p>{}</p></form>",
                form_start("read", id, None),
                carry_correction(correction),
                Button::soft("Check status").submit()
            );
        }
        "ready" | "accepted" => {
            let revision = conversion["revision"].as_u64().ok_or_else(|| staff.fail(&Fail::Unexpected))?;
            let groups = conversion["table"]["groups"].as_array().ok_or_else(|| staff.fail(&Fail::Unexpected))?;
            if conversion["proposed_by"] == "model" {
                main += "<p>The hosted model suggested these fields. Review them before accepting.</p>";
            } else if conversion["proposed_by"] == "converter" {
                main += "<p>The converter suggested these fields. Review them before accepting.</p>";
            }
            main += "<div class=\"product-grid\"><section class=\"product-preview\" aria-label=\"Proposed fields\">";
            main += r#"<h2 id="fields-found">Fields found</h2>"#;
            let mut rows = Vec::new();
            for group in groups {
                let label = group["label"].as_str().unwrap_or("");
                let fields = group["fields"].as_array().ok_or_else(|| staff.fail(&Fail::Unexpected))?;
                for field in fields {
                    let kind = field["type"].as_str().unwrap_or("");
                    let required = if field["required"].as_bool() == Some(true) { " (required)" } else { "" };
                    let options = field["options"]
                        .as_array()
                        .map(|items| items.iter().filter_map(Value::as_str).map(html_escape).collect::<Vec<_>>().join(", "))
                        .unwrap_or_default();
                    let found = field["found"]
                        .as_array()
                        .map(|items| {
                            items
                                .iter()
                                .map(|item| {
                                    format!(
                                        "{} ({})",
                                        html_escape(item["text"].as_str().unwrap_or("")),
                                        html_escape(item["where"].as_str().unwrap_or(""))
                                    )
                                })
                                .collect::<Vec<_>>()
                                .join("; ")
                        })
                        .unwrap_or_default();
                    let name = html_escape(field["label"].as_str().unwrap_or(""));
                    let kind = html_escape(kind);
                    rows.push([
                        format!(r#"{name}<br><span class="muted">{kind}{required} {options}</span>"#),
                        html_escape(label),
                        format!(r#"<div class="document-text">{found}</div>"#),
                    ]);
                }
            }
            if rows.is_empty() {
                main += &empty("No fields found.");
            } else {
                main += &data::table("fields-found", [Text("Field"), Text("Group"), Text("Found in your document")], rows);
            }
            let blanks = conversion["table"]["left_as_text"].as_array().ok_or_else(|| staff.fail(&Fail::Unexpected))?;
            if !blanks.is_empty() {
                main += "<h2>Left as text</h2><ul>";
                for blank in blanks {
                    main += &format!(
                        "<li>{} — {}. {}</li>",
                        html_escape(blank["text"].as_str().unwrap_or("")),
                        html_escape(blank["where"].as_str().unwrap_or("")),
                        html_escape(blank["reason"].as_str().unwrap_or(""))
                    );
                }
                main += "</ul>";
            }
            main += "</section><section class=\"product-panel product-tools\" data-starts-open data-product-tabs=\"template-assistant\" aria-label=\"Template assistant\"><h2>Template assistant</h2><details open data-product-tab><summary>Corrections</summary>";
            if state == "ready" {
                main += &format!(
                    "{}<p><label for=\"correction\">Correct the fields</label><textarea id=\"correction\" name=\"text\" maxlength=\"1000\" required>\n{}</textarea></p><p>{}</p></form>",
                    form_start("message", id, Some(revision)),
                    html_escape(correction),
                    Button::soft("Send correction").submit()
                );
            }
            let confirm = if blanks.is_empty() {
                String::new()
            } else {
                "<p><label><input type=\"checkbox\" name=\"keep_blanks_as_text\" value=\"yes\" required> Keep these blanks as text.</label></p>"
                    .to_owned()
            };
            main += &format!("{}{confirm}<p>{}</p></form>", form_start("accept", id, Some(revision)), Button::main("Accept fields").submit());
            main += "</details></section></div>";
        }
        "failed" => main += "<p>The service could not prepare this file.</p>",
        _ => return Err(staff.fail(&Fail::Unexpected)),
    }
    main += &format!(
        "{}<p>{}</p></form><p><a href=\"{LIST}\">Back to Firm templates</a></p>",
        form_start("cancel", id, None),
        Button::quiet("Cancel conversion").submit()
    );
    Ok(staff.respond(StatusCode::OK, &main))
}

pub(crate) async fn read(State(s): State<AppState>, headers: HeaderMap, Form(body): Form<FormData>) -> Page {
    let staff = publisher(&s, &headers, true).await?;
    let id = check(&staff, &body)?;
    let correction = body.text.as_deref().unwrap_or_default();
    if correction.chars().count() > 1000 {
        return Err(staff.bad());
    }
    match staff.call::<Value>("templates/conversions/read", json!({"caller": staff.person, "id": id})).await {
        Ok(value) => show(&staff, id, &value, "", correction),
        Err(fail) => {
            let (status, said) = error(&staff, &fail);
            Ok(staff.respond(
                status,
                &format!(
                    "<h1>Prepare template</h1>{said}{}{}<p>{}</p></form>",
                    form_start("read", id, None),
                    carry_correction(correction),
                    Button::soft("Retry status").submit()
                ),
            ))
        }
    }
}

pub(crate) async fn message(State(s): State<AppState>, headers: HeaderMap, Form(body): Form<FormData>) -> Page {
    let staff = publisher(&s, &headers, true).await?;
    let id = check(&staff, &body)?;
    let revision = body.revision.ok_or_else(|| staff.bad())?;
    let text = body.text.as_deref().filter(|s| !s.trim().is_empty() && s.chars().count() <= 1000).ok_or_else(|| staff.bad())?;
    let confirmed_finds = confirmation(&staff, body.confirmed_finds.as_deref(), body.checked.as_deref())?;
    let mut request = json!({"caller": staff.person, "id": id, "revision": revision, "text": text});
    if let Some(value) = confirmed_finds {
        request["confirmed_finds"] = value.into();
    }
    let shown = staff.call::<Value>("templates/conversions/message", request).await;
    match shown.and_then(|value| show(&staff, id, &value, "", "").map_err(|_| Fail::Unexpected)) {
        Ok(page) => Ok(page),
        Err(fail) => {
            let (status, said) = error(&staff, &fail);
            if let Fail::Refused { code, screening, .. } = &fail
                && code == "message_screening"
                && valid_confirm(&screening.confirm)
            {
                let main = format!(
                    "<h1>Correct fields</h1><h2>Check what was found</h2><p>The correction was not sent. Look at each item.</p>{}{}",
                    hits_list(&screening.hits, false),
                    confirm_forms_message(id, revision, text, &screening.confirm, CHECKED_LIST)
                );
                return Ok(staff.respond(status, &main));
            }
            let retry = if fail.is("revision_conflict") {
                format!("{}{}<p>{}</p></form>", form_start("read", id, None), carry_correction(text), Button::soft("Read current fields").submit())
            } else if fail.unsure()
                && let Some(value) = confirmed_finds
            {
                confirm_forms_message(id, revision, text, value, CHECKED_BEFORE)
            } else {
                correction_form(id, revision, text)
            };
            Ok(staff.respond(status, &format!("<h1>Correct fields</h1>{said}{retry}")))
        }
    }
}

pub(crate) async fn accept(State(s): State<AppState>, headers: HeaderMap, Form(body): Form<FormData>) -> Page {
    let staff = publisher(&s, &headers, true).await?;
    let id = check(&staff, &body)?;
    let revision = body.revision.ok_or_else(|| staff.bad())?;
    let keep = match body.keep_blanks_as_text.as_deref() {
        None => false,
        Some("yes") => true,
        _ => return Err(staff.bad()),
    };
    let value = staff
        .call::<Value>("templates/conversions/accept", json!({"caller": staff.person, "id": id, "revision": revision, "keep_blanks_as_text": keep}))
        .await;
    match value {
        Ok(value) => {
            let template = value["id"].as_str().filter(|id| super::super::valid_id(id)).ok_or_else(|| staff.fail(&Fail::Unexpected))?;
            let pending = value["cleanup_pending"].as_bool().ok_or_else(|| staff.fail(&Fail::Unexpected))?;
            let mut said = note("The template is ready. Read it, then publish it.");
            if pending {
                let keep_input = if keep { hidden("keep_blanks_as_text", "yes") } else { String::new() };
                said += &format!(
                    "{}{}{keep_input}<p>{}</p></form>",
                    alert("The template is saved, but removal from the preparation service is not confirmed. Retry the removal."),
                    form_start("accept", id, Some(revision)),
                    Button::soft("Retry removal").submit()
                );
            }
            super::review_page(&staff, template, &said).await
        }
        Err(fail) => {
            let (status, said) = error(&staff, &fail);
            let keep_input = if keep { hidden("keep_blanks_as_text", "yes") } else { String::new() };
            let main = if fail.is("revision_conflict") {
                format!("<h1>Accept fields</h1>{said}{}<p>{}</p></form>", form_start("read", id, None), Button::soft("Read current fields").submit())
            } else {
                format!(
                    "<h1>Accept fields</h1>{said}<p>If the result is not known, retry this same acceptance.</p>{}{keep_input}<p>{}</p></form>",
                    form_start("accept", id, Some(revision)),
                    Button::soft("Retry acceptance").submit()
                )
            };
            Ok(staff.respond(status, &main))
        }
    }
}

pub(crate) async fn cancel(State(s): State<AppState>, headers: HeaderMap, Form(body): Form<FormData>) -> Page {
    let staff = publisher(&s, &headers, true).await?;
    let id = check(&staff, &body)?;
    match staff.call::<Value>("templates/conversions/cancel", json!({"caller": staff.person, "id": id})).await {
        Ok(_) => super::list_page(&staff, StatusCode::OK, &note("The conversion is cancelled.")).await,
        Err(fail) => {
            let (status, said) = error(&staff, &fail);
            Ok(staff.respond(
                status,
                &format!(
                    "<h1>Cancel conversion</h1>{said}{}<p>{}</p></form>",
                    form_start("cancel", id, None),
                    Button::soft("Retry cancellation").submit()
                ),
            ))
        }
    }
}
