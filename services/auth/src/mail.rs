//! Notice and login-code message composition (plan D6/D7). Transport, the
//! operator executable contract and the recipient policy live in
//! `linchpin-sendmail`; they are re-exported here so auth callers keep their paths.
//! Messages are LF-terminated, the local-MTA pipe convention, and carry no
//! `From` header: the sendmail configuration owns the sender identity.

pub use linchpin_sendmail::{
    FakeSink, FirmMail, MailChange, MailConfigError, MailDelivery, MailError, MailSetting, MailSource, MailTransport, SENDMAIL_TIMEOUT,
    SendmailTransport, SmtpConfig, SmtpTls,
};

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

/// Composes the test of a new mail server. The administrator who gets the code
/// proves that the server delivers.
pub fn mail_code_message(recipient: &str, code: &str, at: i64) -> Result<String, MailError> {
    let recipient = linchpin_sendmail::recipient(recipient)?;
    let time = rfc2822(at);
    Ok(format!(
        "To: {recipient}\nSubject: Test of the new email server\nDate: {time}\nContent-Type: text/plain; charset=utf-8\n\n\
         Your code is {code}. Enter it in Linchpin to use this email server for the firm.\n\
         It can be used once and expires in 10 minutes.\n\
         If you did not start this change, do not give the code to anyone.\n"
    ))
}

/// Composes the notice of a changed mail server. `host` passed the check of the
/// setting, so it is a DNS name or an IP address.
pub fn mail_change_message(recipient: &str, host: &str, at: i64) -> Result<String, MailError> {
    let recipient = linchpin_sendmail::recipient(recipient)?;
    let time = rfc2822(at);
    Ok(format!(
        "To: {recipient}\nSubject: The email server of the firm changes\nDate: {time}\nContent-Type: text/plain; charset=utf-8\n\n\
         At {time}, an administrator started a change of the Linchpin email server to {host}.\n\
         After the change, that server sends the sign-in codes of all staff.\n\
         If you did not expect this, contact the other administrators and the server operator immediately.\n"
    ))
}
