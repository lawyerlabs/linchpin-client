//! The invitation email to a new member. It has no link that signs a person in and no secret: the member signs in
//! with an emailed code, as on each other day.

use crate::sign_mail::{DeliveryOutcome, deliver_plain};
use linchpin_sendmail::MailTransport;

const SUBJECT: &str = "Your Linchpin account";

/// Who invites whom, and to where.
pub struct MemberInvitation {
    pub firm_name: Option<String>,
    pub hostname: String,
    pub name: String,
    pub email: String,
    pub administrator: String,
    pub administrator_email: String,
}

impl MemberInvitation {
    pub fn text(&self) -> String {
        let Self { firm_name, hostname, name, email, administrator, .. } = self;
        let firm = firm_name.as_ref().map(|firm| format!(" at {firm}")).unwrap_or_default();
        format!(
            "Hello {name},\n\n{administrator} added you to Linchpin{firm}.\n\n\
             1. Connect your computer to your firm's Tailscale network.\n\
             2. Open https://{hostname}/app/\n\
             3. Sign in with this email address: {email}. Linchpin then sends you a code.\n\n\
             Linchpin never asks for your code by email or telephone. If you did not expect this message, contact {administrator}.\n"
        )
    }

    /// Sends one message, with replies to the administrator. `false`: the mail server did not take it, or did not answer.
    pub fn send(&self, transport: &dyn MailTransport) -> bool {
        deliver_plain(transport, &self.email, &self.administrator_email, SUBJECT, &self.text(), None) == DeliveryOutcome::Accepted
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use linchpin_sendmail::{FakeSink, MailError};

    fn invitation() -> MemberInvitation {
        MemberInvitation {
            firm_name: Some("Synthetic Law".into()),
            hostname: "firm.example.ts.net".into(),
            name: "Ada".into(),
            email: "ada@example.invalid".into(),
            administrator: "Bo".into(),
            administrator_email: "bo@example.invalid".into(),
        }
    }

    #[test]
    fn the_message_says_where_and_how_to_sign_in() {
        let sink = FakeSink::new();
        assert!(invitation().send(&sink));
        let [(to, message)] = &sink.deliveries()[..] else { panic!("one message") };
        assert_eq!(to, "ada@example.invalid");
        for part in
            ["Reply-To: bo@example.invalid\r\n", "Bo added you to Linchpin at Synthetic Law.", "https://firm.example.ts.net/app/", "Tailscale"]
        {
            assert!(message.contains(part), "{part}: {message}");
        }
    }

    #[test]
    fn a_name_cannot_add_a_mail_header() {
        let sink = FakeSink::new();
        assert!(MemberInvitation { name: "Ada\r\nBcc: x@example.invalid".into(), ..invitation() }.send(&sink));
        let (_, message) = sink.deliveries().remove(0);
        let (headers, _) = message.split_once("\r\n\r\n").unwrap();
        assert!(!headers.contains("Bcc"), "{headers}");
    }

    #[test]
    fn a_message_that_the_server_refuses_or_drops_is_not_sent() {
        for failure in [MailError::Failed, MailError::Timeout] {
            assert!(!invitation().send(&FakeSink::failing(1, failure)));
        }
    }
}
