//! Notice and login-code message composition (plan D6/D7). Transport, the
//! operator executable contract and the recipient policy live in
//! `linchpin-sendmail`; they are re-exported here so auth callers keep their paths.
//! Messages are LF-terminated, the local-MTA pipe convention, and carry no
//! `From` header: the sendmail configuration owns the sender identity.

pub use linchpin_sendmail::{FakeSink, MailError, MailTransport, SENDMAIL_TIMEOUT, SendmailTransport};

/// The transport when the operator has turned mail off. The router refuses code
/// requests first, so nothing should reach it; anything that does fails.
pub struct MailOff;

impl MailTransport for MailOff {
    fn deliver(&self, _: &str, _: &str) -> Result<(), MailError> {
        Err(MailError::Failed)
    }
}

/// RFC 2822 form of a Unix-epoch time (`chrono`), for the `Date` header and
/// the body. The epoch itself backs an unrepresentable input so no caller can
/// panic; a service clock that far out is broken anyway.
fn rfc2822(at: i64) -> String {
    chrono::DateTime::from_timestamp(at, 0).or_else(|| chrono::DateTime::from_timestamp(0, 0)).map(|d| d.to_rfc2822()).unwrap_or_default()
}

/// Composes the new-device notice message (plan D6): fixed text that names the
/// time and never authenticating content, with the validated recipient in the
/// `To` header. Lines are LF-terminated, the local-MTA pipe convention.
pub fn new_session_message(recipient: &str, at: i64) -> Result<String, MailError> {
    let recipient = linchpin_sendmail::recipient(recipient)?;
    let time = rfc2822(at);
    Ok(format!(
        "To: {recipient}\nSubject: New sign-in\nDate: {time}\nContent-Type: text/plain; charset=utf-8\n\n\
         A new sign-in to your account was recorded at {time}.\n\
         If this was not you, contact your administrator.\n"
    ))
}

/// Composes the desktop new-device notice: the time and the member-chosen
/// device label, never authenticating content. The label was validated as a
/// bounded control-free name; it is still refused if it could break a line.
pub fn new_device_message(recipient: &str, label: &str, at: i64) -> Result<String, MailError> {
    let recipient = linchpin_sendmail::recipient(recipient)?;
    if label.is_empty() || label.len() > 128 || label.chars().any(char::is_control) {
        return Err(MailError::Failed);
    }
    let time = rfc2822(at);
    Ok(format!(
        "To: {recipient}\nSubject: New device signed in\nDate: {time}\nContent-Type: text/plain; charset=utf-8\n\n\
         A new desktop device named \"{label}\" was signed in to your account at {time}.\n\
         If this was not you, contact your administrator.\n"
    ))
}

/// Composes the login-code message for the email challenge (plan D1/D7). The
/// code is guarded to bounded digits — it is generated that way, and a
/// different shape means a bug, not a message to send.
pub fn login_code_message(recipient: &str, code: &str, at: i64) -> Result<String, MailError> {
    let recipient = linchpin_sendmail::recipient(recipient)?;
    if code.is_empty() || code.len() > 16 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(MailError::Failed);
    }
    let time = rfc2822(at);
    // The 10-minute expiry restates the recorded D1 code TTL.
    Ok(format!(
        "To: {recipient}\nSubject: Your sign-in code\nDate: {time}\nContent-Type: text/plain; charset=utf-8\n\n\
         Your sign-in code is {code}. It can be used once and expires in 10 minutes.\n"
    ))
}
