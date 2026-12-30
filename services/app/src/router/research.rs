//! Read-only research through the staff member's approved plugins.
//! No document, conversation or provider credential belongs in a search.

use super::html_escape;
use super::plugin_pages::{Client, MAX_TEXT, Notice, Unread, Values, View, build_request, field_name, options_html, result_html};
use super::plugins::alert;
use super::ui::Button;
use axum::http::StatusCode;
use linchpin_plugin_contract::{
    Effect, Manifest,
    manifest::{Action, App, Control},
    wire::{Item, Section, WireResult},
};
use serde::Deserialize;
use serde_json::{Value, json};

/// A read action whose values are single fields. The other actions are on the page of the plugin.
fn searches(manifest: &Manifest) -> impl Iterator<Item = (&str, &Action)> {
    let simple = |id: &String| {
        manifest.pane().iter().any(|control| matches!(control, Control::Text { id: field, .. } | Control::Choice { id: field, .. } if field == id))
    };
    manifest.pane().iter().filter_map(move |control| match control {
        Control::Button { label, action } => {
            let action = manifest.action(action)?;
            (action.effect() == Effect::Read && action.inputs().iter().all(simple)).then_some((label.as_str(), action))
        }
        _ => None,
    })
}

#[derive(Clone, Copy)]
pub(super) enum Scope {
    Draft,
}

impl Scope {
    fn allows(self, view: &View) -> bool {
        match self {
            Self::Draft => view.manifest.apps().contains(&App::Draft),
        }
    }
}

fn words(why: Unread) -> &'static str {
    match why {
        Unread::NotActivated => "Your firm does not have External Plugins.",
        Unread::Problem(_, words) => words,
    }
}

/// The search fields of each plugin. This asks only the plugin service of the firm.
pub(super) async fn pane(plugins: &Client, scope: Scope) -> String {
    let usable = match plugins.usable().await {
        Ok(usable) => usable,
        Err(why) => return alert(words(why)),
    };
    let mut html = String::new();
    for (at, entry) in usable.iter().enumerate() {
        match plugins.view(&entry.package).await {
            Ok(view) if scope.allows(&view) => html += &plugin(&view, at),
            Ok(_) => {}
            Err(why) => html += &format!("<section class=\"draft-research\"><h3>{}</h3>{}</section>", html_escape(&entry.label), alert(words(why))),
        }
    }
    if html.is_empty() { "<p>There is no research plugin that you can use here. Ask your administrator.</p>".to_owned() } else { html }
}

fn plugin(view: &View, at: usize) -> String {
    let manifest = &view.manifest;
    let sent: Vec<&String> = searches(manifest).flat_map(|(_, action)| action.inputs()).collect();
    // The fields have no name, so they are not a part of the form with the details of the document.
    let field = |id: &str, label: &str, control: &str| {
        let (key, name) = (format!("research-{at}-{}", html_escape(id)), html_escape(&field_name(id)));
        let control = control.replacen('>', &format!(" id=\"{key}\" data-research-field=\"{name}\">"), 1);
        super::ui::field(&key, &html_escape(label), &control, "")
    };
    let mut labels: Vec<(&str, &str)> = Vec::new();
    let mut fields = String::new();
    for control in manifest.pane() {
        match control {
            Control::Text { id, label } if sent.contains(&id) => {
                labels.push((id, label));
                fields += &field(id, label, &format!("<input type=\"text\" maxlength=\"{MAX_TEXT}\" autocomplete=\"off\">"));
            }
            Control::Choice { id, label, options } if sent.contains(&id) => {
                labels.push((id, label));
                fields += &field(id, label, &format!("<select>{}</select>", options_html(options, "")));
            }
            _ => {}
        }
    }
    let buttons: String = searches(manifest)
        .map(|(label, action)| {
            let names: Vec<String> = labels
                .iter()
                .filter(|(id, _)| action.inputs().iter().any(|input| input == id))
                .map(|(_, label)| format!("“{}”", html_escape(label)))
                .collect();
            let names = if names.is_empty() { "no words".to_owned() } else { format!("only {}", names.join(" and ")) };
            let note = format!("research-{at}-to-{}", action.id());
            let run = Button::soft(label).attr("data-research-run", action.id()).attr("aria-describedby", &note).disabled(view.setup_required);
            format!("<p>{run} <span id=\"{}\">Sends {names} to <code>{}</code>.</span></p>", html_escape(&note), html_escape(&view.destination))
        })
        .collect();
    let buttons =
        if buttons.is_empty() { "<p>This plugin has no search that works here. Use it on the Plugins page.</p>".to_owned() } else { buttons };
    let setup = if view.setup_required {
        "<p><strong>Key missing.</strong> A required key is missing, or a key change is not finished. Contact your administrator.</p>"
    } else {
        ""
    };
    format!(
        "<section class=\"draft-research\" data-research-plugin=\"{}\" data-revision=\"{}\"><h3>{}</h3>{setup}{fields}{buttons}<div data-research-result tabindex=\"-1\"></div></section>",
        manifest.id(),
        view.revision,
        html_escape(manifest.label()),
    )
}

/// One search. These are all the fields that it can have.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Search {
    package: String,
    revision: String,
    action: String,
    values: Values,
}

/// Validate against a fresh staff view, never against actions supplied by the browser.
pub(super) async fn lookup(plugins: &Client, scope: Scope, search: &Search) -> Result<WireResult, Notice> {
    let changed = |words: &str| Notice::problem(StatusCode::CONFLICT, words);
    let view = plugins.view(&search.package).await.map_err(|why| changed(&format!("{} Nothing was sent.", words(why))))?;
    if !scope.allows(&view) {
        return Err(changed("You cannot use this plugin in Draft now. Nothing was sent."));
    }
    if view.revision != search.revision {
        return Err(changed("The plugin or its destination changed. Nothing was sent. Check the fields, and then search again."));
    }
    let (_, action) = searches(&view.manifest)
        .find(|(_, action)| action.id() == search.action)
        .ok_or_else(|| changed("This search is not available now. Nothing was sent."))?;
    let request = build_request(&view.manifest, action, &search.values)
        .map_err(|problem| Notice::problem(StatusCode::BAD_REQUEST, &format!("{problem} Nothing was sent.")))?;
    let result = plugins.result(&view, action, request, None).await?;
    let current = plugins.view(&search.package).await;
    if !matches!(current, Ok(now) if scope.allows(&now) && !now.setup_required && now.revision == view.revision && now.destination == view.destination)
    {
        return Err(changed("Access or the plugin changed. The result was discarded."));
    }
    Ok(result)
}

pub(super) fn response(result: Result<WireResult, Notice>, beside: impl Fn(&WireResult, &Section, &Item) -> String) -> Value {
    match result {
        Ok(result) => {
            let card = result_html(&result, |section, item| beside(&result, section, item));
            let html = format!(
                "<p><strong>Retrieved, not verified.</strong> Linchpin did not check this result. Read the source before you use it.</p>{card}"
            );
            json!({"html": html, "changed": false})
        }
        Err(Notice { status, html }) => json!({"html": html, "changed": status == StatusCode::CONFLICT}),
    }
}
