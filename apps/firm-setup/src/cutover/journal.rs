//! Scratch-only Linux journal for a future trusted cutover driver.
//!
//! The caller supplies an isolated, vetted, writable local directory (status also creates the lease file) with atomic same-directory
//! rename, file fsync and an advisory lease lock. Directory fsync is Unix-only; on Windows
//! the record is replaced write-through instead. This is not adversarial-directory protection,
//! crash qualification, evidence verification, or a production cutover operation.
//! The caller must investigate every uncertain result and must never replay an intent.

use super::{Inputs, Intent};
use crate::locked::Locked;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

const RECORD: &str = "cutover-journal.json";
const LOCK: &str = "cutover-journal.lock";
const LEASE: &str = "cutover-journal.lease";
const MAX_BYTES: u64 = 4096;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    InvalidIntent,
    /// This journal is already bound to another target or a later approval.
    ApprovalConflict,
    Busy,
    Interrupted,
    Corrupt,
    /// Persistence or marker release was not confirmed; investigate before proceeding.
    Uncertain,
}

/// These are assertions by the caller, not independently verified by the journal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Terminal {
    Succeeded,
    VerifiedRollback,
    RollbackReady,
    ManualRecovery,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Empty,
    Interrupted,
    Terminal { binding: Binding, intent: Intent, outcome: Terminal },
}

/// A trusted operator surface assigns a strictly increasing approval generation
/// per fixture installation. The caller must not reset or relocate the journal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub target: String,
    pub generation: u64,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    format: u8,
    binding: Binding,
    candidate: String,
    previous: String,
    backup: String,
    #[serde(deserialize_with = "deserialize_outcome")]
    outcome: Option<Terminal>,
}

fn deserialize_outcome<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<Terminal>, D::Error> {
    Option::<Terminal>::deserialize(deserializer)
}

impl Record {
    fn new(binding: &Binding, intent: &Intent, outcome: Option<Terminal>) -> Self {
        Self {
            format: 2,
            binding: binding.clone(),
            candidate: intent.inputs.approved_prepared_release.clone(),
            previous: intent.inputs.previous_verified_identity.clone(),
            backup: intent.verified_backup.clone(),
            outcome,
        }
    }
    fn intent(&self) -> Intent {
        Intent {
            inputs: Inputs { approved_prepared_release: self.candidate.clone(), previous_verified_identity: self.previous.clone() },
            verified_backup: self.backup.clone(),
        }
    }
    fn valid(&self) -> bool {
        self.format == 2
            && self.binding.generation > 0
            && valid_id(&self.binding.target)
            && valid_id(&self.candidate)
            && valid_id(&self.previous)
            && valid_id(&self.backup)
    }
}

// Restricted opaque identifiers, not paths, free text, credentials or payloads.
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
}

/// Exclusive token returned only after the complete intent has been synced.
pub struct Attempt {
    directory: PathBuf,
    binding: Binding,
    intent: Intent,
    _lease: Locked,
}

impl Attempt {
    /// Consumes the token even on error; an uncertain result requires investigation.
    pub fn finish(self, outcome: Terminal) -> Result<(), Error> {
        self.finish_with_sync(outcome, sync_directory)
    }

    fn finish_with_sync(self, outcome: Terminal, sync: impl FnOnce(&Path) -> Result<(), Error>) -> Result<(), Error> {
        if read_record(&self.directory)? != Some(Record::new(&self.binding, &self.intent, None)) {
            return Err(Error::Corrupt);
        }
        write_record_with_sync(&self.directory, &Record::new(&self.binding, &self.intent, Some(outcome)), sync)?;
        // The terminal record is durable before the marker disappears. Syncing the
        // removal keeps a completed attempt Terminal across a crash; if that sync
        // fails, observation fails closed as Interrupted. The lease is still held.
        fs::remove_file(self.directory.join(LOCK)).map_err(|_| Error::Uncertain)?;
        sync_directory(&self.directory)
    }
}

/// The caller must not mutate the installation unless this returns an ownership token.
/// A left-behind marker or pending record requires explicit investigation, never replay.
pub fn begin_bound(directory: &Path, binding: Binding, intent: Intent) -> Result<Attempt, Error> {
    let record = Record::new(&binding, &intent, None);
    if !record.valid() {
        return Err(Error::InvalidIntent);
    }
    let lease = acquire_lease(directory, false)?;
    if marker_exists(directory)? {
        return Err(Error::Busy);
    }
    match read_record(directory)? {
        None => (),
        Some(Record { binding: previous, outcome: Some(Terminal::Succeeded | Terminal::VerifiedRollback), .. }) => {
            if binding.target != previous.target || binding.generation <= previous.generation {
                return Err(Error::ApprovalConflict);
            }
        }
        Some(_) => return Err(Error::Interrupted),
    }
    let marker = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(directory.join(LOCK))
        .map_err(|e| if e.kind() == io::ErrorKind::AlreadyExists { Error::Busy } else { Error::Uncertain })?;
    marker.sync_all().map_err(|_| Error::Uncertain)?;
    sync_directory(directory)?;
    write_record_with_sync(directory, &record, sync_directory)?;
    Ok(Attempt { directory: directory.to_owned(), binding, intent, _lease: lease })
}

