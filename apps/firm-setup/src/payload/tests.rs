//! Payload staging tests. Synthetic content and the deterministic test key only.

use super::{StageError, open_staging_dir, stage, stage_with_cap};
use crate::release::tests::synthetic_v3_payloads;
use sha2::{Digest as _, Sha256};
use std::fs;
use std::io::Cursor;
use std::io::Read;
use std::path::Path;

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
fn symlink_at_the_final_name_is_refused() {
    let content = b"setup payload bytes";
    let release = release_for_setup(content);
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let victim = outside.path().join("victim");
    fs::write(&victim, b"unchanged").unwrap();
    // An attacker plants a symlink where the final file would go.
    let planted = dir.path().join("setup.exe");
    std::os::unix::fs::symlink(&victim, &planted).unwrap();
    assert!(matches!(stage(&release, "setup", Cursor::new(content), dir.path()), Err(StageError::AlreadyExists)));
    // The symlink is neither followed nor replaced, and its target is untouched.
    assert_eq!(fs::read(&victim).unwrap(), b"unchanged");
    assert!(fs::symlink_metadata(&planted).unwrap().file_type().is_symlink());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

/// A source whose first `read` runs a callback before yielding bytes, so a test
/// can act on the staging path after `stage` has opened the directory handle.
struct AfterOpen<F> {
    on_first: Option<F>,
    bytes: Cursor<Vec<u8>>,
}

impl<F: FnOnce()> Read for AfterOpen<F> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if let Some(callback) = self.on_first.take() {
            callback();
        }
        self.bytes.read(buffer)
    }
}

/// The verified file lands in the directory the handle was opened on, not
/// whatever later occupies the path. Unix: the swap succeeds and the file is in
/// the moved-aside directory. Windows: the open handle blocks the rename, so the
/// swap never happens and the file is in the real staging directory.
#[test]
fn staging_survives_directory_replacement() {
    let content = b"setup payload bytes";
    let release = release_for_setup(content);
    let root = tempfile::tempdir().unwrap();
    let staging = root.path().join("staging");
    fs::create_dir(&staging).unwrap();
    let moved = root.path().join("moved");
    let staging_path = staging.clone();
    let moved_path = moved.clone();
    let source = AfterOpen {
        on_first: Some(move || {
            // Act on the path's occupant after the handle was opened.
            #[cfg(unix)]
            {
                // Move the real directory aside and leave a fresh empty one at
                // the same path.
                fs::rename(&staging_path, &moved_path).unwrap();
                fs::create_dir(&staging_path).unwrap();
            }
            #[cfg(windows)]
            {
                // The open staging handle blocks the rename (sharing violation);
                // the OS itself refuses the swap.
                assert!(fs::rename(&staging_path, &moved_path).is_err());
                assert!(!moved_path.exists());
            }
        }),
        bytes: Cursor::new(content.to_vec()),
    };
    let path = stage(&release, "setup", source, &staging).unwrap();
    assert_eq!(path, staging.join("setup.exe"));
    // The verified file landed in the directory that was opened, not the path's
    // new (attacker) occupant.
    #[cfg(unix)]
    {
        assert_eq!(fs::read(moved.join("setup.exe")).unwrap(), content);
        assert!(fs::read_dir(&staging).unwrap().next().is_none());
    }
    #[cfg(windows)]
    assert_eq!(fs::read(staging.join("setup.exe")).unwrap(), content);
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

#[test]
fn a_relative_named_staging_path_is_opened_through_the_current_directory() {
    // cargo runs tests with the package root as CWD, so "src" is a real
    // directory named by a single relative component whose parent is empty;
    // the empty parent must resolve to "." instead of failing the open.
    assert!(open_staging_dir(Path::new("src")).is_ok());
}

#[cfg(unix)]
#[test]
fn a_path_without_a_final_name_is_opened_directly() {
    // "/" has no file_name component; the fallback opens the path itself
    // instead of refusing a path the ambient open accepts.
    assert!(open_staging_dir(Path::new("/")).is_ok());
}
