//! Synthetic settings overviews. Only the host chooses the sections and their destinations.
use super::{Column, Icon, Message, Tone, action_label, state_html, table};
use crate::router::html_escape;

struct Setting {
    name: &'static str,
    value: &'static str,
    status: &'static str,
    destination: Option<&'static str>,
}

fn overview(application: &str, readiness: Message, settings: &[Setting]) -> String {
    let columns = [Column::Name("Setting"), Column::Detail("Value"), Column::State("Status"), Column::Actions("Action")];
    let rows = settings.iter().map(|setting| {
        let name = html_escape(setting.name);
        let action = setting.destination.map_or_else(String::new, |href| {
            format!(r#"<a class="row-action" href="{}" aria-label="Open {name}">{}</a>"#, html_escape(href), action_label(Icon::Next, "Open"))
        });
        let status = match setting.status {
            "No access" => state_html(setting.status, Icon::Warn, Tone::Warn),
            _ => state_html(setting.status, Icon::Check, Tone::Good),
        };
        vec![name, html_escape(setting.value), status, action]
    });
    format!(r#"<h1>{}</h1>{readiness}<h2 id="overview">Overview</h2>{}"#, html_escape(application), table("overview", &columns, rows))
}

pub(super) fn assistant() -> String {
    let header = overview(
        "Assistant",
        Message::warn(r##"Give staff access to use the local model. <a href="#h-access">Review staff access</a>."##),
        &[
            Setting { name: "Version", value: "1.0.0", status: "Installed", destination: None },
            Setting { name: "Licence", value: "Chat", status: "Active", destination: None },
            Setting { name: "Application", value: "Assistant", status: "Enabled", destination: None },
            Setting { name: "Access", value: "0 of 2 staff", status: "No access", destination: Some("#h-access") },
            Setting { name: "Configuration", value: "Local model · sample", status: "Configured", destination: Some("firm-ai") },
        ],
    );
    let access = super::super::plugins::assistant_access_example();
    format!(r#"{header}<h2 id="h-access">Staff access</h2>{access}"#)
}

pub(super) fn research() -> String {
    overview(
        "CanLII research",
        Message::good("Ready for staff with access. Searches have not been tested."),
        &[
            Setting { name: "Version", value: "0.3.0", status: "Installed", destination: None },
            Setting { name: "Licence", value: "External Plugins", status: "Active", destination: None },
            Setting { name: "Application", value: "CanLII research", status: "Enabled", destination: None },
            Setting { name: "Access", value: "1 of 2 staff", status: "Granted", destination: Some("plugin#h-access") },
            Setting { name: "Keys", value: "CanLII API key", status: "Configured", destination: Some("plugin#h-keys") },
            Setting { name: "Advanced", value: "Version and installation", status: "Enabled", destination: Some("plugin#h-state") },
        ],
    )
}
