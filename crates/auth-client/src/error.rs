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
    /// The browser returned a callback that does not belong to this flow.
    InvalidCallback,
    TimedOut,
    Cancelled,
    /// OS-protected storage is absent, locked, not persistent or failed. Never a plaintext fallback.
    StorageUnavailable(&'static str),
    NotSignedIn,
    CleanupIncomplete,
    /// Unexpected or malformed server answer, including any redirect.
    Protocol,
    /// The system browser could not be started.
    Browser,
    /// This platform is not qualified for native sign-in.
    Unsupported,
    /// Local OS facility (randomness, loopback socket, lock file) failed.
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
            Self::InvalidCallback => "The browser returned an invalid sign-in response.",
            Self::TimedOut => "Sign-in timed out.",
            Self::Cancelled => "Sign-in cancelled.",
            Self::StorageUnavailable(why) => return write!(f, "Protected credential storage unavailable: {why}."),
            Self::NotSignedIn => "Not signed in.",
            Self::CleanupIncomplete => "Sign-in did not finish. A server device may remain; ask an administrator to revoke it.",
            Self::Protocol => "Unexpected server response.",
            Self::Browser => "The system browser could not be opened.",
            Self::Unsupported => "Sign-in is not supported on this platform. Linux only.",
            Self::Platform => "A local system facility failed.",
        };
        f.write_str(text)
    }
}

impl std::error::Error for Error {}
