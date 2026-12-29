//! What the person reads when there is no text, and what they can do.

/// The limits of the host (`services/app/src/convert.rs`). The host checks them again.
pub const MAX_FILE_BYTES: u32 = 32 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub title: &'static str,
    pub text: String,
    /// The same file can work later, so it stays chosen.
    pub again: bool,
    /// The person must sign in first.
    pub sign_in: bool,
}

fn refused(title: &'static str, text: &str) -> Problem {
    Problem { title, text: text.to_owned(), again: false, sign_in: false }
}

fn later(title: &'static str, text: &str) -> Problem {
    Problem { again: true, ..refused(title, text) }
}

/// A file that the host would refuse. This saves the upload.
pub fn before_upload(name: &str, size: f64) -> Option<Problem> {
    let ending = name.rsplit_once('.').map(|(_, ending)| ending.to_ascii_lowercase()).unwrap_or_default();
    if matches!(ending.as_str(), "png" | "jpg" | "jpeg" | "tif" | "tiff" | "heic") {
        Some(from_host("picture"))
    } else if !matches!(ending.as_str(), "pdf" | "docx") {
        Some(from_host("format"))
    } else if size > f64::from(MAX_FILE_BYTES) {
        let text = format!("The limit is 32 MB. This file is {}. Split it, or save a smaller copy.", size_words(size));
        Some(refused("This file is too large", &text))
    } else if size < 1.0 {
        Some(refused("This file is empty", "Choose a different file."))
    } else {
        None
    }
}

pub fn more_than_one() -> Problem {
    refused("Convert reads one file at a time", "Choose one file.")
}

pub fn no_connection() -> Problem {
    later("The connection was lost", "Check your connection. Then choose Convert again.")
}

/// The error code in an answer that has no text. A proxy in front of the host can answer without a code.
pub fn code(status: u16, body: &str) -> String {
    let sent = serde_json::from_str::<serde_json::Value>(body).ok().and_then(|body| Some(body.get("error")?.as_str()?.to_owned()));
    sent.unwrap_or_else(|| {
        match status {
            401 => "signed_out",
            403 => "not_permitted",
            413 => "too_large",
            502..=504 => "busy",
            _ => "failed",
        }
        .to_owned()
    })
}

/// The words for an error code of the host.
pub fn from_host(code: &str) -> Problem {
    match code {
        "format" => refused(
            "Linchpin cannot read this type of file",
            "Choose a PDF or a Word file (.docx). Save an old Word file (.doc) as .docx first. A Word file with a password also gives this message.",
        ),
        "picture" => refused("This file is a picture", "Linchpin does not read pictures or scans yet. PDF and Word files with typed text work."),
        "no_typed_text" => {
            refused("This file is a scan", "It has no typed text, and Linchpin does not read scans yet. PDF and Word files with typed text work.")
        }
        "password" => refused("This file has a password", "Save a copy without the password. Then choose the copy."),
        "too_large" => refused("This file is too large", "The limit is 32 MB. Split the file, or save a smaller copy."),
        "too_many_pages" => refused("This file has too many pages", "The limit is 200 pages. Split the file, then convert each part."),
        "text_too_long" => refused("This file has too much text", "Split the file, then convert each part."),
        "unreadable" => {
            refused("Linchpin could not open this file", "It can be damaged. Open it in its own program, save a new copy and choose the copy.")
        }
        "too_complex" | "timed_out" => refused("The file took too long", "Split the file, then convert each part."),
        "busy" => later("The server is busy", "It reads files for other people now. Choose Convert again in a few minutes."),
        "upload_timed_out" => later("The upload took too long", "Check your connection. Then choose Convert again."),
        "disconnected" => later("Linchpin cannot check your session", "You are not signed out. Choose Convert again in a few minutes."),
        "signed_out" => {
            Problem { sign_in: true, ..later("You are signed out", "Sign in again in a new tab. Then come back here and choose Convert again.") }
        }
        "not_permitted" => refused("You cannot use Convert", "Ask your administrator for access."),
        "not_set_up" => refused("Convert is not set up on this server", "Ask your administrator."),
        _ => {
            later("The server could not read the file", "The file can be correct. Choose Convert again. If this continues, tell your administrator.")
        }
    }
}

/// The same units as Share.
pub fn size_words(bytes: f64) -> String {
    if bytes < 1e3 {
        format!("{bytes:.0} B")
    } else if bytes < 1e6 {
        format!("{:.0} KB", bytes / 1e3)
    } else {
        format!("{:.1} MB", bytes / 1e6)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_pdf_or_word_file_of_the_right_size_is_sent() {
        for name in ["lease.pdf", "Lease.PDF", "a.b.docx"] {
            assert_eq!(before_upload(name, 10.0), None, "{name}");
        }
        for name in ["lease.doc", "lease", "lease.pdf.exe", ""] {
            assert_eq!(before_upload(name, 10.0), Some(from_host("format")), "{name}");
        }
        assert_eq!(before_upload("scan.JPG", 10.0), Some(from_host("picture")));
        assert_eq!(before_upload("a.pdf", f64::from(MAX_FILE_BYTES)), None);
        let large = before_upload("a.pdf", f64::from(MAX_FILE_BYTES) + 1.0);
        assert!(large.is_some_and(|problem| problem.text.contains("33.6 MB")), "a size at the limit must not read as 32 MB");
        assert!(before_upload("a.pdf", 0.0).is_some());
    }

    #[test]
    fn a_refused_file_is_not_offered_again() {
        for code in ["busy", "signed_out", "disconnected", "upload_timed_out", "failed", "a code from later"] {
            assert!(from_host(code).again, "{code}");
        }
        for code in ["format", "picture", "no_typed_text", "password", "too_many_pages", "text_too_long", "unreadable", "too_complex", "timed_out"] {
            assert!(!from_host(code).again, "{code}");
        }
        assert!(from_host("signed_out").sign_in && !from_host("busy").sign_in);
    }

    #[test]
    fn the_code_comes_from_the_host_or_the_status() {
        assert_eq!(code(422, r#"{"error":"password"}"#), "password");
        for (status, wanted) in [(413, "too_large"), (401, "signed_out"), (502, "busy"), (500, "failed")] {
            assert_eq!(code(status, "<html>proxy</html>"), wanted);
        }
    }

    #[test]
    fn sizes_have_the_units_of_share() {
        assert_eq!([12.0, 45_600.0, 2_340_000.0].map(size_words), ["12 B", "46 KB", "2.3 MB"].map(String::from));
    }
}
