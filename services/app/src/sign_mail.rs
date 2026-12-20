//! One-shot firm invitation delivery. Signing links are transient secrets: this
//! module never returns them, stores them durably, or includes them in errors.

use std::sync::Arc;

use linchpin_sendmail::{MAX_LARGE_MESSAGE_BYTES, MailConfigError, MailDelivery, MailError, MailTransport, SIGN_MAIL_TIMEOUT};
use url::{Host, Url};
use zeroize::Zeroizing;

/// Outcome of one attempt, not a claim of recipient delivery.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeliveryOutcome {
    /// The local MTA or SMTP server accepted the message.
    Accepted,
    /// Local validation or submission failed.
    Failed,
    /// The deadline expired or the connection dropped after the message was
    /// sent; the server may already have accepted it.
    Uncertain,
}

/// Builds the configured transport with the Sign deadline and message cap.
/// The error is a fixed phrase naming the `sign.mail` setting.
pub fn transport(config: &MailDelivery) -> Result<Arc<dyn MailTransport>, String> {
    config.transport_with_limits(SIGN_MAIL_TIMEOUT, MAX_LARGE_MESSAGE_BYTES).map(Arc::from).map_err(|e| match e {
        MailConfigError::RelativeExecutable => "sign.mail.executable must be an absolute path".to_owned(),
        other => format!("sign.{}", other.reason()),
    })
}

/// Longest filled subject, in bytes, before it is refused.
pub const SUBJECT_MAX_BYTES: usize = 200;

/// Submit exactly one invitation, without retrying. `owner_name` and
/// `owner_mailbox` must come from trusted Auth, not from the request body.
/// `subject` and `message` are already filled; this function refuses a subject
/// with a control character or over 200 bytes, strips control characters from
/// the message, and always appends the signing link and fixed safety text after it.
/// The caller is responsible for authorization, recipient matching, and durable
/// attempt recording before calling; neither acceptance nor a timeout proves
/// delivery to the recipient.
pub fn send_invitation(
    transport: &dyn MailTransport,
    owner_name: &str,
    owner_mailbox: &str,
    recipient_mailbox: &str,
    signing_link: &str,
    subject: &str,
    message: &str,
) -> DeliveryOutcome {
    if recipient_mailbox.chars().any(char::is_control) || owner_mailbox.chars().any(char::is_control) {
        return DeliveryOutcome::Failed;
    }
    let Ok(to) = linchpin_sendmail::recipient(recipient_mailbox) else { return DeliveryOutcome::Failed };
    let Ok(reply_to) = linchpin_sendmail::recipient(owner_mailbox) else { return DeliveryOutcome::Failed };
    let name = owner_name.trim();
    if name.is_empty() || owner_name.len() > 128 || owner_name.chars().any(char::is_control) || !valid_link(signing_link) {
        return DeliveryOutcome::Failed;
    }
    // Refuse a subject that contains any control character or exceeds the byte limit.
    if subject.chars().any(char::is_control) || subject.len() > SUBJECT_MAX_BYTES {
        return DeliveryOutcome::Failed;
    }
    let encoded_subject = encode_subject(subject);
    // Normalise message newlines (\n → \r\n) and strip other control chars.
    let clean_message: String = {
        let mut out = String::with_capacity(message.len() + 32);
        for c in message.chars() {
            if c == '\n' {
                out.push_str("\r\n");
            } else if !c.is_control() {
                out.push(c);
            }
        }
        out
    };
    let mail_body = Zeroizing::new(format!(
        "To: {to}\r\nReply-To: {reply_to}\r\nSubject: {encoded_subject}\r\nMIME-Version: 1.0\r\n\
         Content-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: 8bit\r\n\r\n\
         {clean_message}\r\n\r\nOpen this link to review and sign:\r\n{signing_link}\r\n\r\n\
         If you were not expecting this invitation, contact the sender.\r\n"
    ));
    if mail_body.len() > MAX_LARGE_MESSAGE_BYTES {
        return DeliveryOutcome::Failed;
    }
    match transport.deliver(&to, &mail_body) {
        Ok(()) => DeliveryOutcome::Accepted,
        Err(MailError::Failed) => DeliveryOutcome::Failed,
        Err(MailError::Timeout) => DeliveryOutcome::Uncertain,
    }
}

