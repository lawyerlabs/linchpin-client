//! Encrypted record files for the local stores of a Linchpin service.
//!
//! This crate holds the parts that every store needs and nothing about what a record means:
//! record encryption, the key file, atomic writes, private directories, the process lock and record IDs.
//! Each store keeps its own record types, limits, retention and access rules.
//!
//! Record format: `version(1) ‖ nonce(12) ‖ AES-256-GCM(plaintext)`. The caller supplies the
//! associated data, which must bind the record to its ID so that files cannot be exchanged.

use aes_gcm::Aes256Gcm;
use aes_gcm::aead::{Aead, KeyInit, Nonce, Payload};
use std::fmt;
use std::fs::File;
use std::io::Read as _;
use std::path::Path;
use zeroize::Zeroizing;

const VERSION: u8 = 1;
const NONCE_LEN: usize = 12;
const GCM_TAG_LEN: usize = 16;
const LOCK_FILE: &str = "lock";
/// Length of a store key in bytes.
pub const KEY_LEN: usize = 32;

/// Typed errors. Messages never include key or record content.
#[derive(Debug, PartialEq, Eq)]
pub enum StoreError {
    /// Record ID is not 32 lowercase hex characters.
    InvalidId,
    /// No file at the given path.
    NotFound,
    /// Key file has the wrong type, permissions or length, or is a symlink.
    BadKey(&'static str),
    /// Record is truncated, has an unknown version, or does not decrypt.
    Corrupt,
    /// File is larger than the caller's limit.
    TooLarge,
    /// State directory already held by another process.
    InUse,
    /// Filesystem or random-source failure.
    Io(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidId => f.write_str("invalid record id"),
            Self::NotFound => f.write_str("record not found"),
            Self::BadKey(why) => write!(f, "store key: {why}"),
            Self::Corrupt => f.write_str("record is corrupt"),
            Self::TooLarge => f.write_str("record exceeds maximum allowed size"),
            Self::InUse => f.write_str("state directory already in use"),
            Self::Io(e) => write!(f, "store I/O: {e}"),
        }
    }
}

impl std::error::Error for StoreError {}

/// Seals and opens records with one key.
pub struct Cipher(Aes256Gcm);

impl fmt::Debug for Cipher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Cipher(..)")
    }
}

impl Cipher {
    pub fn new(key: &[u8; KEY_LEN]) -> Self {
        Self(Aes256Gcm::new(key.into()))
    }

    /// Encrypts `plain` under a new random nonce.
    pub fn seal(&self, plain: &[u8], aad: &[u8]) -> Result<Vec<u8>, StoreError> {
        let mut nonce = [0u8; NONCE_LEN];
        getrandom::fill(&mut nonce).map_err(|e| StoreError::Io(format!("getrandom: {e}")))?;
        let sealed =
            self.0.encrypt(&Nonce::<Aes256Gcm>::from(nonce), Payload { msg: plain, aad }).map_err(|_| StoreError::Io("encrypt failed".to_owned()))?;
        let mut record = Vec::with_capacity(1 + NONCE_LEN + sealed.len());
        record.push(VERSION);
        record.extend_from_slice(&nonce);
        record.extend_from_slice(&sealed);
        Ok(record)
    }

    /// Decrypts a record made by `seal` with the same `aad`.
    pub fn open(&self, record: &[u8], aad: &[u8]) -> Result<Zeroizing<Vec<u8>>, StoreError> {
        let (&version, rest) = record.split_first().ok_or(StoreError::Corrupt)?;
        if version != VERSION || rest.len() < NONCE_LEN + GCM_TAG_LEN {
            return Err(StoreError::Corrupt);
        }
        let (nonce, sealed) = rest.split_at(NONCE_LEN);
        let nonce: [u8; NONCE_LEN] = nonce.try_into().map_err(|_| StoreError::Corrupt)?;
        self.0.decrypt(&Nonce::<Aes256Gcm>::from(nonce), Payload { msg: sealed, aad }).map(Zeroizing::new).map_err(|_| StoreError::Corrupt)
    }
}

/// Reads a file of at most `max` bytes. The size is checked on the opened handle and again after the read.
pub fn read_capped(path: &Path, max: usize) -> Result<Zeroizing<Vec<u8>>, StoreError> {
    let mut f = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(StoreError::NotFound),
        Err(e) => return Err(io(e)),
    };
    let len = f.metadata().map_err(io)?.len();
    if len > max as u64 {
        return Err(StoreError::TooLarge);
    }
    let mut buf = Zeroizing::new(Vec::with_capacity(len as usize));
    f.by_ref().take(max as u64 + 1).read_to_end(&mut buf).map_err(io)?;
    if buf.len() > max {
        return Err(StoreError::TooLarge);
    }
    Ok(buf)
}

