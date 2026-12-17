//! Accepted release metadata, not the currently installed or running release.
//!
//! The caller supplies a pre-existing, access-restricted local state directory.
//! The record guards cooperating writers against stale or conflicting releases;
//! it is not a monotonic counter protected against an administrator replacing or
//! deleting local files. A later install must verify the current feed separately.

use crate::release::{MAX_ENVELOPE_BYTES, ReleaseState, VerifiedRelease, VerifyError, verify_envelope};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::Path;

#[cfg(test)]
mod tests;

const RECORD: &str = "accepted-release.json";
const LOCK: &str = "accepted-release.lock";
type Verify = fn(&[u8]) -> Result<VerifiedRelease, VerifyError>;

#[derive(Debug)]
pub enum RecordError {
    Io(io::Error),
    /// The replacement succeeded but could not be confirmed durable.
    DurabilityUncertain(io::Error),
    Corrupt,
    InvalidCandidate(VerifyError),
    Withdrawn,
    Downgrade,
    Conflict,
    Busy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordOutcome {
    Recorded,
    Unchanged,
}

/// Read the last recorded envelope and verify it again with the embedded keys.
/// Corrupt data isn't treated as a first run. This function never creates files.
pub fn load_accepted(directory: &Path) -> Result<Option<VerifiedRelease>, RecordError> {
    load(directory, verify_envelope)
}

/// Record signed metadata after an explicit acceptance. This only writes local
/// metadata; it grants no authority to install and does not pull any images.
/// `directory` must be on a local filesystem that supports atomic replacement.
pub fn record_accepted(directory: &Path, envelope: &[u8]) -> Result<RecordOutcome, RecordError> {
    record(directory, envelope, verify_envelope)
}

fn load(directory: &Path, verify: Verify) -> Result<Option<VerifiedRelease>, RecordError> {
    let path = directory.join(RECORD);
    match path.symlink_metadata() {
        Ok(metadata) if metadata.is_file() => (),
        Ok(_) => return Err(RecordError::Corrupt),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(RecordError::Io(error)),
    }
    let file = File::open(path).map_err(RecordError::Io)?;
    let mut bytes = Vec::new();
    file.take((MAX_ENVELOPE_BYTES + 1) as u64).read_to_end(&mut bytes).map_err(RecordError::Io)?;
    let release = verify(&bytes).map_err(|_| RecordError::Corrupt)?;
    if release.manifest().state != ReleaseState::Published {
        return Err(RecordError::Corrupt);
    }
    Ok(Some(release))
}

/// Holds the accepted-release writer lock while a verified candidate is checked and used.
/// This is advisory coordination among cooperating processes, not protection against an
/// administrator modifying the state directory. It never changes accepted metadata.
pub struct PreparationGuard<'a> {
    directory: &'a Path,
    _lock: File,
}

impl<'a> PreparationGuard<'a> {
    pub fn acquire(directory: &'a Path) -> Result<Self, RecordError> {
        let lock = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(directory.join(LOCK)).map_err(RecordError::Io)?;
        match lock.try_lock() {
            Ok(()) => (),
            Err(std::fs::TryLockError::WouldBlock) => return Err(RecordError::Busy),
            Err(std::fs::TryLockError::Error(error)) => return Err(RecordError::Io(error)),
        }
        Ok(Self { directory, _lock: lock })
    }

    /// Reject stale or conflicting candidates, and fail closed on ambiguous stored metadata.
    pub(crate) fn check_with(&self, candidate: &VerifiedRelease, verify: Verify) -> Result<RecordOutcome, RecordError> {
        if candidate.manifest().state != ReleaseState::Published {
            return Err(RecordError::Withdrawn);
        }
        if let Some(previous) = load(self.directory, verify)? {
            use std::cmp::Ordering::{Equal, Greater, Less};
            return match candidate.manifest().revision.cmp(&previous.manifest().revision) {
                Less => Err(RecordError::Downgrade),
                Equal if candidate.manifest_hash() == previous.manifest_hash() => Ok(RecordOutcome::Unchanged),
                Equal => Err(RecordError::Conflict),
                Greater => Ok(RecordOutcome::Recorded),
            };
        }
        Ok(RecordOutcome::Recorded)
    }

    /// Accept metadata under the same writer lock; this says nothing about image preparation or cutover.
    pub(crate) fn record_with(&self, envelope: &[u8], verify: Verify) -> Result<RecordOutcome, RecordError> {
        let candidate = verify(envelope).map_err(RecordError::InvalidCandidate)?;
        let outcome = self.check_with(&candidate, verify)?;
        if outcome == RecordOutcome::Unchanged {
            sync_directory(self.directory)?;
        } else {
            let mut pending = tempfile::NamedTempFile::new_in(self.directory).map_err(RecordError::Io)?;
            pending.write_all(envelope).map_err(RecordError::Io)?;
            pending.as_file().sync_all().map_err(RecordError::Io)?;
            durable_replace(pending, self.directory)?;
        }
        Ok(outcome)
    }
}

fn record(directory: &Path, envelope: &[u8], verify: Verify) -> Result<RecordOutcome, RecordError> {
    // Reject an unsupported envelope before touching the state directory.
    let candidate = verify(envelope).map_err(RecordError::InvalidCandidate)?;
    if candidate.manifest().state != ReleaseState::Published {
        return Err(RecordError::Withdrawn);
    }
    PreparationGuard::acquire(directory)?.record_with(envelope, verify)
}

#[cfg(unix)]
fn durable_replace(pending: tempfile::NamedTempFile, directory: &Path) -> Result<(), RecordError> {
    pending.persist(directory.join(RECORD)).map_err(|error| RecordError::Io(error.error))?;
    sync_directory(directory)
}

#[cfg(unix)]
fn sync_directory(directory: &Path) -> Result<(), RecordError> {
    File::open(directory).and_then(|file| file.sync_all()).map_err(RecordError::DurabilityUncertain)
}

#[cfg(windows)]
fn sync_directory(_: &Path) -> Result<(), RecordError> {
    // The original MoveFileEx call requests write-through rather than a Unix-style directory fsync.
    Ok(())
}

#[cfg(windows)]
fn durable_replace(pending: tempfile::NamedTempFile, directory: &Path) -> Result<(), RecordError> {
    let source = pending.into_temp_path();
    atomicwrites::replace_atomic(&source, &directory.join(RECORD)).map_err(RecordError::DurabilityUncertain)
}
