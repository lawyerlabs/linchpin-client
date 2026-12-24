//! Safe error type for the identity store and the CLI. `Display` output never
//! carries emails, names, command arguments or SQL parameter contents.

use std::fmt;

/// Everything the store and CLI can fail with.
#[derive(Debug)]
pub enum AuthError {
    /// The data directory (or database file) is missing, unsafe or unusable. The
    /// payload is a fixed reason phrase, never operator input.
    DataDirectory(&'static str),
    /// A database operation failed. Details stay in the Debug source, not in messages.
    Database(rusqlite::Error),
    /// The administrator email did not pass validation.
    InvalidEmail,
    /// The administrator display name did not pass validation.
    InvalidDisplayName,
    /// A firm or administrator already exists; nothing was written.
    AlreadyBootstrapped,
    /// Fresh initialization cannot adopt existing or ambiguous state.
    NotFresh,
    /// The platform random source failed.
    Random,
    /// A pre-auth challenge operation was rejected: unknown or exhausted
    /// transaction, expired code, wrong CSRF token or code, or membership that
    /// is not currently active. One generic outcome, so rejections do not
    /// disclose which part failed.
    ChallengeRejected,
    /// An issuance limit (per address, peer or subnet) is exhausted for now.
    RateLimited,
    /// A cryptographic primitive failed before any state changed. The payload
    /// is a fixed reason phrase, never key material.
    Crypto(&'static str),
    /// The firm requires a registered inbox-bound credential for this account
    /// but none is registered. The inbox proof was consumed; the caller must
    /// not retry the same code. No session was created.
    PasskeyRequired,
    /// The strict new-device policy blocked this emailed-code sign-in and the
    /// presented administrator recovery authorization was missing, expired,
    /// replayed or bound to another member. The inbox proof was consumed.
    RecoveryRequired,
    /// A passkey ceremony or credential was rejected: unknown, expired,
    /// replayed, removed, wrong RP/origin or belonging to a disabled member.
    /// One generic outcome, so rejections disclose nothing.
    PasskeyRejected,
    /// The acting session is not a live, active administrator with the session's
    /// CSRF token. One generic outcome for an unknown, expired, revoked,
    /// disabled or non-administrator session.
    NotAuthorized,
    /// The membership target does not exist.
    UserNotFound,
    /// The passkey does not exist or is already removed.
    PasskeyNotFound,
    /// Enabling the strict new-device policy needs a second active
    /// administrator who can recover independently.
    RecoveryNotReady,
    /// The mutation would leave the firm with no active administrator.
    LastActiveAdmin,
    /// Adding or reactivating a member would exceed the firm's active-staff limit.
    StaffLimitReached,
    /// Granting a new Draft link would exceed the caller's live-link limit.
    DraftLinkLimitReached,
    /// The normalized email already belongs to a member.
    EmailInUse,
    /// A desktop request was malformed (shape, URI or field validation).
    InvalidRequest,
    /// A proven desktop code or token belongs to a disabled member.
    AccountDisabled,
    /// A proven desktop token belongs to a revoked device.
    DeviceRevoked,
    /// A proven desktop code or token has expired.
    Expired,
    /// The device does not exist, is revoked, or is not the actor's to revoke.
    DeviceNotFound,
    /// Admission is not available: no installation identity, or a request the
    /// service cannot decide. Always fail closed.
    AdmissionUnavailable,
    /// This database already has an installation identity.
    AlreadyInstalled,
    /// The binding already has its two live service credentials.
    CredentialLimit,
    /// The service credential does not exist or is already revoked.
    CredentialNotFound,
    /// A member-link grant was refused because caller and owner are the same user.
    SelfLink,
    /// A management audience was requested by a session whose user is not an administrator.
    AdminRequired,
    /// A first-administrator link was requested after a sign-in completed, or
    /// without an active first administrator.
    BootstrapClosed,
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DataDirectory(reason) => write!(f, "data directory: {reason}"),
            Self::Database(_) => write!(f, "identity storage error"),
            Self::InvalidEmail => write!(f, "administrator email is not valid"),
            Self::InvalidDisplayName => write!(f, "administrator name is not valid"),
            Self::AlreadyBootstrapped => write!(f, "identity store already holds a firm; bootstrap refuses"),
            Self::NotFresh => write!(
                f,
                "fresh initialization refuses existing or ambiguous state; stop and inspect the data directory, then use a new empty directory or follow your recovery procedure"
            ),
            Self::Random => write!(f, "could not generate an identifier"),
            Self::ChallengeRejected => write!(f, "the challenge was rejected"),
            Self::RateLimited => write!(f, "too many attempts; try again later"),
            Self::Crypto(reason) => write!(f, "cryptographic error: {reason}"),
            Self::PasskeyRequired => write!(f, "a registered credential is required; sign in again after registering"),
            Self::RecoveryRequired => write!(f, "a valid administrator recovery authorization is required"),
            Self::PasskeyRejected => write!(f, "the passkey request was rejected"),
            Self::NotAuthorized => write!(f, "the action is not authorized"),
            Self::UserNotFound => write!(f, "the member does not exist"),
            Self::PasskeyNotFound => write!(f, "the passkey does not exist"),
            Self::RecoveryNotReady => write!(f, "another active administrator with independent recovery access is required"),
            Self::LastActiveAdmin => write!(f, "the last active administrator cannot be disabled"),
            Self::StaffLimitReached => write!(f, "the firm already has ten active staff"),
            Self::DraftLinkLimitReached => write!(f, "the caller already has 32 live Draft links"),
            Self::EmailInUse => write!(f, "the email address already belongs to a member"),
            Self::InvalidRequest => write!(f, "the request was malformed"),
            Self::AccountDisabled => write!(f, "the account is disabled"),
            Self::DeviceRevoked => write!(f, "the device was revoked"),
            Self::Expired => write!(f, "the credential has expired"),
            Self::DeviceNotFound => write!(f, "the device does not exist"),
            Self::AdmissionUnavailable => write!(f, "admission is unavailable"),
            Self::AlreadyInstalled => write!(f, "this database already has an installation identity"),
            Self::CredentialLimit => write!(f, "the binding already has two live service credentials"),
            Self::CredentialNotFound => write!(f, "the service credential does not exist"),
            Self::SelfLink => write!(f, "a member cannot be linked to themselves"),
            Self::AdminRequired => write!(f, "a firm administrator is required for this audience"),
            Self::BootstrapClosed => write!(f, "no link was made: a sign-in has already completed, or there is no active first administrator"),
        }
    }
}

impl std::error::Error for AuthError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Database(error) => Some(error),
            _ => None,
        }
    }
}

impl From<rusqlite::Error> for AuthError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error)
    }
}