/// Removes files in `dir` whose name starts with `prefix`: leftovers of crashed writes.
/// Call it only while holding the state-dir lock.
pub fn remove_leftovers(dir: &Path, prefix: &str) -> Result<(), StoreError> {
    for entry in std::fs::read_dir(dir).map_err(io)? {
        let entry = entry.map_err(io)?;
        if entry.file_name().to_str().is_some_and(|n| n.starts_with(prefix)) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    Ok(())
}

/// Accepts only 32 lowercase hex characters, so an ID can never escape the record directory.
pub fn check_id(id: &str) -> Result<(), StoreError> {
    if id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) { Ok(()) } else { Err(StoreError::InvalidId) }
}

/// 16 random bytes as 32 lowercase hex characters.
pub fn new_id() -> Result<String, StoreError> {
    let mut raw = [0u8; 16];
    getrandom::fill(&mut raw).map_err(|e| StoreError::Io(format!("getrandom: {e}")))?;
    Ok(raw.iter().map(|b| format!("{b:02x}")).collect())
}

/// Exclusive ownership of a state directory. Dropping it releases the lock.
#[must_use = "the lock is released when this value is dropped"]
#[derive(Debug)]
pub struct StateLock {
    _file: File,
}

impl Drop for StateLock {
    fn drop(&mut self) {
        // Closing is not enough: a process that another thread starts at this moment holds a
        // copy of the open file, and so the lock, until its exec.
        let _ = self._file.unlock();
    }
}

/// Acquires exclusive advisory lock on `<state_dir>/lock` (non-blocking).
pub fn acquire_state_lock(state_dir: &Path) -> Result<StateLock, StoreError> {
    let lock_path = state_dir.join(LOCK_FILE);
    #[cfg(unix)]
    let f = {
        use std::os::unix::fs::OpenOptionsExt as _;
        std::fs::OpenOptions::new().write(true).create(true).truncate(false).mode(0o600).open(&lock_path).map_err(io)?
    };
    #[cfg(not(unix))]
    let f = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(&lock_path).map_err(io)?;

    match f.try_lock() {
        Ok(()) => Ok(StateLock { _file: f }),
        Err(std::fs::TryLockError::WouldBlock) => Err(StoreError::InUse),
        Err(std::fs::TryLockError::Error(e)) => Err(io(e)),
    }
}

/// Desktop services reopen this guard so their lifetime lock stays out of exec'd
/// children, including conversion and mail processes.
pub struct RecoveryGuard {
    _lock: StateLock,
    directory: std::path::PathBuf,
}

impl RecoveryGuard {
    /// Consume the guard arguments inserted by the desktop launcher. Older
    /// binaries reject the leading option before opening their configuration.
    pub fn for_args(args: &[std::ffi::OsString]) -> Result<(Option<Self>, &[std::ffi::OsString]), StoreError> {
        if !args.first().is_some_and(|argument| argument == "--recovery-guard") {
            return Ok((None, args));
        }
        let (path, rest) = args[1..].split_first().ok_or_else(|| StoreError::Io("missing recovery guard path".into()))?;
        let path = Path::new(path);
        if !path.is_absolute() {
            return Err(StoreError::Io("recovery guard must have an absolute path".into()));
        }
        Ok((Some(Self::at(path)?), rest))
    }

    fn at(path: &Path) -> Result<Self, StoreError> {
        let file = File::open(path).map_err(io)?;
        if !file.metadata().map_err(io)?.is_dir() {
            return Err(StoreError::Io("recovery guard is not a directory".into()));
        }
        match file.try_lock_shared() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => return Err(StoreError::InUse),
            Err(std::fs::TryLockError::Error(e)) => return Err(io(e)),
        }
        let guard = Self { _lock: StateLock { _file: file }, directory: path.to_owned() };
        if guard.marker_present(".restore-incomplete")? {
            return Err(StoreError::Io("restore or move is incomplete".into()));
        }
        Ok(guard)
    }

    /// Reads a marker while the service lock excludes recovery writers. A dangling
    /// symlink still counts as a marker.
    pub fn marker_present(&self, name: &str) -> Result<bool, StoreError> {
        if Path::new(name).file_name() != Some(std::ffi::OsStr::new(name)) {
            return Err(StoreError::Io("invalid recovery marker name".into()));
        }
        match std::fs::symlink_metadata(self.directory.join(name)) {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(io(e)),
        }
    }
}

