//! Research beside a document (ADR 0026): the plugins that name Draft and that this person can use.
//!
//! A request here has the plugin, its action and the words that the person typed. It has no field
//! for a document, so nothing from a document can go to a plugin. A result is data that Linchpin
//! did not check. It enters the document only when the person inserts a citation.

use super::super::html_escape;
use super::super::plugin_pages::{Client, MAX_TEXT, Notice, Unread, Values, View, build_request, field_name, options_html, result_html};
use super::super::plugins::alert;
use axum::http::StatusCode;
use linchpin_plugin_contract::{
    Effect, Manifest,
    manifest::{Action, App, Control},
    wire::{Item, Section, WireResult},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;

/// A slow plugin service must not keep a person from a document.
const WAIT: Duration = Duration::from_secs(5);
/// The Draft service accepts no more for the source of a citation.
const MAX_NAME: usize = 200;
const MAX_URL: usize = 2048;

/// Whether the page has Research. A firm without External Plugins does not see it.
pub(super) async fn offered(plugins: Option<&Client>) -> bool {
    let Some(plugins) = plugins else { return false };
    !matches!(tokio::time::timeout(WAIT, plugins.usable()).await, Ok(Err(Unread::NotActivated)))
}

pub(super) const TAB: &str = "<details data-product-tab data-panel-id=\"research\"><summary>Research</summary>\
    <p>Nothing is sent when you open this or type here. A search button sends only the words that it names. Nothing from this document is sent.</p>\
    <div id=\"draft-research\"></div><p id=\"draft-research-state\" role=\"status\"></p></details>";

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

fn for_draft(view: &View) -> bool {
    view.manifest.apps().contains(&App::Draft)
}

fn words(why: Unread) -> &'static str {
    match why {
        Unread::NotActivated => "Your firm does not have External Plugins.",
        Unread::Problem(_, words) => words,
    }
}

/// The search fields of each plugin. This asks only the plugin service of the firm.
pub(super) async fn pane(plugins: &Client) -> String {
    let usable = match plugins.usable().await {
        Ok(usable) => usable,
        Err(why) => return alert(words(why)),
    };
    let mut html = String::new();
    for (at, entry) in usable.iter().enumerate() {
        match plugins.view(&entry.package).await {
            Ok(view) if for_draft(&view) => html += &plugin(&view, at),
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
        format!("<div class=\"draft-field\"><label for=\"{key}\">{}</label>{control}</div>", html_escape(label))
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
    let disabled = if view.setup_required { " disabled" } else { "" };
    let buttons: String = searches(manifest)
        .map(|(label, action)| {
            let names: Vec<String> = labels
                .iter()
                .filter(|(id, _)| action.inputs().iter().any(|input| input == id))
                .map(|(_, label)| format!("“{}”", html_escape(label)))
                .collect();
            let names = if names.is_empty() { "no words".to_owned() } else { format!("only {}", names.join(" and ")) };
            let action = html_escape(action.id());
            format!(
                "<p><button type=\"button\" data-research-run=\"{action}\" aria-describedby=\"research-{at}-to-{action}\"{disabled}>{}</button> \
                 <span id=\"research-{at}-to-{action}\">Sends {names} to <code>{}</code>.</span></p>",
                html_escape(label),
                html_escape(&view.destination)
            )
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

/// Sends the words to the plugin. `changed` tells the page to read the plugins again.
pub(super) async fn search(plugins: &Client, search: &Search) -> Value {
    let refuse = |words: &str, changed: bool| json!({"html": alert(words), "changed": changed});
    let view = match plugins.view(&search.package).await {
        Ok(view) if for_draft(&view) => view,
        Ok(_) => return refuse("You cannot use this plugin in Draft now. Nothing was sent.", true),
        Err(why) => return refuse(&format!("{} Nothing was sent.", words(why)), true),
    };
    if view.revision != search.revision {
        return refuse("The plugin or its destination changed. Nothing was sent. Check the fields, and then search again.", true);
    }
    let Some((_, action)) = searches(&view.manifest).find(|(_, action)| action.id() == search.action) else {
        return refuse("This search is not available now. Nothing was sent.", true);
    };
    let request = match build_request(&view.manifest, action, &search.values) {
        Ok(request) => request,
        Err(problem) => return refuse(&format!("{problem} Nothing was sent."), false),
    };
    match plugins.result(&view, action, request, None).await {
        Ok(result) => json!({"html": show(&result), "changed": false}),
        Err(Notice { status, html }) => json!({"html": html, "changed": status == StatusCode::CONFLICT}),
    }
}

fn show(result: &WireResult) -> String {
    let insert = |section: &Section, item: &Item| citation(result, section, item).map_or_else(String::new, |citation| citation.button());
    format!(
        "<p><strong>Retrieved, not verified.</strong> Linchpin did not check this result. Read the source before you use it.</p>{}",
        result_html(result, insert)
    )
}

/// Text with an approved link, and where it came from.
struct Citation<'a> {
    text: String,
    url: &'a str,
    name: &'a str,
    fetched_at: &'a str,
    /// The text is not next to the button yet.
    unseen: bool,
}

/// The citation for an item with an approved link. In a section with the name Source, the item is
/// the subject of the card itself.
fn citation<'a>(result: &'a WireResult, section: &Section, item: &'a Item) -> Option<Citation<'a>> {
    let WireResult::Card { title, fields, source, .. } = result else { return None };
    let url = item.url.as_deref()?;
    let line = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let subject = section.label == "Source";
    let text = if subject {
        let (title, cited) = (line(title), fields.iter().find(|field| field.label == "Citation").map(|field| line(&field.value)));
        match cited {
            Some(cited) if title.is_empty() => cited,
            Some(cited) if !cited.is_empty() && !title.contains(&cited) => format!("{title}, {cited}"),
            _ => title,
        }
    } else {
        line(&item.text)
    };
    let fits = |text: &str, max: usize| text.len() <= max && !text.chars().any(char::is_control);
    let usable = !text.is_empty() && fits(&text, MAX_TEXT) && fits(url, MAX_URL) && url.starts_with("https://") && fits(&source.name, MAX_NAME);
    usable.then_some(Citation { text, url, name: &source.name, fetched_at: &source.fetched_at, unseen: subject })
}

impl Citation<'_> {
    fn button(&self) -> String {
        let text = html_escape(&self.text);
        let seen = if self.unseen { format!("<br>Citation: {text}") } else { String::new() };
        format!(
            "{seen} <button type=\"button\" data-research-insert=\"{text}\" data-url=\"{}\" data-name=\"{}\" data-fetched=\"{}\" aria-label=\"Insert citation: {text}\">Insert citation</button>",
            html_escape(self.url),
            html_escape(self.name),
            html_escape(self.fetched_at),
        )
    }
}

/// Where a citation in a saved document came from. The Draft service keeps it with the text.
#[derive(Deserialize, Clone)]
pub(super) struct Source {
    name: String,
    url: String,
    fetched_at: String,
}

pub(super) fn sources(sources: &[Source]) -> String {
    if sources.is_empty() {
        return String::new();
    }
    let rows: String = sources
        .iter()
        .map(|source| {
            let url = html_escape(&source.url);
            format!(
                "<li><a href=\"{url}\" target=\"_blank\" rel=\"noopener noreferrer\">{url} (opens in a new tab)</a><br>{}, retrieved {}</li>",
                html_escape(&source.name),
                super::when(&source.fetched_at)
            )
        })
        .collect();
    format!("<h3>Sources in this document</h3><p>Retrieved, not verified.</p><ul class=\"draft-versions\">{rows}</ul>")
}
