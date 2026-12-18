//! Host enrolment against the existing firm authority contract.
//!
//! The concrete store and HTTPS transport are security boundaries, not supplied
//! here. Pending credentials must survive process interruption and uncertain
//! remote outcomes: the authority only accepts a retry with the same secret.

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use std::path::PathBuf;
use zeroize::Zeroizing;

pub mod anchor;
pub mod https;
pub mod local_store;
#[cfg(windows)]
pub mod windows_store;

/// A secret-free, user-visible diagnosis of a credential-store problem.
///
/// Variants match "Errors and remediation" in
/// `linchpin/contracts/firm-apps/windows-credential-store.md`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreProblem {
    /// The provisioning command has not been run.
    NotProvisioned,
    /// The store was provisioned for a different account.
    WrongAccount,
    /// A named component has an unexpected owner or unsafe permissions.
    UnsafeComponent {
        /// The component name as passed to the filesystem.
        component: String,
    },
    /// The credential directory is not on a local fixed NTFS volume.
    UnsupportedVolume,
    /// The anchor does not match the directory; the store may have been replaced.
    AnchorMismatch,
    /// A different credential already exists; enrolment is refused.
    ExistingDifferentCredential,
    /// A previous write may or may not have landed; a retry is safe.
    UncertainSave,
    /// Another writer holds the lock. Try again shortly.
    Busy,
    /// An unexpected I/O error.
    Other,
}

impl StoreProblem {
    /// A short plain-English instruction for IT or the user.
    pub fn remedy(&self) -> &'static str {
        match self {
            StoreProblem::NotProvisioned => {
                "Run the provisioning command as an administrator: \
                 linchpin-provision-credential-store --account <DOMAIN\\user or SID>"
            }
            StoreProblem::WrongAccount => {
                "The store is provisioned for a different account. \
                 Run the provisioning command for the enrolling account."
            }
            StoreProblem::UnsafeComponent { .. } => {
                "A directory component has unsafe permissions, the wrong owner, or is a link. \
                 Re-provision after removing the offending object."
            }
            StoreProblem::UnsupportedVolume => {
                "The credential store is not on a local fixed NTFS volume. \
                 Re-provision on the system drive."
            }
            StoreProblem::AnchorMismatch => {
                "The anchor does not match the store. \
                 Treat the store as untrusted; retire the credential and re-provision."
            }
            StoreProblem::ExistingDifferentCredential => {
                "A different credential is already enrolled. \
                 Enrolment is refused; the existing credential is kept."
            }
            StoreProblem::UncertainSave => {
                "A previous write may not have completed. \
                 Retry the operation; do not delete any files."
            }
            StoreProblem::Busy => "The store is locked by another writer. Try again in a moment.",
            StoreProblem::Other => "An unexpected error occurred. Check the Windows event log.",
        }
    }
}

/// The transport must enforce this limit while reading, not after buffering.
pub const MAX_RESPONSE_BYTES: usize = 4096;
/// The transport must POST exactly this path on its configured HTTPS authority.
pub const ENROL_PATH: &str = "/v1/firm/enrol";

/// A bounded response; response contents must never be included in diagnostics.
#[derive(Clone)]
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

/// Intentionally carries no potentially sensitive underlying error text.
#[derive(Clone, Copy)]
pub struct TransportError;

/// Implementations must use authenticated HTTPS, reject redirects, impose a
/// timeout and cap the response while reading at `max_response_bytes`. They
/// must not log the request, response, or underlying errors containing them.
pub trait Transport {
    fn post_enrol(&self, body: &[u8], max_response_bytes: usize) -> Result<Response, TransportError>;
}

/// Intentionally carries no potentially sensitive underlying error text.
#[derive(Clone, Copy)]
pub struct StoreError;

/// Protected, durable storage for one pending credential per deployment.
///
/// `load_or_stage` must return an existing pending credential unchanged or
/// securely generate 32 random bytes using an OS CSPRNG, then durably store it
/// *before* returning. It must fail closed if a different usable credential
/// already exists, or if the pending record is corrupt or ambiguous. Concurrent
/// callers must not create different candidates. A pending record is restricted
/// and never exposed at the usable credential path. Implementations must not
/// delete it on transport errors, rejection, or a failed promotion.
///
/// `promote` must atomically publish the complete encoded credential at a
/// restricted path, never overwrite an existing different credential, and
/// survive interruption without exposing a partial credential. It must retain
/// the pending record on failure, including an uncertain commit; a retry after
/// an already successful promotion must recognize the identical credential and
/// return its path. The store must bind both records to the deployment and
/// protect them against unauthorized access. These guarantees require concrete
/// OS-specific implementation and verification; this trait alone provides none.
pub trait CredentialStore {
    fn load_or_stage(&self, deployment: &str) -> Result<[u8; 32], StoreError>;
    fn promote(&self, deployment: &str, credential: &[u8; 32]) -> Result<PathBuf, StoreError>;
}

