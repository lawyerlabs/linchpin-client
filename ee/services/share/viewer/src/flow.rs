//! The pure half of the viewer: the plain-English status texts, the HTTP body decoding and the
//! small helpers (spec §10.3). No `web-sys`, so the unit tests run natively. Every message is
//! fixed text: never a link, key, password or file name.

use linchpin_share_workflow::strict_json;
use linchpin_share_workflow::wire::{ClaimResponse, ErrorBody, ErrorCode, InfoResponse};

/// A step that failed: the server's error code, if the server sent a well-formed error body
/// that fits the response, and the attempts left after a wrong password. Anything else is a
/// network or protocol failure with no code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub code: Option<ErrorCode>,
    pub attempts_remaining: Option<u32>,
}

impl Failure {
    /// A network or protocol failure: nothing is known about the server's state, so the
    /// generic message is the only safe one.
    pub fn generic() -> Self {
        Self { code: None, attempts_remaining: None }
    }

    /// The plain-English message for this failure.
    pub fn message(&self) -> String {
        message_for(self.code, self.attempts_remaining)
    }
}

/// A response body the viewer decodes with strict JSON and then checks with the core crate's
/// own validation.
pub trait Decode: Sized {
    fn decode(body: &[u8]) -> std::result::Result<Self, Failure>;
}

impl Decode for InfoResponse {
    fn decode(body: &[u8]) -> std::result::Result<Self, Failure> {
        let value: InfoResponse = strict_json::from_slice(body).map_err(|_| Failure::generic())?;
        value.validate().map_err(|_| Failure::generic())?;
        Ok(value)
    }
}

impl Decode for ClaimResponse {
    fn decode(body: &[u8]) -> std::result::Result<Self, Failure> {
        let value: ClaimResponse = strict_json::from_slice(body).map_err(|_| Failure::generic())?;
        value.validate().map_err(|_| Failure::generic())?;
        Ok(value)
    }
}

/// Decodes the body of a response that came with the expected status. On another status, the
/// server's error body decides the failure. A body that does not parse strictly, does not
/// validate, or carries no code for its status is a protocol failure.
pub fn decode_ok<T: Decode>(status: u16, expected: u16, body: &[u8]) -> std::result::Result<T, Failure> {
    if status != expected {
        return Err(error_failure(status, body));
    }
    T::decode(body)
}

/// Decodes an error body: it must parse, validate, and name a code whose HTTP status is this
/// response's status; anything else is a protocol failure.
pub fn decode_error(status: u16, body: &[u8]) -> std::result::Result<ErrorBody, Failure> {
    let parsed = strict_json::from_slice::<ErrorBody>(body).map_err(|_| Failure::generic())?;
    if parsed.validate().is_err() || parsed.error.status() != status {
        return Err(Failure::generic());
    }
    Ok(parsed)
}

/// The failure for a response that was not the expected status.
pub fn error_failure(status: u16, body: &[u8]) -> Failure {
    match decode_error(status, body) {
        Ok(parsed) => Failure { code: Some(parsed.error), attempts_remaining: parsed.attempts_remaining },
        Err(failure) => failure,
    }
}

/// The link the browser holds: origin, path and fragment (spec §5.3).
pub fn link_text(origin: &str, pathname: &str, hash: &str) -> String {
    format!("{origin}{pathname}{hash}")
}

/// The address-bar path without the fragment, for `history.replaceState`.
pub fn path_without_fragment(pathname: &str, search: &str) -> String {
    format!("{pathname}{search}")
}

pub const WRONG_LINK: &str = "This link is not complete. Ask the sender for a new one.";
pub const ENTER_PASSWORD: &str = "Enter the password the sender gave you.";
pub const CHECKING: &str = "Checking the password. This can take a few seconds.";
pub const OPENING: &str = "Opening the message.";
pub const NO_LONGER: &str = "This message is no longer available. It may have been opened already, or it has expired.";
pub const RATE_LIMITED: &str = "Too many attempts from this network. Wait a minute and try again.";
pub const GENERIC: &str = "The message could not be opened. Nothing was saved.";
pub const OPENED: &str = "Message opened. Save the files before you close this page.";
pub const OPENED_DELETED: &str = "Message opened. It has been deleted from the server. Save the files before you close this page.";
pub const OPENED_NOT_TOLD: &str = "Message opened. The server was not told; the message may stay on the server until it expires.";

/// The status while the file objects download and decrypt.
pub fn downloading(n: usize, m: usize) -> String {
    format!("Downloading and decrypting file {n} of {m}.")
}

/// The status for one failed step. Nothing about the link, key, password or files goes in.
pub fn message_for(code: Option<ErrorCode>, attempts_remaining: Option<u32>) -> String {
    match code {
        Some(ErrorCode::WrongProof) => match attempts_remaining {
            Some(1) => "Wrong password. 1 attempt left.".into(),
            Some(n) => format!("Wrong password. {n} attempts left."),
            None => "The password is wrong.".into(),
        },
        Some(ErrorCode::NotAvailable | ErrorCode::NotFound) => NO_LONGER.into(),
        Some(ErrorCode::RateLimited) => RATE_LIMITED.into(),
        _ => GENERIC.into(),
    }
}

/// A human size, 1000-based: "12 KB", and one decimal from MB up.
pub fn size_label(bytes: u64) -> String {
    const STEP: f64 = 1000.0;
    let b = bytes as f64;
    if b < STEP {
        return format!("{bytes} B");
    }
    let kb = b / STEP;
    if kb.round() < STEP {
        return format!("{} KB", kb.round() as u64);
    }
    let mb = kb / STEP;
    if mb < STEP {
        return format!("{mb:.1} MB");
    }
    format!("{:.1} GB", mb / STEP)
}

