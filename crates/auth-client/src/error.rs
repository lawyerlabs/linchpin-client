use std::fmt;

pub type Result<T> = std::result::Result<T, Error>;

/// Distinct outcomes the UI must tell apart. Messages carry no secret, URL or token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// Server address is not an `https://` URL without credentials, query or fragment.
    InvalidServer,
    /// Server or private network could not be reached (DNS, connect, timeout).
    Unreachable,
    /// TLS verification failed. Never bypassed.
    Untrusted,
    /// Server rejected the sign-in or credential.
    Rejected,
    /// The signed-in person lacks permission for this operation.
    Denied,
    AccountDisabled,
    /// The named member or device does not exist.
    NotFound,
    /// The change would leave no active administrator.
    LastActiveAdmin,
    /// The change conflicts with current state; the code is the server's fixed reason
    /// (`email_in_use`, `staff_limit_reached`, `draft_link_limit_reached`).
    Conflict(&'static str),
    DeviceRevoked,
    Expired,
    /// Server answered but is temporarily unavailable.
    Unavailable,
    /// Unexpected or malformed server answer, including any redirect.
    Protocol,
    /// Local OS facility (randomness, clock) failed.
    Platform,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::InvalidServer => "Server address must start with https:// and contain no user name, query or fragment.",
            Self::Unreachable => "Server unreachable. Check the private network connection.",
            Self::Untrusted => "Server certificate could not be verified.",
            Self::Rejected => "Sign-in was rejected.",
            Self::Denied => "Access denied.",
            Self::AccountDisabled => "This account is disabled.",
            Self::NotFound => "Not found.",
            Self::LastActiveAdmin => "At least one active administrator must remain.",
            Self::Conflict(_) => "The change conflicts with the current state.",
            Self::DeviceRevoked => "This device was signed out remotely.",
            Self::Expired => "Sign-in expired. Sign in again.",
            Self::Unavailable => "Server temporarily unavailable.",
            Self::Protocol => "Unexpected server response.",
            Self::Platform => "A local system facility failed.",
        };
        f.write_str(text)
    }
}

impl std::error::Error for Error {}