/// Creates `dir` at mode 0700 (Unix) if it does not exist, then verifies
/// no group or other bits are set. Refuses if any g/o permission bits are set.
pub fn ensure_private_dir(dir: &Path) -> Result<(), StoreError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        // Create the directory with mode 0700 if it does not exist.
        let mut builder = std::fs::DirBuilder::new();
        builder.mode(0o700);
        match builder.create(dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(io(e)),
        }
        // Check the existing directory has no g/o bits.
        use std::os::unix::fs::MetadataExt as _;
        let meta = std::fs::metadata(dir).map_err(io)?;
        if meta.mode() & 0o077 != 0 {
            return Err(StoreError::Io(format!("{} has group or other permissions; refusing", dir.display())));
        }
    }
    #[cfg(not(unix))]
    {
        match std::fs::create_dir(dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(io(e)),
        }
    }
    Ok(())
}

/// Writes `data` to a temp file (0600) in `dir`, fsyncs it, renames over `dest`,
/// then fsyncs `dir`. The temp file is removed on error.
pub fn atomic_write(dir: &Path, dest: &Path, data: &[u8]) -> Result<(), StoreError> {
    use std::io::Write as _;
    let tmp = dir.join(format!(".tmp-{}", new_id()?));
    let result = (|| -> std::io::Result<()> {
        #[cfg(unix)]
        let mut f = {
            use std::os::unix::fs::OpenOptionsExt as _;
            std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?
        };
        #[cfg(not(unix))]
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, dest)
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(io(e));
    }
    sync_dir(dir)
}

/// Loads or atomically creates the key file. Must be called while holding the
/// state-dir file lock so only one process runs this at a time.
pub fn load_or_create_key(path: &Path, state_dir: &Path) -> Result<Zeroizing<[u8; KEY_LEN]>, StoreError> {
    // Check if key already exists (using symlink_metadata to refuse symlinks).
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => Some(m),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(io(e)),
    };
    if meta.is_some() {
        return read_key(path);
    }
    // Key absent: generate and write atomically via temp file, then fsync dir.
    let mut raw = Zeroizing::new([0u8; KEY_LEN]);
    getrandom::fill(raw.as_mut()).map_err(|e| StoreError::Io(format!("getrandom: {e}")))?;
    // Write to a temp file with 0600, fsync, rename to the key file, fsync state_dir.
    let tmp = state_dir.join(format!(".tmp-key-{}", new_id()?));
    let result = (|| -> std::io::Result<()> {
        #[cfg(unix)]
        {
            use std::io::Write as _;
            use std::os::unix::fs::OpenOptionsExt as _;
            let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
            f.write_all(raw.as_ref())?;
            f.sync_all()?;
        }
        #[cfg(not(unix))]
        {
            use std::io::Write as _;
            let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
            f.write_all(raw.as_ref())?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, path)
    })();
    match result {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            // Another opener won the race (shouldn't happen under state-dir lock,
            // but handle gracefully).
            let _ = std::fs::remove_file(&tmp);
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            return Err(io(e));
        }
    }
    sync_dir(state_dir)?;
    // Now load from the canonical path to verify what was written.
    read_key(path)
}

/// Loads a tagged key or atomically upgrades an existing untagged key. An older reader
/// refuses the longer format. Call while holding the state-dir lock.
pub fn load_or_upgrade_tagged_key(path: &Path, state_dir: &Path, tag: u8) -> Result<Zeroizing<[u8; KEY_LEN]>, StoreError> {
    match read_key_sized::<{ KEY_LEN + 1 }>(path) {
        Ok(tagged) if tagged[0] == tag => {
            // A previous opener may have stopped after rename but before directory sync.
            sync_dir(state_dir)?;
            let mut key = Zeroizing::new([0; KEY_LEN]);
            key.copy_from_slice(&tagged[1..]);
            Ok(key)
        }
        Ok(_) => Err(StoreError::BadKey("unsupported format")),
        Err(StoreError::BadKey(_) | StoreError::NotFound) => {
            let key = load_or_create_key(path, state_dir)?;
            let mut tagged = Zeroizing::new([tag; KEY_LEN + 1]);
            tagged[1..].copy_from_slice(key.as_ref());
            atomic_write(state_dir, path, tagged.as_ref())?;
            Ok(key)
        }
        Err(error) => Err(error),
    }
}

fn read_key(path: &Path) -> Result<Zeroizing<[u8; KEY_LEN]>, StoreError> {
    read_key_sized(path)
}

