//! Windows protected-directory backend for the firm credential store (#341).
//!
//! Layout: `<ProgramData>\Linchpin\CredentialStore\<SID>`, provisioned once by an administrator with
//! `linchpin-provision-credential-store`. Every run walks the trusted chain, opens the leaf under the
//! leaf policy and requires it to match the administrator-written anchor. See
//! `linchpin/contracts/firm-apps/windows-credential-store.md`.
//!
//! Real enrolment stays off until the Windows qualification in that contract passes.

use std::io::{self, Read as _, Write as _};
use std::path::PathBuf;

use linchpin_windows_store::{DirError, DirLock, FileExpect, Policy, Sid, VerifiedDir, open_trusted_chain, random_bytes};
use zeroize::Zeroizing;

use super::anchor::parse_anchor;
use super::local_store::{ProtectedBackend, ProtectedTransaction};
use super::{StoreError, StoreProblem};

/// Directory components from the volume root, ending at the directory that holds the anchor and the leaves.
pub const COMPONENTS: [&str; 3] = ["ProgramData", "Linchpin", "CredentialStore"];

const PENDING: &str = "pending";
const USABLE: &str = "usable";
const LOCK: &str = "lock";
/// Records and the anchor are tiny; anything larger is refused rather than buffered.
const MAX_RECORD_BYTES: u64 = 4096;

/// The anchor file name for `user` inside `CredentialStore`.
pub fn anchor_name(user: &Sid) -> String {
    format!("{user}.anchor")
}

/// Maps a verification failure to a secret-free problem. Component and file names are layout names, not secrets.
fn classify(error: &DirError) -> StoreProblem {
    match error {
        DirError::NotFound { .. } => StoreProblem::NotProvisioned,
        DirError::WrongOwner { component } | DirError::UnsafeAcl { component } | DirError::Reparse { component } => {
            StoreProblem::UnsafeComponent { component: component.clone() }
        }
        DirError::UnsupportedVolume => StoreProblem::UnsupportedVolume,
        DirError::AnchorMismatch => StoreProblem::AnchorMismatch,
        DirError::Uncertain(_) => StoreProblem::UncertainSave,
        DirError::Io(error) if error.kind() == io::ErrorKind::WouldBlock => StoreProblem::Busy,
        _ => StoreProblem::Other,
    }
}

/// Reads at most `MAX_RECORD_BYTES`; a longer file is an error, never a truncated read.
fn read_bounded(file: std::fs::File) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(MAX_RECORD_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_RECORD_BYTES {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "record too large"));
    }
    Ok(bytes)
}

/// Protected backend for the one designated enrolling account.
pub struct WindowsBackend {
    user: Sid,
}

impl WindowsBackend {
    pub fn for_current_user() -> Result<Self, StoreError> {
        Ok(Self { user: Sid::current_user().map_err(|_| StoreError)? })
    }

    /// Runs the verification walk only: no lock, no record reads. Lets Setup name the precise problem
    /// before enrolment, which the opaque `StoreError` of the store trait cannot.
    pub fn diagnose() -> Result<(), StoreProblem> {
        let user = Sid::current_user().map_err(|_| StoreProblem::Other)?;
        Self { user }.open_leaf().map(drop).map_err(|error| classify(&error))
    }

    /// Reopens the usable record through the full verified walk and returns its bytes.
    ///
    /// A path string is not a handoff (see the contract), so the final reader calls this instead of opening
    /// the path a transaction returns.
    pub fn read_usable_verified(&self) -> Result<Option<Zeroizing<Vec<u8>>>, StoreError> {
        let leaf = self.open_leaf().map_err(|_| StoreError)?;
        read_record(&leaf, USABLE, &self.user).map(|bytes| bytes.map(Zeroizing::new))
    }

    /// Chain, then leaf under the leaf policy, then the anchor, which must equal the leaf's identity.
    fn open_leaf(&self) -> Result<VerifiedDir, DirError> {
        let parent = open_trusted_chain(&COMPONENTS)?;
        let leaf = parent.open_dir(&self.user.to_string(), &Policy::Leaf { user: self.user.clone() })?;
        let name = anchor_name(&self.user);
        let file =
            parent.open_file_read(&name, &FileExpect::AdminOwnedReadableBy(self.user.clone()))?.ok_or(DirError::NotFound { component: name })?;
        let recorded = parse_anchor(&read_bounded(file)?).ok_or(DirError::AnchorMismatch)?;
        let identity = leaf.identity()?;
        if recorded != (identity.volume_serial, identity.file_id) {
            return Err(DirError::AnchorMismatch);
        }
        Ok(leaf)
    }
}

