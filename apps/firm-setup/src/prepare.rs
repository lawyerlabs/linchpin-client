//! Explicitly confirmed, image-only preparation. No container operations are available here.
//!
//! An engine must return the canonical repository-qualified digest it actually obtained,
//! not merely echo its input. Multi-platform resolution and registry authentication are
//! deliberately outside this core; an adapter must establish that exact identity.

use crate::release::{VerifiedRelease, VerifyError};

pub mod docker;
pub mod feed;
pub mod mail_init;
#[cfg(target_os = "linux")]
pub mod operation;
#[cfg(target_os = "linux")]
pub mod outcome;
pub mod recipient;
#[cfg(any(windows, test))]
pub(crate) mod recipient_policy;
#[cfg(any(windows, test))]
pub mod resume;
#[cfg(any(windows, test))]
pub(crate) mod serve_policy;
#[cfg(any(windows, test))]
pub mod staff_journal;
#[cfg(windows)]
pub mod staff_pilot;
pub mod tailscale;
pub mod tailscale_auth;
#[cfg(windows)]
pub mod tailscale_device;
pub mod wslc;

/// Narrow image interface. Implementations must not start or change containers.
/// Errors are deliberately opaque so credentials or engine output cannot escape.
pub trait ImageEngine {
    fn pull(&mut self, reference: &str) -> Result<String, PullError>;
}

#[derive(Debug, PartialEq, Eq)]
pub struct PullError;

/// Why a Windows device or staff-stack preparation stopped.
///
/// `Operation` covers engine, process, filesystem and network failures, which a
/// retry may resolve. `SavedState` means a previously saved record cannot be
/// trusted (incomplete, conflicting or malformed); only operator recovery can
/// continue. `PullError` alone cannot separate the two, so the boundary is typed
/// here rather than reclassifying every engine failure as corruption.
#[derive(Debug, PartialEq, Eq)]
pub enum PilotError {
    Operation,
    SavedState,
    /// A durable preparation artifact was left half-written and cannot be
    /// verified, so it is preserved and the run stops. Carries the artifact the
    /// operator must resolve; unlike `SavedState` it is a named file, not merely
    /// a journal mismatch.
    #[cfg(any(windows, test))]
    Conflict(resume::Artifact),
    /// Real owner mail could not be prepared (owner, SMTP setting or password
    /// file); the run stops before the administrator account exists. The inner
    /// value names the fixed reason and never quotes the input.
    #[cfg(any(windows, test))]
    OwnerMail(mail_init::MailInitError),
    /// The device reached a valid identity but reported a health problem (for
    /// example a TLS certificate that cannot be renewed) that did not clear
    /// within the retry bound. The health strings are never quoted.
    #[cfg(any(windows, test))]
    DeviceHealth,
    /// The firm recipient public URL could not be prepared (absent in a
    /// production build, or not a plain https host, or a reserved/staff host).
    /// The inner value names the fixed reason and never quotes the input.
    #[cfg(any(windows, test))]
    Recipient(recipient::RecipientError),
}

impl From<PullError> for PilotError {
    fn from(_: PullError) -> Self {
        PilotError::Operation
    }
}

/// A full lowercase-hex container ID (64 characters), validated one way by the
/// staff journal and the Windows staff pilot.
#[cfg(any(windows, test))]
pub(crate) fn full_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    InvalidRelease(VerifyError),
    NotPublished,
    EnvelopeChanged,
    PullFailed,
    ImageMismatch,
}

/// Verified images completed before a failure; the failed pull may also have changed the image cache.
#[derive(Debug, PartialEq, Eq)]
pub struct PrepareFailure {
    pub reason: Failure,
    pub verified_roles: Vec<String>,
    pub failed_role: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Prepared {
    pub verified_roles: Vec<String>,
}

/// A verified candidate to display before asking the operator to confirm.
/// This is not confirmation and cannot itself perform a pull.
pub struct Candidate {
    envelope: Vec<u8>,
    release: VerifiedRelease,
}

impl Candidate {
    pub fn release(&self) -> &VerifiedRelease {
        &self.release
    }
}

pub(crate) type Verify = fn(&[u8]) -> Result<VerifiedRelease, VerifyError>;

fn inspect_with(envelope: &[u8], verify: Verify) -> Result<Candidate, Failure> {
    let release = verify(envelope).map_err(Failure::InvalidRelease)?;
    if !release.is_published() {
        return Err(Failure::NotPublished);
    }
    Ok(Candidate { envelope: envelope.to_vec(), release })
}

#[cfg(test)]
fn prepare_with(candidate: Candidate, current: &[u8], engine: &mut impl ImageEngine, verify: Verify) -> Result<Prepared, PrepareFailure> {
    let fail = |reason| PrepareFailure { reason, verified_roles: Vec::new(), failed_role: None };
    if current != candidate.envelope {
        return Err(fail(Failure::EnvelopeChanged));
    }
    // Reverify immediately after confirmation, before any engine access.
    let release = verify(current).map_err(|error| fail(Failure::InvalidRelease(error)))?;
    if !release.is_published() {
        return Err(fail(Failure::NotPublished));
    }
    pull_verified(&release, engine)
}

fn pull_verified(release: &VerifiedRelease, engine: &mut impl ImageEngine) -> Result<Prepared, PrepareFailure> {
    let mut verified_roles = Vec::new();
    for image in &release.manifest().images {
        let reason = match engine.pull(&image.reference) {
            Err(PullError) => Some(Failure::PullFailed),
            Ok(actual) if actual != image.reference => Some(Failure::ImageMismatch),
            Ok(_) => None,
        };
        if let Some(reason) = reason {
            return Err(PrepareFailure { reason, verified_roles, failed_role: Some(image.role.clone()) });
        }
        verified_roles.push(image.role.clone());
    }
    Ok(Prepared { verified_roles })
}

#[cfg(test)]
mod tests;