#[derive(Debug, PartialEq, Eq)]
pub struct Enrolled {
    pub deployment: String,
    pub credential_path: PathBuf,
}

/// Fixed, secret-free error classes. `LocalAfterRemote` requires retry with the
/// preserved pending credential, not generation of another credential.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnrolError {
    InvalidDeployment,
    Local,
    Unavailable,
    Denied,
    InvalidResponse,
    LocalAfterRemote,
}

/// Stage the credential before contacting the authority and promote it only
/// after an unambiguous 204. This function never retries automatically.
pub fn enrol(deployment: &str, store: &impl CredentialStore, transport: &impl Transport) -> Result<Enrolled, EnrolError> {
    if !valid_deployment(deployment) {
        return Err(EnrolError::InvalidDeployment);
    }
    let credential = Zeroizing::new(store.load_or_stage(deployment).map_err(|_| EnrolError::Local)?);
    let encoded = Zeroizing::new(URL_SAFE_NO_PAD.encode(credential.as_ref()));
    // Both inputs are restricted to ASCII characters that need no JSON escaping.
    let body = Zeroizing::new(format!("{{\"deployment\":\"{deployment}\",\"credential\":\"{}\"}}", encoded.as_str()));
    let response = transport.post_enrol(body.as_bytes(), MAX_RESPONSE_BYTES).map_err(|_| EnrolError::Unavailable)?;
    if response.body.len() > MAX_RESPONSE_BYTES {
        return Err(EnrolError::InvalidResponse);
    }
    match response.status {
        204 if response.body.is_empty() => {}
        204 => return Err(EnrolError::InvalidResponse),
        409 | 403 => return Err(EnrolError::Denied),
        429 | 500..=599 => return Err(EnrolError::Unavailable),
        _ => return Err(EnrolError::InvalidResponse),
    }
    let credential_path = store.promote(deployment, &credential).map_err(|_| EnrolError::LocalAfterRemote)?;
    Ok(Enrolled { deployment: deployment.to_owned(), credential_path })
}

// The authority accepts UUIDs and rejects the nil UUID. Canonical lowercase
// text avoids multiple local keys for the same authority-side UUID.
pub(crate) fn valid_deployment(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(
            |(i, b)| {
                if matches!(i, 8 | 13 | 18 | 23) { *b == b'-' } else { b.is_ascii_digit() || (b'a'..=b'f').contains(b) }
            },
        )
        && bytes.iter().any(|b| matches!(b, b'1'..=b'9' | b'a'..=b'f'))
}

/// The firm authority origin baked in at build time with LINCHPIN_ENROL_ORIGIN. `None` means this build
/// cannot enrol, and Setup must say so instead of pretending to succeed.
pub fn configured_origin() -> Option<&'static str> {
    option_env!("LINCHPIN_ENROL_ORIGIN").filter(|v| !v.is_empty())
}

/// Plain-English, secret-free description of an enrolment failure.
pub fn enrol_error_message(error: EnrolError) -> &'static str {
    match error {
        EnrolError::InvalidDeployment => "This installation's deployment record is invalid. Contact Linchpin support.",
        EnrolError::Local => "Setup could not save the firm credential in the protected store. Check the store, then try again.",
        EnrolError::Unavailable => {
            "The Linchpin licensing service could not be reached. Check the internet connection and try again; the saved credential is kept."
        }
        EnrolError::Denied => "The Linchpin licensing service refused this installation. Contact Linchpin support; do not delete the saved records.",
        EnrolError::InvalidResponse => "The Linchpin licensing service gave an unexpected answer. Try again later; the saved credential is kept.",
        EnrolError::LocalAfterRemote => {
            "The licensing service accepted this installation, but Setup could not finish saving it. Try again; the same credential will be reused."
        }
    }
}

#[cfg(test)]
#[path = "enrolment/tests.rs"]
mod tests;