/// Holds the verified leaf and the exclusive lock for the whole transaction.
pub struct WindowsTransaction {
    leaf: VerifiedDir,
    user: Sid,
    _lock: DirLock,
}

impl ProtectedBackend for WindowsBackend {
    type Transaction = WindowsTransaction;

    fn transaction<T>(&self, action: impl FnOnce(&mut WindowsTransaction) -> Result<T, StoreError>) -> Result<T, StoreError> {
        let leaf = self.open_leaf().map_err(|_| StoreError)?;
        // A held lock (WouldBlock) is an error, not a wait: the caller can retry.
        let lock = leaf.lock(LOCK, &self.user).map_err(|_| StoreError)?;
        let mut transaction = WindowsTransaction { leaf, user: self.user.clone(), _lock: lock };
        action(&mut transaction)
        // `transaction` drops here, releasing the lock after the closure's result is produced.
    }
}

impl ProtectedTransaction for WindowsTransaction {
    fn read_pending(&mut self) -> Result<Option<Vec<u8>>, StoreError> {
        read_record(&self.leaf, PENDING, &self.user)
    }

    fn read_usable(&mut self) -> Result<Option<Vec<u8>>, StoreError> {
        read_record(&self.leaf, USABLE, &self.user)
    }

    fn random(&mut self) -> Result<[u8; 32], StoreError> {
        random_bytes::<32>().map_err(|_| StoreError)
    }

    fn publish_pending(&mut self, bytes: &[u8]) -> Result<(), StoreError> {
        publish(&self.leaf, &self.user, bytes, PENDING)
    }

    fn publish_usable(&mut self, bytes: &[u8]) -> Result<(), StoreError> {
        publish(&self.leaf, &self.user, bytes, USABLE)
    }

    /// Display path only, built from the ProgramData environment variable. It is not a handoff:
    /// the consumer must reopen the record through `WindowsBackend::read_usable_verified`.
    fn usable_path(&self) -> Result<PathBuf, StoreError> {
        let mut path = PathBuf::from(std::env::var_os("ProgramData").ok_or(StoreError)?);
        path.extend(["Linchpin", "CredentialStore"]);
        path.push(self.user.to_string());
        path.push(USABLE);
        Ok(path)
    }
}

/// Reads one record through the verified leaf. A record's bytes were flushed before it was published, so only the
/// directory entry can be unsettled after an earlier uncertain publication: the leaf is flushed before the bytes are
/// returned (contract: Transaction and publication). The read-only file handle could not be flushed itself.
fn read_record(leaf: &VerifiedDir, name: &str, user: &Sid) -> Result<Option<Vec<u8>>, StoreError> {
    let Some(file) = leaf.open_file_read(name, &FileExpect::PrivateTo(user.clone())).map_err(|_| StoreError)? else {
        return Ok(None);
    };
    leaf.sync().map_err(|_| StoreError)?;
    read_bounded(file).map(Some).map_err(|_| StoreError)
}

/// Stage under a fresh random name, flush, then publish without replacement. A staging file left by an interrupted
/// run was never published, and a pending one was never sent to the authority, so it blocks nothing: each attempt
/// stages under its own name and leftovers stay private to the account until IT removes them.
fn publish(leaf: &VerifiedDir, user: &Sid, bytes: &[u8], final_name: &str) -> Result<(), StoreError> {
    let suffix = random_bytes::<8>().map_err(|_| StoreError)?;
    let staged = format!("{final_name}.{:016x}.staged", u64::from_le_bytes(suffix));
    let mut file = leaf.create_file_private(&staged, user).map_err(|_| StoreError)?;
    file.write_all(bytes).map_err(|_| StoreError)?;
    file.sync_all().map_err(|_| StoreError)?;
    // Rename through the handle that wrote the file, so the staged name is never reopened and cannot be swapped.
    // `AlreadyExists` and `Uncertain` are both failures: the pending record is kept and a retry is safe.
    leaf.publish_file(file, final_name).map_err(|_| StoreError)
}
