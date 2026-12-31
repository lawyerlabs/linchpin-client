//! Icons for server-rendered pages: our own line drawings on a 24-unit grid. They are decoration, so
//! assistive technology does not get them and each one stands beside a word.

const RING: &str = "M3 12a9 9 0 1 0 18 0 9 9 0 1 0-18 0";

#[derive(Clone, Copy)]
pub(crate) enum Icon {
    Back,
    Bin,
    Calendar,
    Check,
    Clock,
    Cross,
    Document,
    Down,
    Draft,
    Find,
    Folder,
    Info,
    Minus,
    Next,
    Plus,
    Save,
    Up,
    Warn,
}

pub(super) fn icon(which: Icon) -> String {
    let (ring, path) = match which {
        Icon::Back => ("", "M14 6l-6 6 6 6"),
        Icon::Bin => ("", "M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v5M14 11v5"),
        Icon::Calendar => ("", "M4 6h16v14H4zM4 10.5h16M8 3.5V8M16 3.5V8"),
        Icon::Check => (RING, "M8 12.5l2.7 2.7L16 9.5"),
        Icon::Clock => (RING, "M12 7v5l3 2"),
        Icon::Cross => (RING, "M9 9l6 6M15 9l-6 6"),
        Icon::Document => ("", "M14 3H6v18h12V7zM14 3v5h4M9 12h6M9 16h6"),
        Icon::Down => ("", "M12 4v15M5.5 12.5 12 19l6.5-6.5"),
        Icon::Draft => ("", "M4 20l1.5-5L16 4.5l3.5 3.5L9 18.5z"),
        Icon::Find => ("M4.5 11a6.5 6.5 0 1 0 13 0 6.5 6.5 0 1 0-13 0", "M16 16l4.5 4.5"),
        Icon::Folder => ("", "M3 6h6l2 2.5h10V19H3zM9 13.5l2 2 4-4"),
        Icon::Info => (RING, "M12 11v5.5M12 7.6v.3"),
        Icon::Minus => ("", "M5 12h14"),
        Icon::Next => ("", "M10 6l6 6-6 6"),
        Icon::Plus => ("", "M12 5v14M5 12h14"),
        Icon::Save => ("", "M12 4v11m-5-5 5 5 5-5M4 20h16"),
        Icon::Up => ("", "M12 20V5M5.5 11.5 12 5l6.5 6.5"),
        Icon::Warn => ("", "M12 4 2.5 20h19zM12 10v4.5M12 17.2v.3"),
    };
    format!("<svg class=\"icon\" aria-hidden=\"true\" viewBox=\"0 0 24 24\"><path d=\"{ring}{path}\"></path></svg>")
}

/// How a status reads at a glance. The icon and the words carry the meaning; the colour repeats it.
#[derive(Clone, Copy)]
pub(super) enum Tone {
    Plain,
    Info,
    Good,
    Warn,
    Bad,
}

/// A status label. `words` is fixed text from this program, never text from a person.
pub(super) fn state_html(words: &'static str, which: Icon, tone: Tone) -> String {
    let tone = match tone {
        Tone::Plain => "",
        Tone::Info => " data-tone=\"info\"",
        Tone::Good => " data-tone=\"good\"",
        Tone::Warn => " data-tone=\"warn\"",
        Tone::Bad => " data-tone=\"bad\"",
    };
    format!("<span class=\"state\"{tone}>{}{words}</span>", icon(which))
}

/// A page heading with a count beside it. `spoken` is the full sentence for assistive technology.
pub(super) fn counted_heading(heading: &str, shown: &str, spoken: &str) -> String {
    format!(
        "<div class=\"list-head\"><h1 id=\"list-h\">{heading}</h1>\
         <p role=\"status\"><span aria-hidden=\"true\">{shown}</span><span class=\"visually-hidden\">{spoken}</span></p></div>"
    )
}
