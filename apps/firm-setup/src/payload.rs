//! Staging of the signed schema-3 release payloads (`setup`, `docs-msi`,
//! `credential-store-provisioner`) into a caller-vetted local directory.
//!
//! The staged file name is derived only from the signed role, never from the
//! caller or the manifest, so no input can traverse out of the staging
//! directory. The staging directory is opened once as a capability handle —
//! through its parent when the final component is named — with reparse points
//! refused and, on unix, its device/inode identity confirmed via the opened
//! handle, so renaming or relinking the directory's path mid-stage cannot
//! redirect a verified payload. Every
//! create, write, verify and link happens relative to that handle. The bytes
//! are streamed into a fresh `create_new` temp file while
//! hashed, checked against the signed SHA-256 in constant time, fsynced, then
//! hard-linked into place without replacing an existing file.
//!
//! Trust boundary: the caller must own `staging_dir` with protected ancestry
//! (no other account can write or rename it). Inside the opened handle we assume
//! exclusive write access; the final link is by name in that handle, so a writer
//! that could also replace the temp name inside the directory is out of
//! contract. The installer must still re-check the staged file before it runs it.

use crate::release::{Payload, VerifiedRelease};
use cap_std::fs::{Dir, OpenOptions};
use sha2::{Digest as _, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Hard cap on a single staged payload. No payload is expected near this; it
/// bounds disk use from a corrupt or hostile source. Larger input is refused.
pub const MAX_PAYLOAD_BYTES: u64 = 1 << 30;

/// The fixed on-disk name for each signed payload role.
const PAYLOAD_FILES: [(&str, &str); 3] =
    [("setup", "setup.exe"), ("docs-msi", "docs.msi"), ("credential-store-provisioner", "credential-store-provisioner.exe")];

/// Errors carry no paths, digests or raw system errors.
#[derive(Debug, PartialEq, Eq)]
pub enum StageError {
    /// `role` is not one of the signed payload roles in this release.
    UnknownRole,
    /// The staging directory does not exist or is not a real directory (a symlink is refused).
    StagingDirectory,
    /// The source exceeded [`MAX_PAYLOAD_BYTES`].
    TooLarge,
    /// The streamed bytes did not match the signed digest.
    DigestMismatch,
    /// A file with the final name already exists; it is never replaced.
    AlreadyExists,
    /// The source could not be read or the staged file could not be written.
    Storage,
}

/// Stream `source` into `staging_dir` as the fixed file for `role`, verifying it
/// against the signed digest in `release`. On any failure the temp file is
/// removed and no file appears at the final name.
pub fn stage(release: &VerifiedRelease, role: &str, source: impl Read, staging_dir: &Path) -> Result<PathBuf, StageError> {
    stage_with_cap(release, role, source, staging_dir, MAX_PAYLOAD_BYTES)
}

fn stage_with_cap(release: &VerifiedRelease, role: &str, source: impl Read, staging_dir: &Path, cap: u64) -> Result<PathBuf, StageError> {
    let (payload, file_name) = payload_and_name(release, role).ok_or(StageError::UnknownRole)?;
    let expected = decode_hex_32(&payload.sha256).ok_or(StageError::Storage)?;
    let dir = open_staging_dir(staging_dir)?;
    let temp_name = temp_name()?;
    let outcome = write_and_link(&dir, &temp_name, file_name, &expected, source, cap);
    // Drop the temp link whether the final name was linked or we stopped early.
    // shortcut: the returned path is only valid while the directory at staging_dir
    // has not been replaced; callers must not execute staged files without
    // independent re-verification by opening through the staged dir handle.
    // upgrade: return the Dir handle so callers can open by handle.
    let cleanup = dir.remove_file(&temp_name);
    outcome?;
    if cleanup.is_err() {
        // The verified final link already exists; a leftover temp name is inert
        // garbage inside the exclusively-owned staging directory, not a failed
        // staging. Reporting failure here would leave the good artifact on disk
        // while a retry hits `AlreadyExists`.
        log::warn!("payload staging left its temporary file in the staging directory");
    }
    Ok(staging_dir.join(file_name))
}

/// Open `staging_dir` as a capability handle: verify it is a real directory
/// (never a symlink), resolve a named final component through a handle on its
/// parent, and confirm through the opened handle that it is the directory the
/// pre-check saw.
fn open_staging_dir(staging_dir: &Path) -> Result<Dir, StageError> {
    // symlink_metadata does not follow the final component: reject a symlink at
    // the staging path itself even if it points to a directory, and record the
    // identity of the directory we expect to open.
    let pre = std::fs::symlink_metadata(staging_dir).map_err(|_| StageError::StagingDirectory)?;
    if !pre.is_dir() {
        return Err(StageError::StagingDirectory);
    }
    // A junction or directory symlink passes `is_dir()` on Windows (unlike a
    // unix symlink), so refuse any reparse point outright: its open would be
    // redirected to the target instead of the directory we checked.
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
        if pre.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(StageError::StagingDirectory);
        }
    }
    let dir = match staging_dir.file_name() {
        // Open a named final component through a handle on its parent, so the
        // last path step is resolved by cap-std's contained open (which refuses
        // targets outside the parent) instead of ambient path resolution, and
        // every later operation is relative to the opened handle. A relative
        // single-component path has an empty parent; "." names the same
        // directory.
        Some(name) => {
            let parent = staging_dir.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
            let parent_dir = Dir::open_ambient_dir(parent, cap_std::ambient_authority()).map_err(|_| StageError::StagingDirectory)?;
            parent_dir.open_dir(name).map_err(|_| StageError::StagingDirectory)?
        }
        // Paths without a final name (".", "/", "..") have no swappable final
        // component, so opening the path itself is equivalent.
        None => Dir::open_ambient_dir(staging_dir, cap_std::ambient_authority()).map_err(|_| StageError::StagingDirectory)?,
    };
    // Confirm through the opened handle itself (never the path again) that we
    // hold the directory the pre-check saw: an occupant swap or relink between
    // the two steps lands on a different filesystem identity and is refused.
    // Ancestry above the parent stays the caller's contract (see module docs).
    // shortcut: on Windows the identity compare is unavailable on the pinned
    // stable toolchain (cap-std gates its handle-based volume/file-index
    // accessors behind a nightly cfg), so Windows relies on the reparse-point
    // refusal above plus cap-std's contained open; a plain-directory swap
    // inside the parent between pre-check and open is not caught there.
    // upgrade: compare BY_HANDLE_FILE_INFORMATION via winsafe if that window
    // ever matters.
    #[cfg(unix)]
    {
        use cap_std::fs::MetadataExt as _;
        use std::os::unix::fs::MetadataExt as _;
        let post = dir.dir_metadata().map_err(|_| StageError::StagingDirectory)?;
        if (post.dev(), post.ino()) != (pre.dev(), pre.ino()) {
            return Err(StageError::StagingDirectory);
        }
    }
    Ok(dir)
}

