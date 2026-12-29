//! The answer of the host, and the words that the screen, the copy and the download say about it.

use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Text,
    /// There is text, but some content was left out.
    Check,
    NotRead,
}

impl State {
    /// The name of the state in the page's parts.
    pub fn key(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Check => "check",
            Self::NotRead => "not_read",
        }
    }

    pub fn words(self) -> &'static str {
        match self {
            Self::Text => "Text from the file",
            Self::Check => "Check this page",
            Self::NotRead => "Not read",
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct Page {
    pub number: usize,
    pub state: State,
    pub notes: Vec<String>,
    /// Markdown, with each note as a mark in front.
    pub text: String,
}

impl Page {
    /// The text without its marks. The screen shows the notes as messages, and so does not need the marks too.
    pub fn body(&self) -> &str {
        let mut rest = self.text.as_str();
        for note in &self.notes {
            match rest.strip_prefix(&format!("> **[{note}]**")) {
                Some(after) => rest = after.trim_start_matches('\n'),
                None => return &self.text,
            }
        }
        rest
    }
}

#[derive(Debug, Deserialize)]
pub struct Answer {
    kind: String,
    pub complete: bool,
    /// The first lines of each copy and download.
    heading: String,
    pub pages: Vec<Page>,
}

impl Answer {
    /// `None` if this is not an answer that the screen can show.
    pub fn read(json: &str) -> Option<Self> {
        serde_json::from_str::<Self>(json).ok().filter(|answer| !answer.pages.is_empty())
    }

    /// A Word file has no pages: all its text is one part.
    pub fn is_word(&self) -> bool {
        self.kind == "docx"
    }

    fn not_read(&self) -> usize {
        self.pages.iter().filter(|page| page.state == State::NotRead).count()
    }

    /// The copy of all text, and the download.
    pub fn all_text(&self) -> String {
        let mut out = self.heading.clone();
        for page in &self.pages {
            out.push_str("\n\n");
            out.push_str(&page.text);
        }
        out.push('\n');
        out
    }

    /// One page to copy. It has the same first lines and marks as the download.
    pub fn page_text(&self, index: usize) -> Option<String> {
        self.pages.get(index).map(|page| format!("{}\n\n{}\n", self.heading, page.text))
    }

    /// The label of the download button, and the short one for a phone.
    pub fn download_label(&self) -> (String, String) {
        let (total, missing) = (self.pages.len(), self.not_read());
        if self.complete {
            ("Download text".to_owned(), "Download".to_owned())
        } else if missing > 0 {
            let read = total - missing;
            (format!("Download {read} of {total} pages"), format!("Download {read} of {total}"))
        } else {
            ("Download incomplete text".to_owned(), "Download incomplete".to_owned())
        }
    }

    /// `lease.pdf` becomes `lease.md`, or `lease-incomplete.md`.
    pub fn file_name(&self, chosen: &str) -> String {
        let stem = chosen.rsplit_once('.').map_or(chosen, |(stem, _)| stem);
        let safe: String = stem.chars().map(|c| if c.is_control() || r#"/\:*?"<>|"#.contains(c) { '-' } else { c }).take(120).collect();
        let name = safe.trim().trim_start_matches('.');
        let name = if name.is_empty() { "document" } else { name };
        format!("{name}{}.md", if self.complete { "" } else { "-incomplete" })
    }

    pub fn count_words(&self) -> String {
        match (self.is_word(), self.pages.len()) {
            (true, _) => "Word file. It has no page pictures.".to_owned(),
            (false, 1) => "1 page".to_owned(),
            (false, total) => format!("{total} pages"),
        }
    }

    /// What the person must know about the whole text.
    pub fn summary(&self) -> String {
        const PRIVATE: &str = "The text is not redacted. It can contain names and private details.";
        if self.complete {
            return PRIVATE.to_owned();
        }
        let missing = match (self.not_read(), self.pages.iter().find(|page| page.state == State::NotRead)) {
            (1, Some(page)) => format!("Page {} was not read. The download has a mark in its place.", page.number),
            (0, _) => "Some content was left out. The download has a mark for it.".to_owned(),
            (missing, _) => format!("{missing} of {} pages were not read. The download has a mark in each place.", self.pages.len()),
        };
        format!("{missing} {PRIVATE}")
    }

    /// How many pages to look at, for the list of pages. Empty if there are none.
    pub fn check_words(&self) -> String {
        match self.pages.iter().filter(|page| page.state != State::Text).count() {
            0 => String::new(),
            1 => "1 page to check".to_owned(),
            pages => format!("{pages} pages to check"),
        }
    }

    /// The page that the message about the whole text offers: the first one that was not read, or else the first to check.
    pub fn first_to_open(&self) -> Option<usize> {
        let first = |state| self.pages.iter().position(|page| page.state == state);
        first(State::NotRead).or_else(|| first(State::Check))
    }

    /// The next page to check after `index`. After the last one, it starts again.
    pub fn next_to_check(&self, index: usize) -> Option<usize> {
        let total = self.pages.len();
        (1..=total).map(|step| (index + step) % total).find(|at| self.pages.get(*at).is_some_and(|page| page.state != State::Text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(complete: bool, states: &[(&str, &str)]) -> Answer {
        let pages: Vec<_> = states
            .iter()
            .enumerate()
            .map(|(at, (state, text))| {
                let notes: Vec<String> = if *state == "text" { vec![] } else { vec![format!("Note {}", at + 1)] };
                let marks: String = notes.iter().map(|note| format!("> **[{note}]**\n\n")).collect();
                serde_json::json!({"number": at + 1, "state": state, "notes": notes, "text": format!("{marks}{text}").trim_end()})
            })
            .collect();
        let json = serde_json::json!({"kind": "pdf", "complete": complete, "heading": "> **[Heading]**", "pages": pages}).to_string();
        Answer::read(&json).unwrap_or_else(|| Answer { kind: String::new(), complete, heading: String::new(), pages: vec![] })
    }

    /// The marks come from the host. No copy or download can lose them.
    #[test]
    fn each_output_has_the_heading_and_the_marks() {
        let answer = answer(false, &[("text", "One"), ("not_read", ""), ("check", "Three")]);
        assert_eq!(answer.all_text(), "> **[Heading]**\n\nOne\n\n> **[Note 2]**\n\n> **[Note 3]**\n\nThree\n");
        assert_eq!(answer.page_text(1).as_deref(), Some("> **[Heading]**\n\n> **[Note 2]**\n"));
        assert_eq!(answer.page_text(9), None);
    }

    #[test]
    fn the_screen_shows_each_note_once() {
        let answer = answer(false, &[("not_read", ""), ("check", "Three")]);
        assert_eq!((answer.pages[0].body(), answer.pages[1].body()), ("", "Three"));
        let odd = Page { number: 1, state: State::Check, notes: vec!["Other".into()], text: "> **[Note]**\n\nText".into() };
        assert_eq!(odd.body(), odd.text, "a mark that is not known stays");
    }

    #[test]
    fn an_incomplete_download_says_so_in_its_button_and_its_name() {
        let whole = answer(true, &[("text", "One")]);
        assert_eq!((whole.download_label().0.as_str(), whole.file_name("lease.pdf").as_str()), ("Download text", "lease.md"));
        let part = answer(false, &[("text", "One"), ("not_read", ""), ("text", "Three")]);
        assert_eq!(part.download_label(), ("Download 2 of 3 pages".to_owned(), "Download 2 of 3".to_owned()));
        assert_eq!(part.file_name("lease.v2.pdf"), "lease.v2-incomplete.md");
        let pictures = answer(false, &[("check", "One")]);
        assert_eq!(pictures.download_label().0, "Download incomplete text");
    }

    #[test]
    fn a_file_name_is_safe() {
        let answer = answer(true, &[("text", "One")]);
        assert_eq!(answer.file_name("a/b\\c\n:d.pdf"), "a-b-c--d.md");
        for name in ["", ".pdf", "  .pdf", "..."] {
            assert_eq!(answer.file_name(name), "document.md", "{name:?}");
        }
        assert!(answer.file_name(&"é".repeat(500)).chars().count() < 130);
    }

    #[test]
    fn the_summary_names_what_is_missing() {
        let summary = |states: &[(&str, &str)]| answer(false, states).summary();
        assert!(summary(&[("text", "a"), ("not_read", "")]).starts_with("Page 2 was not read."));
        assert!(summary(&[("not_read", ""), ("text", "a"), ("not_read", "")]).starts_with("2 of 3 pages were not read."));
        assert!(summary(&[("check", "a")]).starts_with("Some content was left out."));
        for whole in [answer(true, &[("text", "a")]), answer(false, &[("check", "a")])] {
            assert!(whole.summary().contains("not redacted") && !whole.summary().contains("blank"));
        }
    }

    #[test]
    fn next_to_check_goes_around() {
        let pages = answer(false, &[("check", "a"), ("text", "b"), ("not_read", ""), ("text", "d")]);
        assert_eq!((pages.next_to_check(0), pages.next_to_check(2), pages.next_to_check(3)), (Some(2), Some(0), Some(0)));
        assert_eq!(pages.first_to_open(), Some(2), "the message names a page that was not read");
        assert_eq!(answer(false, &[("text", "a"), ("check", "b")]).first_to_open(), Some(1));
        assert_eq!(answer(true, &[("text", "a")]).next_to_check(0), None);
        assert_eq!(answer(false, &[("check", "a")]).next_to_check(0), Some(0));
    }

    #[test]
    fn an_answer_without_pages_is_refused() {
        assert!(Answer::read(r#"{"kind":"pdf","complete":true,"heading":"","pages":[]}"#).is_none());
        assert!(Answer::read("<html>").is_none());
    }
}
