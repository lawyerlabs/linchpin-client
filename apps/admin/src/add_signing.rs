//! Explicit offline operations shared by the Add signing fixture entry points.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AddSigning {
    #[default]
    Contents,
    MissingPrerequisite,
    Review,
    InvitationFailed,
    InvitationCaptured,
}

impl AddSigning {
    pub const REVIEW_DETAILS: [&str; 4] = [
        "Signing adapter fixture: adapter.example.test, version 1.",
        "Signing provider fixture: provider.example.test, version 1.",
        "The fixture simulates permission to check the connection and capture a test invitation.",
        "Run synthetic checks updates this walkthrough only. No document or invitation leaves this window.",
    ];

    pub fn status(self) -> &'static str {
        match self {
            Self::Contents => "Add signing with a signing adapter and a separate signing provider service.",
            Self::MissingPrerequisite => "The signing adapter connection is missing. An operator configures it outside Admin.",
            Self::Review => "Review the proposed synthetic checks.",
            Self::InvitationFailed => "Synthetic connection verified. The test invitation check failed.",
            Self::InvitationCaptured => "Synthetic connection verified. The stub captured the test invitation.",
        }
    }

    pub fn next_action(self) -> Option<&'static str> {
        match self {
            Self::Contents => Some("Check prerequisites"),
            Self::MissingPrerequisite => Some("Use synthetic connection"),
            Self::Review => Some("Run synthetic checks"),
            Self::InvitationFailed => Some("Retry invitation check"),
            Self::InvitationCaptured => None,
        }
    }

    pub fn advance(&mut self) {
        *self = match *self {
            Self::Contents => Self::MissingPrerequisite,
            Self::MissingPrerequisite => Self::Review,
            Self::Review => Self::InvitationFailed,
            Self::InvitationFailed | Self::InvitationCaptured => Self::InvitationCaptured,
        };
    }
}