#[cfg(test)]
mod tests {
    use super::*;
    use linchpin_share_workflow::header::Header;
    use linchpin_share_workflow::wire::Timestamp;

    type Test<T = ()> = std::result::Result<T, String>;

    /// A valid 200 body for `info`: a header the core accepts and a wire timestamp.
    fn info_body() -> Test<Vec<u8>> {
        let info = InfoResponse {
            header: Header::new(None, &[24]),
            expires_at: Timestamp::from_unix(0).ok_or("no time".to_string())?,
            read_once: true,
            has_password: false,
        };
        serde_json::to_vec(&info).map_err(|e| e.to_string())
    }

    fn info_body_bad_header() -> Test<Vec<u8>> {
        let info = InfoResponse {
            header: Header { v: 2, chunk: 65536, kdf: None, objects: Vec::new() },
            expires_at: Timestamp::from_unix(0).ok_or("no time".to_string())?,
            read_once: true,
            has_password: false,
        };
        serde_json::to_vec(&info).map_err(|e| e.to_string())
    }

    fn error_body() -> Test<Vec<u8>> {
        serde_json::to_vec(&ErrorBody { error: ErrorCode::NotAvailable, attempts_remaining: None }).map_err(|e| e.to_string())
    }

    #[test]
    fn link_text_joins_the_parts() {
        assert_eq!(link_text("https://share.example.com", "/s/ABC", "#1.k"), "https://share.example.com/s/ABC#1.k");
    }

    #[test]
    fn path_without_fragment_keeps_the_query() {
        assert_eq!(path_without_fragment("/s/ABC", ""), "/s/ABC");
        assert_eq!(path_without_fragment("/s/ABC", "?q=1"), "/s/ABC?q=1");
    }

    #[test]
    fn messages_never_reveal_and_fit_the_code() {
        assert_eq!(message_for(Some(ErrorCode::WrongProof), Some(3)), "Wrong password. 3 attempts left.");
        assert_eq!(message_for(Some(ErrorCode::WrongProof), Some(1)), "Wrong password. 1 attempt left.");
        assert_eq!(message_for(Some(ErrorCode::WrongProof), None), "The password is wrong.");
        assert_eq!(message_for(Some(ErrorCode::NotAvailable), None), NO_LONGER);
        assert_eq!(message_for(Some(ErrorCode::NotFound), None), NO_LONGER);
        assert_eq!(message_for(Some(ErrorCode::RateLimited), None), RATE_LIMITED);
        assert_eq!(message_for(None, None), GENERIC);
        assert_eq!(message_for(Some(ErrorCode::TooLarge), None), GENERIC);
    }

    #[test]
    fn sizes_are_1000_based() {
        assert_eq!(size_label(0), "0 B");
        assert_eq!(size_label(999), "999 B");
        assert_eq!(size_label(1000), "1 KB");
        assert_eq!(size_label(12_000), "12 KB");
        assert_eq!(size_label(999_999), "1.0 MB");
        assert_eq!(size_label(1_500_000), "1.5 MB");
        assert_eq!(size_label(100_000_000), "100.0 MB");
        assert_eq!(size_label(1_500_000_000), "1.5 GB");
    }

    #[test]
    fn decode_ok_accepts_a_valid_body() -> Test {
        let body = info_body()?;
        let decoded = decode_ok::<InfoResponse>(200, 200, &body).map_err(|f| format!("{f:?}"))?;
        assert!(decoded.read_once);
        assert!(!decoded.has_password);
        Ok(())
    }

    #[test]
    fn decode_ok_reports_the_server_code_on_another_status() -> Test {
        let body = error_body()?;
        let failure = decode_ok::<InfoResponse>(404, 200, &body).err().ok_or("no failure".to_string())?;
        assert_eq!(failure, Failure { code: Some(ErrorCode::NotAvailable), attempts_remaining: None });
        Ok(())
    }

    #[test]
    fn decode_ok_rejects_bodies_it_cannot_trust() -> Test {
        let good = info_body()?;
        assert_eq!(decode_ok::<InfoResponse>(200, 201, &good), Err(Failure::generic()));
        let bad_header = info_body_bad_header()?;
        assert_eq!(decode_ok::<InfoResponse>(200, 200, &bad_header), Err(Failure::generic()));
        assert_eq!(decode_ok::<InfoResponse>(200, 200, b"{}"), Err(Failure::generic()));
        assert_eq!(decode_ok::<InfoResponse>(200, 200, b"{\"error\":1,\"error\":1}"), Err(Failure::generic()));
        Ok(())
    }

    #[test]
    fn decode_error_demands_a_code_for_the_status() -> Test {
        let body = error_body()?;
        assert_eq!(decode_error(404, &body).ok().map(|e| e.error), Some(ErrorCode::NotAvailable));
        assert_eq!(decode_error(400, &body), Err(Failure::generic()));
        assert_eq!(decode_error(404, b"not json"), Err(Failure::generic()));
        let wrong = serde_json::to_vec(&ErrorBody { error: ErrorCode::WrongProof, attempts_remaining: Some(9) }).map_err(|e| e.to_string())?;
        let parsed = decode_error(403, &wrong).map_err(|f| format!("{f:?}"))?;
        assert_eq!(parsed.attempts_remaining, Some(9));
        let misplaced = serde_json::to_vec(&ErrorBody { error: ErrorCode::NotAvailable, attempts_remaining: Some(9) }).map_err(|e| e.to_string())?;
        assert_eq!(decode_error(404, &misplaced), Err(Failure::generic()));
        Ok(())
    }
}
