//! Recipient validation for the Sign page. Mirrors `packageInput.validate` in
//! the hosted Signing package so the page refuses what Signing would refuse.
//!
//! Signing accepts an email only when Go's `mail.ParseAddress` returns no display name and an
//! address byte-equal to the input. That leaves a bare `local@domain`: `local` and `domain` are
//! dot-atoms (no empty segment, so no leading, trailing or doubled dot) built from printable
//! ASCII or any non-ASCII character except `()<>[]:;@\,"` and space. Quoted local parts and
//! domain literals are never byte-equal after parsing or are not accepted here.
//! shortcut: domain literals (`a@[1.2.3.4]`) are refused here; Go may accept them. Upgrade if
//! a firm needs them.

pub const MAX_NAME_CHARS: usize = 255;
pub const MAX_EMAIL_BYTES: usize = 254;
pub const MAX_RECIPIENTS: usize = 10;

#[derive(Debug, PartialEq, Eq)]
pub enum RecipError {
    NameEmpty,
    NameTooLong,
    EmailEmpty,
    EmailTooLong,
    EmailInvalid,
    EmailDuplicate,
}

impl RecipError {
    pub fn message(&self) -> &'static str {
        match self {
            Self::NameEmpty => "Enter a name.",
            Self::NameTooLong => "Name must be 255 characters or fewer.",
            Self::EmailEmpty => "Enter an email address.",
            Self::EmailTooLong => "Email must be 254 characters or fewer.",
            Self::EmailInvalid => "Enter an email address like name@example.com, with no display name.",
            Self::EmailDuplicate => "This email address is already a recipient.",
        }
    }

    /// True when the error belongs to the name input; false for the email input.
    pub fn is_name(&self) -> bool {
        matches!(self, Self::NameEmpty | Self::NameTooLong)
    }
}

fn atext(c: char) -> bool {
    let vchar = ('!'..='~').contains(&c) || !c.is_ascii();
    vchar && !"()<>[]:;@\\,\"".contains(c) && !c.is_whitespace()
}

fn dot_atom(s: &str) -> bool {
    !s.is_empty() && s.split('.').all(|part| !part.is_empty() && part.chars().all(atext))
}

/// `name` and `email` are already trimmed. `existing` holds the emails already added.
pub fn validate<'a>(name: &str, email: &str, mut existing: impl Iterator<Item = &'a str>) -> Result<(), RecipError> {
    if name.is_empty() {
        return Err(RecipError::NameEmpty);
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(RecipError::NameTooLong);
    }
    if email.is_empty() {
        return Err(RecipError::EmailEmpty);
    }
    if email.len() > MAX_EMAIL_BYTES {
        return Err(RecipError::EmailTooLong);
    }
    let Some((local, domain)) = email.split_once('@') else {
        return Err(RecipError::EmailInvalid);
    };
    if !dot_atom(local) || !dot_atom(domain) {
        return Err(RecipError::EmailInvalid);
    }
    let lower = email.to_lowercase();
    if existing.any(|e| e.to_lowercase() == lower) {
        return Err(RecipError::EmailDuplicate);
    }
    Ok(())
}

/// Up to two letters that stand for a person beside their name: the first and the last word's.
pub fn initials(name: &str) -> String {
    let mut letters = name.split_whitespace().filter_map(|word| word.chars().find(|c| c.is_alphanumeric()));
    let first = letters.next();
    first.into_iter().chain(letters.next_back()).flat_map(char::to_uppercase).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(name: &str, email: &str) -> Result<(), RecipError> {
        validate(name, email, std::iter::empty())
    }

    #[test]
    fn accepts_what_signing_accepts() {
        for ok in ["a@example.com", "first.last+tag@sub.example.co", "a@b", "o'brien@example.com", "ünï@exämple.com"] {
            assert_eq!(check("A", ok), Ok(()), "{ok}");
        }
    }

    #[test]
    fn refuses_what_signing_refuses() {
        for bad in [
            "plain",
            "a@",
            "@b.com",
            "a b@c.com",
            "a@b@c.com",
            ".a@b.com",
            "a.@b.com",
            "a..b@c.com",
            "a@b..com",
            "a@.com",
            "<a@b.com>",
            "Al <a@b.com>",
            "\"a\"@b.com",
            "a@b.com,c@d.com",
            "(c)a@b.com",
        ] {
            assert_eq!(check("A", bad), Err(RecipError::EmailInvalid), "{bad}");
        }
    }

    #[test]
    fn enforces_length_limits_like_signing() {
        assert_eq!(check("", "a@b.com"), Err(RecipError::NameEmpty));
        assert_eq!(check(&"n".repeat(255), "a@b.com"), Ok(()));
        assert_eq!(check(&"n".repeat(256), "a@b.com"), Err(RecipError::NameTooLong));
        // 254 bytes passes the length check; 255 fails it. Name is counted in characters, email in bytes.
        let at_limit = format!("{}@b.com", "a".repeat(254 - 6));
        assert_eq!(at_limit.len(), 254);
        assert_eq!(check("A", &at_limit), Ok(()));
        assert_eq!(check("A", &format!("a{at_limit}")), Err(RecipError::EmailTooLong));
        assert_eq!(check("A", ""), Err(RecipError::EmailEmpty));
    }

    #[test]
    fn duplicate_is_case_insensitive_and_routes_to_email() {
        let e = validate("B", "ALICE@Example.COM", ["alice@example.com"].into_iter());
        assert_eq!(e, Err(RecipError::EmailDuplicate));
        assert!(!RecipError::EmailDuplicate.is_name());
        assert!(RecipError::NameTooLong.is_name());
    }

    #[test]
    fn initials_are_the_first_and_last_words_letters() {
        for (name, want) in [("Dana Whitfield", "DW"), ("jo", "J"), ("Ana de la (Cruz)", "AC"), ("\u{e9}lodie Roy", "\u{c9}R"), ("--", ""), ("", "")]
        {
            assert_eq!(initials(name), want, "{name}");
        }
    }
}
