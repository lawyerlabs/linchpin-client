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

fn upload_page(staff: &Staff, id: &str, name: &str, said: &str, status: StatusCode) -> Page {
    let main = format!(
        "<h1>New template</h1>{said}<p>Choose a Word file with placeholders in place of client information. The file and your corrections are sent to LawyerLabs for preparation.</p>\
         <p>A picture, also a logo in the header, stops the file. The check can miss names and facts in words. It can also stop a file that is safe. Correct a stopped file in Word and choose it again.</p>\
         <form method=\"post\" action=\"{BASE}/upload\" enctype=\"multipart/form-data\">{}\
         <p><label for=\"template-name\">Template name</label><input id=\"template-name\" name=\"name\" maxlength=\"120\" value=\"{}\" required></p>\
         <p><label for=\"template-file\">Word file</label><input id=\"template-file\" type=\"file\" name=\"docx\" accept=\".docx\" required></p>\
         <p><label><input type=\"checkbox\" name=\"confirmed\" value=\"yes\" required> This file has no information about a real client.</label></p>\
         <p>{}</p></form><p><a href=\"{LIST}\">Back to Firm templates</a></p>",
        hidden("id", id),
        html_escape(name),
        Button::main("Prepare template").submit()
    );
    Ok(staff.respond(status, &main))
}

pub(crate) async fn new(State(s): State<AppState>, headers: HeaderMap) -> Page {
    let staff = publisher(&s, &headers, false).await?;
    let raw = staff.draft.once.issue().ok_or_else(|| staff.stop(StatusCode::SERVICE_UNAVAILABLE, "Linchpin cannot start this step. Try again."))?;
    let id = format!("{}-{}-{}-{}-{}", &raw[..8], &raw[8..12], &raw[12..16], &raw[16..20], &raw[20..]);
    upload_page(&staff, &id, "", "", StatusCode::OK)
}

fn error(staff: &Staff, fail: &Fail) -> (StatusCode, String) {
    if let Fail::Refused { status, code, message, hits, .. } = fail {
        let status = StatusCode::from_u16(*status).unwrap_or(StatusCode::BAD_GATEWAY);
        if matches!(code.as_str(), "upload_screening" | "message_screening") {
            let (heading, words) = if code.as_str() == "upload_screening" {
                ("The file was not sent", "Correct these and choose the file again. Equal text in the same place is listed one time.")
            } else {
                ("Your correction was not sent", "Correct it and send it again.")
            };
            let rows: String = hits
                .iter()
                .map(|hit| {
                    let kind = match hit.get("kind").and_then(Value::as_str).unwrap_or("") {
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
                    format!("<li>{row}</li>")
                })
                .collect();
            return (status, format!("<h2>{heading}</h2>{}<ul>{rows}</ul>", alert(words)));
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
        let name = field.name().filter(|n| matches!(*n, "id" | "name" | "docx" | "confirmed")).ok_or_else(|| staff.bad())?.to_owned();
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
    let file = fields.get("docx").filter(|b| !b.is_empty() && b.len() <= 10 * 1024 * 1024).ok_or_else(|| staff.bad())?;
    let request = json!({"caller": staff.person, "id": id, "name": name, "docx": STANDARD.encode(file), "confirmed": true});
    match staff.call::<Value>("templates/conversions/upload", request).await {
        Ok(conversion) => show(&staff, id, &conversion, "", ""),
        Err(fail) => {
            let (status, said) = error(&staff, &fail);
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
    match staff.call::<Value>("templates/conversions/message", json!({"caller": staff.person, "id": id, "revision": revision, "text": text})).await {
        Ok(value) => show(&staff, id, &value, "", ""),
        Err(fail) => {
            let (status, said) = error(&staff, &fail);
            let retry = if fail.is("revision_conflict") {
                format!("{}{}<p>{}</p></form>", form_start("read", id, None), carry_correction(text), Button::soft("Read current fields").submit())
            } else {
                format!(
                    "{}<p><label for=\"correction\">Correction</label><textarea id=\"correction\" name=\"text\" maxlength=\"1000\" required>\n{}</textarea></p><p>{}</p></form>",
                    form_start("message", id, Some(revision)),
                    html_escape(text),
                    Button::soft("Retry correction").submit()
                )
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