/// Create the temp file (create-new), stream and hash `source` into it, then
/// hard-link it to `file_name` without replacing an existing file. The caller
/// removes the temp link afterwards.
fn write_and_link(dir: &Dir, temp_name: &str, file_name: &str, expected: &[u8; 32], source: impl Read, cap: u64) -> Result<(), StageError> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    let mut pending = dir.open_with(temp_name, &options).map_err(|_| StageError::Storage)?;
    let actual = hash_capped(source, &mut pending, cap)?;
    if !digest_eq(&actual, expected) {
        return Err(StageError::DigestMismatch);
    }
    pending.sync_all().map_err(|_| StageError::Storage)?;
    dir.hard_link(temp_name, dir, file_name).map_err(|error| match error.kind() {
        std::io::ErrorKind::AlreadyExists => StageError::AlreadyExists,
        _ => StageError::Storage,
    })
}

/// A fresh, unpredictable single-component name for the in-progress file, so a
/// hostile writer cannot pre-create or guess the temp name.
fn temp_name() -> Result<String, StageError> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| StageError::Storage)?;
    let mut name = String::from(".stage-");
    for byte in bytes {
        name.push_str(&format!("{byte:02x}"));
    }
    name.push_str(".tmp");
    Ok(name)
}

/// Find the signed payload for `role` and its fixed file name. A role the signed
/// allowlist does not carry is not stageable.
fn payload_and_name<'a>(release: &'a VerifiedRelease, role: &str) -> Option<(&'a Payload, &'static str)> {
    let (_, file_name) = PAYLOAD_FILES.iter().find(|(known, _)| *known == role)?;
    let payload = release.manifest().payloads.iter().find(|payload| payload.role == role)?;
    Some((payload, file_name))
}

/// Read `source` to end, hashing and writing each chunk, refusing input past
/// `cap` before it is written.
fn hash_capped(source: impl Read, sink: &mut impl Write, cap: u64) -> Result<[u8; 32], StageError> {
    let mut source = source;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut total: u64 = 0;
    loop {
        let read = source.read(&mut buffer).map_err(|_| StageError::Storage)?;
        if read == 0 {
            break;
        }
        total = total.checked_add(read as u64).ok_or(StageError::TooLarge)?;
        if total > cap {
            return Err(StageError::TooLarge);
        }
        hasher.update(&buffer[..read]);
        sink.write_all(&buffer[..read]).map_err(|_| StageError::Storage)?;
    }
    Ok(hasher.finalize().into())
}

/// Compare two digests without leaking the first differing byte through timing.
fn digest_eq(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Decode a 64-character lowercase-hex string into 32 bytes.
fn decode_hex_32(text: &str) -> Option<[u8; 32]> {
    let bytes = text.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (index, pair) in bytes.as_chunks::<2>().0.iter().enumerate() {
        out[index] = (hex_digit(pair[0])? << 4) | hex_digit(pair[1])?;
    }
    Some(out)
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
