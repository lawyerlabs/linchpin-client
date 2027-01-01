//! A bounded, single-attempt preparation journal, separate from release and stack state.
//!
//! Linux-only prototype for a caller-vetted, isolated local directory on a filesystem
//! supporting atomic rename and file/directory fsync. It is not a production store or
//! protection against an actor who can modify that directory. A persistent exclusive
//! marker stops all attempts after an interruption or an uncertain write. Only an explicit
//! `clear` removes it; there is no automatic recovery or resume. This is a trusted-caller
//! storage primitive, not evidence of confirmation or a pull by itself. The
//! coordinator must call `begin_for` before any pull and publish the actual checked result.

use crate::release::{IMAGE_ROLES, IMAGE_ROLES_V4, IMAGE_ROLES_V5, VerifiedRelease};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

const RECORD: &str = "preparation-outcome.json";
const LOCK: &str = "preparation-outcome.lock";
const MAX_BYTES: u64 = 4096;

/// Errors contain no paths, engine output, credentials, or raw system errors.
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Busy,
    Corrupt,
    InvalidOutcome,
    Storage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FailureClass {
    InvalidRelease,
    /// The old wire value `NotPublishedV2` stays readable so an existing journal loads.
    #[serde(alias = "NotPublishedV2")]
    NotPublished,
    EnvelopeChanged,
    PullFailed,
    ImageMismatch,
}

/// Only the verified prefix of the fixed image role order may be recorded.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Terminal {
    Prepared { verified_roles: Vec<String> },
    Failed { verified_roles: Vec<String>, class: FailureClass },
}

/// Public, non-secret identity of the verified manifest bound to an attempt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseIdentity {
    pub release_id: String,
    pub revision: u64,
    pub manifest_hash: [u8; 32],
}

impl From<&VerifiedRelease> for ReleaseIdentity {
    fn from(release: &VerifiedRelease) -> Self {
        Self { release_id: release.manifest().release_id.clone(), revision: release.manifest().revision, manifest_hash: release.manifest_hash() }
    }
}

impl ReleaseIdentity {
    fn valid(&self) -> bool {
        let mut bytes = self.release_id.bytes();
        self.release_id.len() <= 64
            && bytes.next().is_some_and(|byte| byte.is_ascii_alphanumeric())
            && bytes.all(|byte| byte.is_ascii_alphanumeric() || b"._+-".contains(&byte))
            && (1..=(1_u64 << 53) - 1).contains(&self.revision)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Empty,
    /// An active or abandoned attempt, or an unconfirmed write. Never success.
    Interrupted,
    Prepared {
        attempt: u64,
        identity: ReleaseIdentity,
        verified_roles: Vec<String>,
    },
    Failed {
        attempt: u64,
        identity: ReleaseIdentity,
        verified_roles: Vec<String>,
        class: FailureClass,
    },
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    format: u8,
    attempt: u64,
    identity: ReleaseIdentity,
    terminal: Option<Terminal>,
}

/// Ownership token for a single in-progress attempt; dropping it does not resume it.
pub struct Attempt {
    directory: PathBuf,
    id: u64,
    identity: ReleaseIdentity,
    roles: &'static [&'static str],
}

impl Attempt {
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Consumes the token even on failure. An uncertain result remains interrupted.
    pub fn finish(self, terminal: Terminal) -> Result<(), Error> {
        if !valid_terminal(&terminal, self.roles) {
            return Err(Error::InvalidOutcome);
        }
        if read_record(&self.directory)? != Some(Record { format: 2, attempt: self.id, identity: self.identity.clone(), terminal: None }) {
            return Err(Error::Corrupt);
        }
        write_record(&self.directory, &Record { format: 2, attempt: self.id, identity: self.identity, terminal: Some(terminal) })?;
        // The record is already durable. A failure to remove the marker is conservative:
        // status remains interrupted and future attempts remain blocked.
        fs::remove_file(self.directory.join(LOCK)).map_err(|_| Error::Storage)
    }
}

/// Create and durably record an in-progress attempt before the caller pulls images.
/// An existing marker, including an abandoned one, blocks all further attempts.
pub(crate) fn begin_for(directory: &Path, release: &VerifiedRelease) -> Result<Attempt, Error> {
    let identity = ReleaseIdentity::from(release);
    let lock = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(directory.join(LOCK))
        .map_err(|error| if error.kind() == io::ErrorKind::AlreadyExists { Error::Busy } else { Error::Storage })?;
    lock.sync_all().map_err(|_| Error::Storage)?;
    sync_directory(directory)?;
    let id = match read_record(directory)? {
        None => 1,
        Some(Record { attempt, terminal: Some(_), .. }) => attempt.checked_add(1).ok_or(Error::Corrupt)?,
        Some(_) => return Err(Error::Corrupt),
    };
    write_record(directory, &Record { format: 2, attempt: id, identity: identity.clone(), terminal: None })?;
    Ok(Attempt { directory: directory.to_owned(), id, identity, roles: release.image_roles() })
}

