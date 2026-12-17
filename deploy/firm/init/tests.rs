#[path = "main.rs"]
mod init;

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);
fn root() -> PathBuf {
    let path = std::env::temp_dir().join(format!("firm-init-test-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    fs::create_dir(&path).unwrap();
    path
}

#[test]
fn interrupted_layout_can_be_retried_without_touching_identity() {
    let root = root();
    fs::create_dir(root.join("auth")).unwrap();
    fs::write(root.join("auth/existing-identity"), b"synthetic identity").unwrap();
    fs::write(root.join("auth/.firm-init-probe-interrupted"), b"stale").unwrap();
    assert_eq!(init::preflight(&root), Ok(init::Outcome::NotReady));
    assert_eq!(init::preflight(&root), Ok(init::Outcome::NotReady));
    assert_eq!(fs::read(root.join("auth/existing-identity")).unwrap(), b"synthetic identity");
    assert_eq!(fs::read(root.join("auth/.firm-init-probe-interrupted")).unwrap(), b"stale");
    assert!(root.join("share/blobs").is_dir());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn malformed_or_blocked_paths_fail_closed() {
    let root = root();
    assert!(init::preflight(&root.join("../escape")).is_err());
    assert!(init::preflight(std::path::Path::new(&format!("{}/./auth", root.display()))).is_err());
    assert!(init::preflight(std::path::Path::new("relative")).is_err());
    fs::write(root.join("auth"), b"not a directory").unwrap();
    assert!(init::preflight(&root).is_err());
    fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn symlinked_layout_is_rejected_without_following_it() {
    let outside = root();
    let root = root();
    std::os::unix::fs::symlink(&outside, root.join("auth")).unwrap();
    assert!(init::preflight(&root).is_err());
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
    fs::remove_dir_all(root).unwrap();
    fs::remove_dir_all(outside).unwrap();
}