/// Reads the key file. Uses `symlink_metadata` to refuse symlinks, opens the
/// file, re-checks dev+ino to prevent TOCTOU, verifies regular file and 0600
/// permissions, then reads exactly the requested number of bytes.
fn read_key_sized<const N: usize>(path: &Path) -> Result<Zeroizing<[u8; N]>, StoreError> {
    // symlink_metadata does not follow symlinks.
    let pre_meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Err(StoreError::NotFound),
        Err(error) => return Err(io(error)),
    };
    if !pre_meta.is_file() {
        return Err(StoreError::BadKey("not a regular file (symlink or other)"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if pre_meta.mode() & 0o077 != 0 {
            return Err(StoreError::BadKey("permissions wider than 0600"));
        }
    }
    // Open the file, then re-check dev+ino to defeat TOCTOU.
    let f = File::open(path).map_err(io)?;
    let post_meta = f.metadata().map_err(io)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if pre_meta.dev() != post_meta.dev() || pre_meta.ino() != post_meta.ino() {
            return Err(StoreError::BadKey("key file replaced between stat and open"));
        }
        if !post_meta.is_file() || post_meta.mode() & 0o077 != 0 {
            return Err(StoreError::BadKey("not a regular file or permissions wider than 0600"));
        }
    }
    if post_meta.len() != N as u64 {
        return Err(StoreError::BadKey(if N == KEY_LEN { "must be 32 bytes" } else { "wrong length" }));
    }
    // Read from the opened handle (not the path again).
    let mut data = Zeroizing::new([0u8; N]);
    {
        let mut f = f;
        f.read_exact(data.as_mut()).map_err(io)?;
    }
    Ok(data)
}

fn io(e: std::io::Error) -> StoreError {
    StoreError::Io(e.to_string())
}

#[cfg(unix)]
pub fn sync_dir(dir: &Path) -> Result<(), StoreError> {
    let d = File::open(dir).map_err(io)?;
    d.sync_all().map_err(io)
}

#[cfg(not(unix))]
pub fn sync_dir(_dir: &Path) -> Result<(), StoreError> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::acquire_state_lock;
    #[cfg(target_os = "linux")]
    use super::{File, RecoveryGuard, StoreError};

    #[cfg(target_os = "linux")]
    #[test]
    fn recovery_handoff_rereads_pause_and_keeps_the_lock_out_of_children() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().canonicalize().unwrap();
        let launcher = RecoveryGuard::at(&path).unwrap();
        assert!(!launcher.marker_present("sign-mail-paused").unwrap());

        let writer = File::open(&path).unwrap();
        assert!(matches!(writer.try_lock(), Err(std::fs::TryLockError::WouldBlock)));
        drop(launcher);
        writer.try_lock().unwrap();
        assert!(matches!(RecoveryGuard::at(&path), Err(StoreError::InUse)));
        std::fs::write(path.join(".restore-incomplete"), b"").unwrap();
        std::os::unix::fs::symlink("missing", path.join("sign-mail-paused")).unwrap();
        writer.unlock().unwrap();
        assert!(RecoveryGuard::at(&path).is_err());
        std::fs::remove_file(path.join(".restore-incomplete")).unwrap();

        let args = ["--recovery-guard".into(), path.clone().into_os_string(), "--config".into(), "app.json".into()];
        let (service, remaining) = RecoveryGuard::for_args(&args).unwrap();
        assert_eq!(remaining, &args[2..]);
        assert!(RecoveryGuard::for_args(&args[..1]).is_err());
        let service = service.unwrap();
        assert!(service.marker_present("sign-mail-paused").unwrap());
        assert!(matches!(writer.try_lock(), Err(std::fs::TryLockError::WouldBlock)));
        let child = std::process::Command::new("/bin/sh")
            .args(["-ec", r#"for fd in /proc/$$/fd/*; do test "$(readlink "$fd")" != "$1"; done"#, "check-fds"])
            .arg(&path)
            .status()
            .unwrap();
        assert!(child.success(), "the sandbox child inherited the recovery directory");
        drop(service);
        writer.try_lock().unwrap();
        writer.unlock().unwrap();

        std::fs::remove_file(path.join("sign-mail-paused")).unwrap();
        assert!(!RecoveryGuard::at(&path).unwrap().marker_present("sign-mail-paused").unwrap());
    }

    #[test]
    fn dropping_the_lock_releases_it_while_a_copy_of_the_file_is_open() {
        let dir = tempfile::tempdir().unwrap();
        let lock = acquire_state_lock(dir.path()).unwrap();
        let copy = lock._file.try_clone().unwrap();
        assert!(acquire_state_lock(dir.path()).is_err());
        drop(lock);
        assert!(acquire_state_lock(dir.path()).is_ok());
        drop(copy);
    }
}
