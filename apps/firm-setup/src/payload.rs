//! Staging of the signed schema-3 release payloads (`setup`, `docs-msi`,
//! `credential-store-provisioner`) into a caller-vetted local directory.
//!
//! The staged file name is derived only from the signed role, never from the
//! caller or the manifest, so no input can traverse out of the staging
//! directory. The bytes are streamed into a fresh `create_new` temp file in that
//! directory while hashed, checked against the signed SHA-256 in constant time,
//! fsynced, then linked into place without replacing an existing file.
//!
//! Trust boundary: the caller must own `staging_dir` with protected ancestry
//! (no other account can rename or write it or any parent). Paths are resolved
//! per operation, so anyone able to swap the directory mid-stage could publish
//! unverified bytes. shortcut: path-based, not handle-relative; upgrade to
//! handle-relative opens if staging ever lives under a shared directory. The
//! installer must still re-check the staged file before it runs it.

use crate::release::{Payload, VerifiedRelease};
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
    require_directory(staging_dir)?;
    let final_path = staging_dir.join(file_name);
    let mut pending = tempfile::NamedTempFile::new_in(staging_dir).map_err(|_| StageError::Storage)?;
    let actual = hash_capped(source, pending.as_file_mut(), cap)?;
    if !digest_eq(&actual, &expected) {
        // Dropping `pending` removes the temp file; nothing reaches the final name.
        return Err(StageError::DigestMismatch);
    }
    pending.as_file().sync_all().map_err(|_| StageError::Storage)?;
    pending.persist_noclobber(&final_path).map_err(|error| match error.error.kind() {
        std::io::ErrorKind::AlreadyExists => StageError::AlreadyExists,
        _ => StageError::Storage,
    })?;
    Ok(final_path)
}

/// Find the signed payload for `role` and its fixed file name. A role the signed
/// allowlist does not carry is not stageable.
fn payload_and_name<'a>(release: &'a VerifiedRelease, role: &str) -> Option<(&'a Payload, &'static str)> {
    let (_, file_name) = PAYLOAD_FILES.iter().find(|(known, _)| *known == role)?;
    let payload = release.manifest().payloads.iter().find(|payload| payload.role == role)?;
    Some((payload, file_name))
}

/// The staging directory must already exist and be a real directory; a symlink
/// (or any non-directory) is refused.
fn require_directory(staging_dir: &Path) -> Result<(), StageError> {
    match std::fs::symlink_metadata(staging_dir) {
        Ok(metadata) if metadata.is_dir() => Ok(()),
        _ => Err(StageError::StagingDirectory),
    }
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