/// ASCII subjects pass through. Others become RFC 2047 `=?utf-8?B?..?=` words
/// of at most 45 bytes each (75-char word limit), joined by header folding.
fn encode_subject(subject: &str) -> String {
    use base64::Engine as _;
    if subject.is_ascii() {
        return subject.to_owned();
    }
    let mut words: Vec<String> = Vec::new();
    let mut chunk = String::new();
    for c in subject.chars() {
        if chunk.len() + c.len_utf8() > 45 {
            words.push(std::mem::take(&mut chunk));
        }
        chunk.push(c);
    }
    words.push(chunk);
    let encoded: Vec<String> =
        words.iter().map(|w| format!("=?utf-8?B?{}?=", base64::engine::general_purpose::STANDARD.encode(w.as_bytes()))).collect();
    encoded.join("\r\n ")
}

// Links are issued by the server-side provider adapter, not a browser. Reject
// surprising schemes, credentials, controls and URL components before they can
// reach message text; the token uses the provider adapter's opaque ID alphabet.
fn valid_link(link: &str) -> bool {
    if link.is_empty() || link.len() > 900 || link.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    let Ok(url) = Url::parse(link) else { return false };
    let loopback = matches!(url.host(), Some(Host::Ipv4(ip)) if ip.is_loopback()) || matches!(url.host(), Some(Host::Ipv6(ip)) if ip.is_loopback());
    let secure = url.scheme() == "https" || (url.scheme() == "http" && loopback);
    let token = url.path().rsplit_once("/sign/").map(|(_, token)| token).unwrap_or("");
    secure
        && url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && !token.is_empty()
        && token.len() <= 128
        && token.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Closing event for an owner notice.
/// stub: PR4 owns this
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OwnerNoticeEvent {
    Declined,
    Expired,
    Cancelled,
}

fn plain_mail(transport: &dyn MailTransport, owner_name: &str, owner_mailbox: &str, to: &str, subject: &str, body: &str) -> DeliveryOutcome {
    // stub: PR4 owns this — plain text only; no attachment handling yet.
    if owner_name.is_empty()
        || owner_name.len() > 128
        || owner_name.chars().any(char::is_control)
        || subject.chars().any(char::is_control)
        || subject.len() > SUBJECT_MAX_BYTES
    {
        return DeliveryOutcome::Failed;
    }
    let Ok(recipient) = linchpin_sendmail::recipient(to) else { return DeliveryOutcome::Failed };
    let Ok(reply_to) = linchpin_sendmail::recipient(owner_mailbox) else { return DeliveryOutcome::Failed };
    let mail = Zeroizing::new(format!(
        "To: {recipient}\r\nReply-To: {reply_to}\r\nSubject: {}\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: 8bit\r\n\r\n{body}\r\n",
        encode_subject(subject)
    ));
    if mail.len() > MAX_LARGE_MESSAGE_BYTES {
        return DeliveryOutcome::Failed;
    }
    match transport.deliver(&recipient, &mail) {
        Ok(()) => DeliveryOutcome::Accepted,
        Err(MailError::Failed) => DeliveryOutcome::Failed,
        Err(MailError::Timeout) => DeliveryOutcome::Uncertain,
    }
}

/// stub: PR4 owns this — completed copy without attachment for now.
pub fn send_completed_copy(
    transport: &dyn MailTransport,
    owner_name: &str,
    owner_mailbox: &str,
    to: &str,
    title: &str,
    completed_at: &str,
) -> DeliveryOutcome {
    plain_mail(
        transport,
        owner_name,
        owner_mailbox,
        to,
        &format!("Signed copy: {title}"),
        &format!("{title} was completed on {completed_at}. Ask the owner for a signed copy."),
    )
}

/// stub: PR4 owns this
pub fn send_owner_notice(
    transport: &dyn MailTransport,
    owner_name: &str,
    owner_mailbox: &str,
    to: &str,
    title: &str,
    signer_name: &str,
    event: OwnerNoticeEvent,
) -> DeliveryOutcome {
    let what = match event {
        OwnerNoticeEvent::Declined => "declined to sign",
        OwnerNoticeEvent::Expired => "link expired before signing",
        OwnerNoticeEvent::Cancelled => "was cancelled",
    };
    plain_mail(transport, owner_name, owner_mailbox, to, &format!("Signing update: {title}"), &format!("{signer_name} {what} for “{title}”."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use linchpin_sendmail::{FakeSink, MailError};
    use std::sync::atomic::{AtomicUsize, Ordering};

    const OWNER: &str = "Synthetic Owner";
    const REPLY: &str = "owner@example.invalid";
    const TO: &str = "recipient@example.invalid";
    const LINK: &str = "https://sign.example.invalid/sign/synthetic-token";
    const SUBJECT: &str = "Invitation to sign";
    const MESSAGE: &str = "Synthetic Owner has invited you to sign a document.";

    fn mail(json: &str) -> Result<crate::config::SignConfig, String> {
        let sign: crate::config::SignConfig =
            serde_json::from_str(&format!(r#"{{"module_dir":"/m","state_dir":"/s","mail":{json}}}"#)).map_err(|_| "malformed".to_owned())?;
        transport(sign.mail.as_ref().ok_or("absent")?).map(|_| sign)
    }

    #[test]
    fn sign_mail_accepts_both_forms_and_refuses_relative_paths() {
        let dir = tempfile::tempdir().unwrap();
        let pw = dir.path().join("pw");
        std::fs::write(&pw, "synthetic\n").unwrap();
        let smtp = |path: &str| {
            format!(
                r#"{{"smtp":{{"host":"smtp.example.invalid","port":465,"tls":"implicit","username":"sign","password_file":"{path}","from":"sign@example.invalid"}}}}"#
            )
        };
        assert!(mail(r#"{"executable":"/usr/sbin/sendmail"}"#).is_ok());
        assert!(mail(&smtp(pw.to_str().unwrap())).is_ok());
        assert_eq!(mail(r#"{"executable":"sendmail"}"#).err().as_deref(), Some("sign.mail.executable must be an absolute path"));
        assert_eq!(mail(&smtp("pw")).err().as_deref(), Some("sign.mail smtp.password_file must be an absolute path"));
        // A missing password file refuses the start, without naming the path.
        let missing = mail(&smtp("/nonexistent/linchpin-pw")).err().unwrap();
        assert!(missing.contains("password_file") && !missing.contains("nonexistent"), "{missing}");
    }

    #[test]
    fn invitation_has_fixed_headers_and_safe_text() {
        let mail = FakeSink::new();
        assert_eq!(send_invitation(&mail, OWNER, REPLY, TO, LINK, SUBJECT, MESSAGE), DeliveryOutcome::Accepted);
        let deliveries = mail.deliveries();
        assert_eq!(deliveries.len(), 1);
        assert_eq!(deliveries[0].0, TO);
        let message = &deliveries[0].1;
        assert!(message.starts_with("To: recipient@example.invalid\r\nReply-To: owner@example.invalid\r\nSubject: Invitation to sign\r\n"));
        assert!(message.contains("Content-Type: text/plain; charset=utf-8\r\n"));
        assert!(message.contains(MESSAGE));
        assert!(message.contains(LINK));
        assert!(!message.contains("\r\nFrom:"));
    }

    #[test]
    fn unsafe_inputs_are_refused_before_delivery() {
        for (name, reply, to, link) in [
            ("Owner\r\nBcc: injected@example.invalid", REPLY, TO, LINK),
            ("", REPLY, TO, LINK),
            ("\nOwner", REPLY, TO, LINK),
            (OWNER, "owner@example.invalid\r\nBcc: injected@example.invalid", TO, LINK),
            (OWNER, REPLY, "recipient@example.invalid,other@example.invalid", LINK),
            (OWNER, REPLY, TO, "https://sign.example.invalid/sign/token\r\nBcc: x@example.invalid"),
            (OWNER, REPLY, TO, "http://sign.example.invalid/sign/token"),
            (OWNER, REPLY, TO, "https://user:secret@sign.example.invalid/sign/token"),
            (OWNER, REPLY, TO, "https://sign.example.invalid/sign/token?secret=value"),
            (OWNER, REPLY, TO, "https://sign.example.invalid/sign/token#fragment"),
            (OWNER, REPLY, TO, "https://sign.example.invalid/sign/token%0AInjected"),
        ] {
            let mail = FakeSink::new();
            assert_eq!(send_invitation(&mail, name, reply, to, link, SUBJECT, MESSAGE), DeliveryOutcome::Failed);
            assert!(mail.deliveries().is_empty());
        }
    }

    #[test]
    fn outcomes_do_not_leak_secrets_or_retry() {
        struct FailingMail {
            calls: AtomicUsize,
            error: MailError,
        }
        impl MailTransport for FailingMail {
            fn deliver(&self, _: &str, _: &str) -> Result<(), MailError> {
                self.calls.fetch_add(1, Ordering::Relaxed);
                Err(self.error)
            }
        }
        for (error, expected) in [(MailError::Failed, DeliveryOutcome::Failed), (MailError::Timeout, DeliveryOutcome::Uncertain)] {
            let mail = FailingMail { calls: AtomicUsize::new(0), error };
            let got = send_invitation(&mail, OWNER, REPLY, TO, LINK, SUBJECT, MESSAGE);
            assert_eq!(got, expected);
            assert!(!format!("{got:?}").contains(LINK));
            assert_eq!(mail.calls.load(Ordering::Relaxed), 1);
        }
    }

    #[test]
    fn header_injection_subject_is_refused_before_delivery() {
        let long = "x".repeat(201);
        for subject in ["Sign\r\nBcc: injected@example.invalid", "Sign\nhere", "Sign\rhere", "Sign\u{85}here", long.as_str()] {
            let mail = FakeSink::new();
            assert_eq!(send_invitation(&mail, OWNER, REPLY, TO, LINK, subject, MESSAGE), DeliveryOutcome::Failed);
            assert!(mail.deliveries().is_empty());
        }
    }

    #[test]
    fn link_and_safety_text_follow_the_message_whatever_it_says() {
        let mail = FakeSink::new();
        let message = "Line one\nLine two\r\nBcc: x@example.invalid\u{7}";
        assert_eq!(send_invitation(&mail, OWNER, REPLY, TO, LINK, SUBJECT, message), DeliveryOutcome::Accepted);
        let body = mail.deliveries()[0].1.clone();
        let body = body.split_once("\r\n\r\n").unwrap().1;
        let at = |needle: &str| body.find(needle).unwrap_or_else(|| panic!("missing {needle}"));
        assert!(body.starts_with("Line one\r\nLine two\r\nBcc: x@example.invalid\r\n\r\nOpen this link"));
        assert!(at("Line two") < at("Open this link to review and sign:"));
        assert!(at("Open this link to review and sign:") < at(LINK));
        assert!(at(LINK) < at("If you were not expecting this invitation, contact the sender."));
        assert!(!body.contains('\u{7}'));
    }

    #[test]
    fn non_ascii_subject_is_rfc2047_encoded() {
        use base64::Engine as _;
        let subject = "Signez, s'il vous pla\u{ee}t \u{2014} contrat de bail commercial \u{e0} Montr\u{e9}al";
        let mail = FakeSink::new();
        assert_eq!(send_invitation(&mail, OWNER, REPLY, TO, LINK, subject, MESSAGE), DeliveryOutcome::Accepted);
        let body = mail.deliveries()[0].1.clone();
        let head = body.split_once("\r\nMIME-Version").unwrap().0;
        let value = head.split_once("Subject: ").unwrap().1;
        assert!(value.is_ascii());
        let decoded: String = value
            .split("\r\n ")
            .map(|w| {
                let b64 = w.strip_prefix("=?utf-8?B?").and_then(|w| w.strip_suffix("?=")).unwrap();
                assert!(w.len() <= 75);
                String::from_utf8(base64::engine::general_purpose::STANDARD.decode(b64).unwrap()).unwrap()
            })
            .collect();
        assert_eq!(decoded, subject);
    }
}
