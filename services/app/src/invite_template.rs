//! Subject and message templates for Sign invitation emails.
//!
//! Templates may contain the fields `{sender_name}`, `{document_title}`, and
//! `{firm_name}`.  A `{` that does not start one of those exact tokens is
//! refused at validate time.  Literal braces outside of field tokens are not
//! allowed; keep the template syntax intentionally simple.

pub const DEFAULT_SUBJECT: &str = "Invitation to sign";
pub const DEFAULT_MESSAGE: &str = "{sender_name} has invited you to sign {document_title}.";

pub const SUBJECT_MAX_CHARS: usize = 150;
pub const MESSAGE_MAX_CHARS: usize = 2000;

/// Values substituted into a template at send time.
pub struct Fields<'a> {
    pub sender_name: &'a str,
    pub document_title: &'a str,
    pub firm_name: &'a str,
}

/// Known field tokens (must stay in sync with `fill`).
const KNOWN_FIELDS: &[&str] = &["{sender_name}", "{document_title}", "{firm_name}"];

/// Returns `Err` if `s` is not a valid subject template.
///
/// Rules:
/// - Trimmed value must be non-empty.
/// - At most `SUBJECT_MAX_CHARS` Unicode characters (before fill).
/// - No control characters at all (includes CR, LF, tab, NUL, U+0085).
/// - No U+2028 or U+2029 (line/paragraph separator).
/// - Every `{` must start a known field token.
pub fn validate_subject(s: &str) -> Result<(), &'static str> {
    if s.trim().is_empty() {
        return Err("subject must not be empty");
    }
    if s.chars().count() > SUBJECT_MAX_CHARS {
        return Err("subject must be 150 characters or fewer");
    }
    if s.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')) {
        return Err("subject must not contain control characters");
    }
    validate_fields(s)
}

/// Returns `Err` if `s` is not a valid message template.
///
/// Rules:
/// - At most `MESSAGE_MAX_CHARS` Unicode characters (before fill).
/// - No control character except `\n` (the caller normalises `\r\n` → `\n`
///   before calling, so bare CR or CRLF sequences are already refused).
/// - No U+2028 or U+2029.
/// - Every `{` must start a known field token.
pub fn validate_message(s: &str) -> Result<(), &'static str> {
    if s.chars().count() > MESSAGE_MAX_CHARS {
        return Err("message must be 2000 characters or fewer");
    }
    if s.chars().any(|c| (c.is_control() && c != '\n') || matches!(c, '\u{2028}' | '\u{2029}')) {
        return Err("message must not contain control characters other than newline");
    }
    validate_fields(s)
}

/// Checks that every `{` in `s` begins a known field token.
fn validate_fields(s: &str) -> Result<(), &'static str> {
    let mut rest = s;
    while let Some(pos) = rest.find('{') {
        let tail = &rest[pos..];
        if !KNOWN_FIELDS.iter().any(|f| tail.starts_with(f)) {
            return Err("unknown field in template");
        }
        rest = &tail[1..]; // advance past `{`
    }
    Ok(())
}

/// Fills `{sender_name}`, `{document_title}`, and `{firm_name}` in `template`.
/// Filled values have control characters stripped before substitution.
/// Any text not matching a field token is preserved verbatim.
pub fn fill(template: &str, fields: &Fields<'_>) -> String {
    let sender_name = strip_controls(fields.sender_name);
    let document_title = strip_controls(fields.document_title);
    let firm_name = strip_controls(fields.firm_name);
    let fields = [("{sender_name}", sender_name.as_str()), ("{document_title}", document_title.as_str()), ("{firm_name}", firm_name.as_str())];
    // Single pass: substituted values are appended verbatim and never rescanned.
    let mut result = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(pos) = rest.find('{') {
        let tail = &rest[pos..];
        match fields.iter().find(|(token, _)| tail.starts_with(token)) {
            Some((token, value)) => {
                result.push_str(&rest[..pos]);
                result.push_str(value);
                rest = &tail[token.len()..];
            }
            None => {
                result.push_str(&rest[..=pos]);
                rest = &tail[1..];
            }
        }
    }
    result.push_str(rest);
    result
}

fn strip_controls(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid() {
        assert!(validate_subject(DEFAULT_SUBJECT).is_ok());
        assert!(validate_message(DEFAULT_MESSAGE).is_ok());
    }

    #[test]
    fn fill_substitutes_known_fields() {
        let result = fill(
            "{sender_name} has invited you to sign {document_title} for {firm_name}.",
            &Fields { sender_name: "Alice", document_title: "Contract", firm_name: "Acme Law" },
        );
        assert_eq!(result, "Alice has invited you to sign Contract for Acme Law.");
    }

    #[test]
    fn fill_does_not_expand_tokens_inside_values() {
        let result = fill(
            "{sender_name} sent {document_title} for {firm_name}",
            &Fields { sender_name: "{document_title}", document_title: "{firm_name}", firm_name: "{sender_name}" },
        );
        assert_eq!(result, "{document_title} sent {firm_name} for {sender_name}");
    }

    #[test]
    fn fill_keeps_unknown_braces_verbatim() {
        assert_eq!(fill("{x} {sender_name}", &Fields { sender_name: "A", document_title: "", firm_name: "" }), "{x} A");
    }

    #[test]
    fn fill_strips_controls_from_values() {
        let result = fill("{sender_name}", &Fields { sender_name: "Al\x00ice\r\n", document_title: "", firm_name: "" });
        assert_eq!(result, "Alice");
    }

    #[test]
    fn unknown_field_in_subject_refused() {
        assert!(validate_subject("Hello {recipient}").is_err());
        // Lone `{` without a valid token.
        assert!(validate_subject("Price is {5}").is_err());
    }

    #[test]
    fn unknown_field_in_message_refused() {
        assert!(validate_message("Hello {recipient_name}").is_err());
    }

    #[test]
    fn cr_in_subject_refused() {
        assert!(validate_subject("Sign\r here").is_err());
    }

    #[test]
    fn lf_in_subject_refused() {
        assert!(validate_subject("Sign\nhere").is_err());
    }

    #[test]
    fn tab_in_subject_refused() {
        assert!(validate_subject("Sign\there").is_err());
    }

    #[test]
    fn bare_cr_in_message_refused() {
        assert!(validate_message("Please\rsign").is_err());
    }

    #[test]
    fn tab_in_message_refused() {
        assert!(validate_message("Please\tsign").is_err());
    }

    #[test]
    fn newline_in_message_allowed() {
        assert!(validate_message("Line one\nLine two").is_ok());
    }

    #[test]
    fn too_long_subject_refused() {
        let s = "x".repeat(SUBJECT_MAX_CHARS + 1);
        assert!(validate_subject(&s).is_err());
    }

    #[test]
    fn exact_subject_length_allowed() {
        let s = "x".repeat(SUBJECT_MAX_CHARS);
        assert!(validate_subject(&s).is_ok());
    }

    #[test]
    fn too_long_message_refused() {
        let s = "x".repeat(MESSAGE_MAX_CHARS + 1);
        assert!(validate_message(&s).is_err());
    }

    #[test]
    fn paragraph_separator_in_subject_refused() {
        assert!(validate_subject("a\u{2028}b").is_err());
        assert!(validate_subject("a\u{2029}b").is_err());
    }

    #[test]
    fn paragraph_separator_in_message_refused() {
        assert!(validate_message("a\u{2028}b").is_err());
        assert!(validate_message("a\u{2029}b").is_err());
    }

    #[test]
    fn subject_trimmed_empty_refused() {
        assert!(validate_subject("   ").is_err());
        assert!(validate_subject("").is_err());
    }
}
