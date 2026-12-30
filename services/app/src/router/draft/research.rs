//! Research beside a document (ADR 0026): the plugins that name Draft and that this person can use.
//!
//! A request here has the plugin, its action and the words that the person typed. It has no field
//! for a document, so nothing from a document can go to a plugin. A result is data that Linchpin
//! did not check. It enters the document only when the person inserts a citation.

use super::super::html_escape;
use super::super::plugin_pages::{Client, MAX_TEXT, Unread};
use super::super::ui::Button;
use linchpin_plugin_contract::wire::{Item, Section, WireResult};
use serde::Deserialize;
use std::time::Duration;

/// A slow plugin service must not keep a person from a document.
const WAIT: Duration = Duration::from_secs(5);
/// The Draft service accepts no more for the source of a citation.
const MAX_NAME: usize = 200;
const MAX_URL: usize = 2048;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Placement {
    Off,
    Legacy,
    Shared,
}

// During a mixed upgrade keep all Draft providers together on the old tab.
pub(super) async fn offered(plugins: Option<&Client>) -> Placement {
    let Some(plugins) = plugins else { return Placement::Off };
    let check = async {
        let entries = match plugins.usable().await {
            Ok(entries) => entries,
            Err(Unread::NotActivated) => return Placement::Off,
            Err(_) => return Placement::Legacy,
        };
        let mut placement = Placement::Off;
        for entry in entries {
            if !entry.apps.iter().any(|app| app == "draft") {
                continue;
            }
            if !matches!(plugins.view(&entry.package).await, Ok(view) if super::super::research::Scope::Panel.allows(&view)) {
                return Placement::Legacy;
            }
            placement = Placement::Shared;
        }
        placement
    };
    tokio::time::timeout(WAIT, check).await.unwrap_or(Placement::Legacy)
}

pub(in crate::router) fn insert(result: &WireResult, section: &Section, item: &Item) -> String {
    citation(result, section, item).map_or_else(String::new, |citation| citation.button())
}

pub(super) const TAB: &str = "<details data-product-tab data-panel-id=\"research\"><summary>Research</summary>\
    <p>Nothing is sent when you open this or type here. A search button sends only the words that it names. Nothing from this document is sent.</p>\
    <div id=\"draft-research\"></div><p id=\"draft-research-state\" role=\"status\"></p></details>";

/// Text with an approved link, and where it came from.
pub(super) struct Citation<'a> {
    text: String,
    url: &'a str,
    name: &'a str,
    fetched_at: &'a str,
    /// The text is not next to the button yet.
    unseen: bool,
}

/// The citation for an item with an approved link. In a section with the name Source, the item is
/// the subject of the card itself.
pub(super) fn citation<'a>(result: &'a WireResult, section: &Section, item: &'a Item) -> Option<Citation<'a>> {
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
    pub(super) fn button(&self) -> String {
        let seen = if self.unseen { format!("<br>Citation: {}", html_escape(&self.text)) } else { String::new() };
        let button = Button::soft("Insert citation")
            .attr("data-research-insert", &self.text)
            .attr("data-url", self.url)
            .attr("data-name", self.name)
            .attr("data-fetched", self.fetched_at)
            .named(&format!("Insert citation: {}", self.text));
        format!("<br><code>{}</code>{seen} {button}", html_escape(self.url))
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
