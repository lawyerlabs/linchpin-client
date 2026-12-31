//! Synthetic settings overviews. Only the host chooses the sections and their destinations.
use super::{Column, Icon, Message, Tone, icon, state_html, table};
use crate::router::html_escape;

struct Setting {
    name: &'static str,
    value: &'static str,
    status: String,
    destination: Option<&'static str>,
}

fn ready(label: &'static str) -> String {
    state_html(label, Icon::Check, Tone::Good)
}

fn overview(application: &str, readiness: Message, settings: impl IntoIterator<Item = Setting>) -> String {
    let columns = [Column::Name("Setting"), Column::Detail("Value"), Column::State("Status")];
    let rows = settings.into_iter().map(|setting| {
        let name = html_escape(setting.name);
        let label = match setting.destination {
            Some(href) => format!(r#"<a href="{}">{name} {}</a>"#, html_escape(href), icon(Icon::Next)),
            None => name,
        };
        vec![label, html_escape(setting.value), setting.status]
    });
    format!(r#"<h1>{}</h1>{readiness}<h2 id="overview">Overview</h2>{}"#, html_escape(application), table("overview", &columns, rows))
}

pub(super) fn assistant() -> String {
    let header = overview(
        "Assistant",
        Message::warn(r##"Give staff access to use the local model. <a href="#h-access">Review staff access</a>."##),
        [
            Setting { name: "Version", value: "1.0.0", status: ready("Installed"), destination: None },
            Setting { name: "Licence", value: "Chat", status: ready("Active"), destination: None },
            Setting { name: "Application", value: "Assistant", status: ready("Enabled"), destination: None },
            Setting {
                name: "Access",
                value: "0 of 2 staff",
                status: state_html("No access", Icon::Warn, Tone::Warn),
                destination: Some("#h-access"),
            },
            Setting { name: "Firm AI", value: "Local model · sample", status: ready("Configured"), destination: Some("firm-ai") },
        ],
    );
    let access = super::super::plugins::assistant_access_example();
    format!(r#"{header}<h2 id="h-access">Staff access</h2>{access}"#)
}

pub(super) fn research() -> String {
    overview(
        "CanLII research",
        Message::good("Ready for staff with access. Searches have not been tested."),
        [
            Setting { name: "Version", value: "0.3.0", status: ready("Installed"), destination: None },
            Setting { name: "Licence", value: "External Plugins", status: ready("Active"), destination: None },
            Setting { name: "Application", value: "CanLII research", status: ready("Enabled"), destination: None },
            Setting { name: "Access", value: "1 of 2 staff", status: ready("Granted"), destination: Some("plugin#h-access") },
            Setting { name: "Keys", value: "CanLII API key", status: ready("Configured"), destination: Some("plugin#h-keys") },
            Setting {
                name: "Advanced",
                value: "Version and installation",
                status: state_html("Review", Icon::Info, Tone::Info),
                destination: Some("plugin#h-state"),
            },
        ],
    )
}
