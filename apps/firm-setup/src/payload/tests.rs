//! Payload staging tests. Synthetic content and the deterministic test key only.

use super::{StageError, stage, stage_with_cap};
use crate::release::tests::synthetic_v3_payloads;
use sha2::{Digest as _, Sha256};
use std::fs;
use std::io::Cursor;
use std::io::Read as _;

const FILLER: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn digest_of(bytes: &[u8]) -> String {
    hex(Sha256::digest(bytes).as_slice())
}

/// The `setup` digest is the real one for `content`; the other two are unused.
fn release_for_setup(content: &[u8]) -> crate::release::VerifiedRelease {
    let setup = digest_of(content);
    synthetic_v3_payloads([setup.as_str(), FILLER, FILLER])
}

#[test]
fn good_payload_stages_with_matching_digest() {
    let content = b"setup payload bytes";
    let release = release_for_setup(content);
    let dir = tempfile::tempdir().unwrap();
    let path = stage(&release, "setup", Cursor::new(content), dir.path()).unwrap();
    assert_eq!(path.file_name().unwrap(), "setup.exe");
    assert_eq!(fs::read(&path).unwrap(), content);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn tampered_payload_is_rejected_and_leaves_no_file() {
    let content = b"setup payload bytes";
    let release = release_for_setup(content);
    let dir = tempfile::tempdir().unwrap();
    let mut tampered = content.to_vec();
    tampered[0] ^= 0x01;
    assert!(matches!(stage(&release, "setup", Cursor::new(tampered), dir.path()), Err(StageError::DigestMismatch)));
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn unknown_role_is_rejected() {
    let content = b"setup payload bytes";
    let release = release_for_setup(content);
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(stage(&release, "other", Cursor::new(content), dir.path()), Err(StageError::UnknownRole)));
    // The file name is never taken from input.
    assert!(matches!(stage(&release, "setup.exe", Cursor::new(content), dir.path()), Err(StageError::UnknownRole)));
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn oversize_payload_is_rejected_and_leaves_no_file() {
    let content = b"setup payload bytes";
    let release = release_for_setup(content);
    let dir = tempfile::tempdir().unwrap();
    // Exercises the same capped streaming path `stage` uses, with a tiny cap.
    let oversized = std::io::repeat(b'x').take(17);
    assert!(matches!(stage_with_cap(&release, "setup", oversized, dir.path(), 16), Err(StageError::TooLarge)));
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn existing_final_file_is_never_replaced() {
    let content = b"setup payload bytes";
    let release = release_for_setup(content);
    let dir = tempfile::tempdir().unwrap();
    let existing = dir.path().join("setup.exe");
    fs::write(&existing, b"do not replace").unwrap();
    assert!(matches!(stage(&release, "setup", Cursor::new(content), dir.path()), Err(StageError::AlreadyExists)));
    assert_eq!(fs::read(&existing).unwrap(), b"do not replace");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn symlinked_staging_directory_is_rejected() {
    let content = b"setup payload bytes";
    let release = release_for_setup(content);
    let real = tempfile::tempdir().unwrap();
    let link_parent = tempfile::tempdir().unwrap();
    let link = link_parent.path().join("staging-link");
    std::os::unix::fs::symlink(real.path(), &link).unwrap();
    assert!(matches!(stage(&release, "setup", Cursor::new(content), &link), Err(StageError::StagingDirectory)));
    assert_eq!(fs::read_dir(real.path()).unwrap().count(), 0);
}