/// Forget all attempts. An image download changes no service, so a new attempt is safe. The
/// caller must know that no other attempt is active. The marker goes last.
pub(crate) fn clear(directory: &Path) -> Result<(), Error> {
    for name in [RECORD, LOCK] {
        match fs::remove_file(directory.join(name)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(Error::Storage),
            _ => sync_directory(directory)?,
        }
    }
    Ok(())
}

/// Read without creating files. The marker fences unconfirmed writes and abandoned owners.
pub fn status(directory: &Path) -> Result<Status, Error> {
    if marker_exists(directory)? {
        return Ok(Status::Interrupted);
    }
    let record = read_record(directory)?;
    if marker_exists(directory)? {
        return Ok(Status::Interrupted);
    }
    Ok(match record {
        None => Status::Empty,
        Some(Record { terminal: None, .. }) => Status::Interrupted,
        Some(Record { attempt, identity, terminal: Some(Terminal::Prepared { verified_roles }), .. }) => {
            Status::Prepared { attempt, identity, verified_roles }
        }
        Some(Record { attempt, identity, terminal: Some(Terminal::Failed { verified_roles, class }), .. }) => {
            Status::Failed { attempt, identity, verified_roles, class }
        }
    })
}

fn marker_exists(directory: &Path) -> Result<bool, Error> {
    match fs::symlink_metadata(directory.join(LOCK)) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(Error::Storage),
    }
}

fn valid_terminal(terminal: &Terminal, expected: &[&str]) -> bool {
    let (roles, prepared) = match terminal {
        Terminal::Prepared { verified_roles } => (verified_roles, true),
        Terminal::Failed { verified_roles, .. } => (verified_roles, false),
    };
    roles.len() <= expected.len()
        && (!prepared || roles.len() == expected.len())
        && roles.iter().zip(expected).all(|(actual, expected)| actual == expected)
}

// Read-back has no schema: a complete record is valid under any supported role list.
fn valid_terminal_readback(terminal: &Terminal) -> bool {
    valid_terminal(terminal, &IMAGE_ROLES) || valid_terminal(terminal, &IMAGE_ROLES_V4) || valid_terminal(terminal, &IMAGE_ROLES_V5)
}

fn read_record(directory: &Path) -> Result<Option<Record>, Error> {
    let path = directory.join(RECORD);
    match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.is_file() && metadata.len() <= MAX_BYTES => (),
        Ok(_) => return Err(Error::Corrupt),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(Error::Storage),
    }
    let mut bytes = Vec::new();
    File::open(path).map_err(|_| Error::Storage)?.take(MAX_BYTES + 1).read_to_end(&mut bytes).map_err(|_| Error::Storage)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(Error::Corrupt);
    }
    let record: Record = serde_json::from_slice(&bytes).map_err(|_| Error::Corrupt)?;
    if record.format != 2
        || record.attempt == 0
        || !record.identity.valid()
        || record.terminal.as_ref().is_some_and(|terminal| !valid_terminal_readback(terminal))
    {
        return Err(Error::Corrupt);
    }
    Ok(Some(record))
}

fn write_record(directory: &Path, record: &Record) -> Result<(), Error> {
    write_record_with_sync(directory, record, sync_directory)
}

fn write_record_with_sync(directory: &Path, record: &Record, sync: impl FnOnce(&Path) -> Result<(), Error>) -> Result<(), Error> {
    let bytes = serde_json::to_vec(record).map_err(|_| Error::Storage)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(Error::InvalidOutcome);
    }
    let mut pending = tempfile::NamedTempFile::new_in(directory).map_err(|_| Error::Storage)?;
    pending.write_all(&bytes).map_err(|_| Error::Storage)?;
    pending.as_file().sync_all().map_err(|_| Error::Storage)?;
    pending.persist(directory.join(RECORD)).map_err(|_| Error::Storage)?;
    sync(directory)
}

fn sync_directory(directory: &Path) -> Result<(), Error> {
    File::open(directory).and_then(|file| file.sync_all()).map_err(|_| Error::Storage)
}

#[cfg(test)]
mod tests;