/// Read-only observation serialized against cooperating writers. Busy, fenced,
/// or pending state is never reported as a successful cutover.
pub fn status(directory: &Path) -> Result<Status, Error> {
    let _lease = match acquire_lease(directory, true) {
        Ok(lease) => lease,
        Err(Error::Busy) => return Ok(Status::Interrupted),
        Err(error) => return Err(error),
    };
    if marker_exists(directory)? {
        return Ok(Status::Interrupted);
    }
    Ok(match read_record(directory)? {
        None => Status::Empty,
        Some(Record { outcome: None, .. }) => Status::Interrupted,
        Some(record) => Status::Terminal { intent: record.intent(), binding: record.binding, outcome: record.outcome.ok_or(Error::Corrupt)? },
    })
}

/// Confirm the previous release started after its data and configuration were committed.
#[cfg(target_os = "linux")]
pub(crate) fn verify_rollback(directory: &Path) -> Result<(), Error> {
    let _lease = acquire_lease(directory, false)?;
    let mut record = read_record(directory)?.ok_or(Error::Corrupt)?;
    if marker_exists(directory)? || record.outcome != Some(Terminal::RollbackReady) {
        return Err(Error::Interrupted);
    }
    record.outcome = Some(Terminal::VerifiedRollback);
    write_record_with_sync(directory, &record, sync_directory)
}

/// Forget all attempts. The caller must first restore and check the installation, so that no
/// attempt is left to investigate. The marker goes last: until then, status is Interrupted.
#[cfg(target_os = "linux")]
pub(crate) fn clear(directory: &Path) -> Result<(), Error> {
    let _lease = acquire_lease(directory, false)?;
    for name in [RECORD, LOCK] {
        match fs::remove_file(directory.join(name)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(Error::Uncertain),
            _ => sync_directory(directory)?,
        }
    }
    Ok(())
}

/// A dedicated lease file fences cooperating writers and readers. The directory
/// handle itself cannot be opened or locked on Windows, and a lease file behaves
/// identically on both platforms.
fn acquire_lease(directory: &Path, shared: bool) -> Result<Locked, Error> {
    let lease = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(directory.join(LEASE)).map_err(|_| Error::Uncertain)?;
    match if shared { Locked::shared(lease) } else { Locked::exclusive(lease) } {
        Ok(lease) => Ok(lease),
        Err(fs::TryLockError::WouldBlock) => Err(Error::Busy),
        Err(fs::TryLockError::Error(_)) => Err(Error::Uncertain),
    }
}

fn marker_exists(directory: &Path) -> Result<bool, Error> {
    match fs::symlink_metadata(directory.join(LOCK)) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(Error::Uncertain),
    }
}

fn read_record(directory: &Path) -> Result<Option<Record>, Error> {
    let path = directory.join(RECORD);
    match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.is_file() && metadata.len() <= MAX_BYTES => (),
        Ok(_) => return Err(Error::Corrupt),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(Error::Uncertain),
    }
    let mut bytes = Vec::new();
    File::open(path).map_err(|_| Error::Uncertain)?.take(MAX_BYTES + 1).read_to_end(&mut bytes).map_err(|_| Error::Uncertain)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(Error::Corrupt);
    }
    let record: Record = serde_json::from_slice(&bytes).map_err(|_| Error::Corrupt)?;
    if !record.valid() {
        return Err(Error::Corrupt);
    }
    Ok(Some(record))
}

fn write_record_with_sync(directory: &Path, record: &Record, sync: impl FnOnce(&Path) -> Result<(), Error>) -> Result<(), Error> {
    let bytes = serde_json::to_vec(record).map_err(|_| Error::Uncertain)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(Error::InvalidIntent);
    }
    let mut pending = tempfile::NamedTempFile::new_in(directory).map_err(|_| Error::Uncertain)?;
    pending.write_all(&bytes).map_err(|_| Error::Uncertain)?;
    pending.as_file().sync_all().map_err(|_| Error::Uncertain)?;
    durable_replace(pending, directory)?;
    sync(directory)
}

#[cfg(unix)]
fn durable_replace(pending: tempfile::NamedTempFile, directory: &Path) -> Result<(), Error> {
    pending.persist(directory.join(RECORD)).map_err(|_| Error::Uncertain)?;
    Ok(())
}

#[cfg(windows)]
fn durable_replace(pending: tempfile::NamedTempFile, directory: &Path) -> Result<(), Error> {
    // Write-through replacement, so the rename is durable without a directory fsync.
    let source = pending.into_temp_path();
    atomicwrites::replace_atomic(&source, &directory.join(RECORD)).map_err(|_| Error::Uncertain)
}

#[cfg(unix)]
fn sync_directory(directory: &Path) -> Result<(), Error> {
    File::open(directory).and_then(|file| file.sync_all()).map_err(|_| Error::Uncertain)
}

#[cfg(windows)]
fn sync_directory(_: &Path) -> Result<(), Error> {
    // Windows cannot fsync a directory; the write-through replace above is the barrier.
    Ok(())
}

#[cfg(test)]
mod tests;
