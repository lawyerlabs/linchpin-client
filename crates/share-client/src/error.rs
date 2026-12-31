//! The bridge's errors. None of them carries a token, a key, a proof or file content.

use linchpin_share_workflow::wire::ErrorCode;

#[derive(Debug)]
pub enum ClientError {
    /// The credential file could not be read, written or locked. Holds the io error kind only.
    Credentials(std::io::ErrorKind),
    /// The credential file exists but is not valid.
    CorruptCredentials,
    /// This device is not enrolled.
    NotEnrolled,
    /// This device is already enrolled. Forget it first.
    AlreadyEnrolled,
    /// The server address is not `https://`, or plain `http://` to a literal loopback address.
    InvalidServer,
    /// A value the caller gave is not valid for the wire format.
    InvalidInput,
    /// The service answered with a share-v1 error.
    Service { code: ErrorCode, attempts_remaining: Option<u32> },
    /// The service could not be reached, or the connection failed.
    Transport,
    /// The share needs a password and none was given.
    PasswordRequired,
    /// Writing to the output folder failed. Holds the io error kind only.
    Output(std::io::ErrorKind),
    /// The service answered with something share-v1 does not allow. The bridge fails closed.
    Protocol,
}

impl ClientError {
    /// The share-v1 error code, when the service sent one.
    pub fn code(&self) -> Option<ErrorCode> {
        match self {
            Self::Service { code, .. } => Some(*code),
            _ => None,
        }
    }
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Credentials(kind) => write!(f, "the credential file could not be used ({kind})"),
            Self::CorruptCredentials => f.write_str("the credential file is not valid"),
            Self::NotEnrolled => f.write_str("this device is not enrolled"),
            Self::AlreadyEnrolled => f.write_str("this device is already enrolled; forget it first"),
            Self::InvalidServer => f.write_str("the server address must be https:// (or http:// to a loopback address)"),
            Self::InvalidInput => f.write_str("a value is not valid"),
            Self::Service { code: ErrorCode::AllowanceExceeded, .. } => {
                f.write_str("This deployment has reached its Share plan publication limit for the UTC month.")
            }
            Self::Service { code, .. } => write!(f, "the service refused the request ({code:?})"),
            Self::Transport => f.write_str("the service could not be reached"),
            Self::PasswordRequired => f.write_str("this share needs a password and none was given"),
            Self::Output(kind) => write!(f, "the output folder could not be written ({kind})"),
            Self::Protocol => f.write_str("the service sent an answer share-v1 does not allow"),
        }
    }
}

impl std::error::Error for ClientError {}

impl From<linchpin_share_workflow::Error> for ClientError {
    fn from(_: linchpin_share_workflow::Error) -> Self {
        Self::InvalidInput
    }
}

pub type Result<T> = std::result::Result<T, ClientError>;
