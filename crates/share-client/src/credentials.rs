//! The device's credentials (spec §7): one owner-only JSON file in the settings folder, shared by
//! the app and the CLI. A lock file next to it serialises token refreshes across processes.

use crate::error::{ClientError, Result};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::ErrorKind;
#[cfg(unix)]
use std::io::Write;
use std::path::{Path, PathBuf};
use zeroize::Zeroize;

/// The settings file shared by the desktop app and CLI. No server or token is built in.
/// An explicit override may select another file; platform defaults must be absolute.
pub fn default_path() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("LINCHPIN_SHARE_CREDENTIALS").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(path));
    }
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("APPDATA").map(PathBuf::from).map(|p| p.join("Linchpin Share"));
    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME").map(PathBuf::from).map(|p| p.join("Library/Application Support/Linchpin Share"));
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .map(|p| p.join("linchpin-share"))
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from).map(|p| p.join(".config/linchpin-share")));
    base.filter(|p| p.is_absolute()).map(|p| p.join("device.json")).ok_or(ClientError::Credentials(ErrorKind::NotFound))
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Credentials {
    pub server: String,
    pub device_id: String,
    pub access_token: String,
    pub refresh_token: String,
    /// Unix seconds.
    pub access_expires_at: i64,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials")
            .field("server", &self.server)
            .field("device_id", &self.device_id)
            .field("access_token", &"<hidden>")
            .field("refresh_token", &"<hidden>")
            .field("access_expires_at", &self.access_expires_at)
            .finish()
    }
}

impl Drop for Credentials {
    fn drop(&mut self) {
        self.access_token.zeroize();
        self.refresh_token.zeroize();
    }
}

fn io(e: std::io::Error) -> ClientError {
    ClientError::Credentials(e.kind())
}

/// The credential file at one path.
pub struct CredentialFile {
    path: PathBuf,
}

impl CredentialFile {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The stored credentials, or `None` when the device is not enrolled.
    pub fn load(&self) -> Result<Option<Credentials>> {
        let mut bytes = match read_credentials(&self.path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(io(e)),
        };
        let parsed = serde_json::from_slice::<Credentials>(&bytes).map_err(|_| ClientError::CorruptCredentials);
        bytes.zeroize();
        parsed.map(Some)
    }

    /// Replaces the file in one step: write a temporary file that is owner-only from the moment
    /// it is created, flush it, then rename it over the old one.
    pub fn save(&self, creds: &Credentials) -> Result<()> {
        self.make_parent()?;
        let mut json = serde_json::to_vec(creds).map_err(|_| ClientError::CorruptCredentials)?;
        let tmp = with_suffix(&self.path, ".tmp");
        // A temporary file left by a crash may have other permissions: start from nothing.
        match fs::remove_file(&tmp) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(io(e)),
        }
        let written = write_private_new(&tmp, &json);
        json.zeroize();
        written.map_err(io)?;
        fs::rename(&tmp, &self.path).map_err(io)
    }

    /// Deletes the file. A missing file is not an error.
    pub fn remove(&self) -> Result<()> {
        match fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(e) => Err(io(e)),
        }
    }

    /// Takes the exclusive lock shared by every process that uses this file. It blocks until the
    /// lock is free and is released when the guard drops.
    pub fn lock(&self) -> Result<CredentialLock> {
        self.make_parent()?;
        let file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(with_suffix(&self.path, ".lock")).map_err(io)?;
        file.lock().map_err(io)?;
        Ok(CredentialLock { file })
    }

    fn make_parent(&self) -> Result<()> {
        match self.path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => fs::create_dir_all(parent).map_err(io),
            _ => Ok(()),
        }
    }
}

/// Unix creation permissions apply before any secret bytes are written.
#[cfg(unix)]
fn write_private_new(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
    file.write_all(contents)?;
    file.sync_all()
}

/// Craft gives Windows the private descriptor in the creation call and writes through
/// that unshared handle. It never creates a public file and restricts it afterwards.
#[cfg(windows)]
fn write_private_new(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    use craft_platform::owner_only;
    owner_only::create_private_file(path, &owner_only::current_user_sid()?, contents)
}

#[cfg(not(any(unix, windows)))]
fn write_private_new(_path: &Path, _contents: &[u8]) -> std::io::Result<()> {
    Err(std::io::Error::new(ErrorKind::Unsupported, "Private credential storage is unavailable on this platform"))
}

#[cfg(not(windows))]
fn read_credentials(path: &Path) -> std::io::Result<Vec<u8>> {
    fs::read(path)
}

/// Check the bytes and descriptor from the same open handle. Refuse legacy files
/// with inherited access for other accounts rather than silently trusting them.
#[cfg(windows)]
fn read_credentials(path: &Path) -> std::io::Result<Vec<u8>> {
    use craft_platform::owner_only;
    // Preserve NotFound for a device that has not enrolled yet.
    fs::metadata(path)?;
    let me = owner_only::current_user_sid()?;
    let (descriptor, mut bytes) = owner_only::read_with_sddl(path, 1 << 20)?;
    if owner_only::foreign_access(&descriptor, &me).is_some() {
        bytes.zeroize();
        return Err(std::io::Error::new(ErrorKind::PermissionDenied, "The credential file is not private to this user"));
    }
    Ok(bytes)
}

/// The exclusive lock on the credential file. Dropping it releases the lock.
pub struct CredentialLock {
    file: File,
}

impl Drop for CredentialLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

/// `path` with `suffix` appended to its file name: `device.json` → `device.json.tmp`.
fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Credentials {
        Credentials {
            server: "https://share.example.test".into(),
            device_id: "dev_test".into(),
            access_token: "access-secret-value".into(),
            refresh_token: "refresh-secret-value".into(),
            access_expires_at: 1_800_000_000,
        }
    }

    #[test]
    fn a_missing_file_loads_as_none() -> std::result::Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        assert!(CredentialFile::new(dir.path().join("device.json")).load()?.is_none());
        Ok(())
    }

    #[test]
    fn saved_credentials_load_back_and_the_file_is_owner_only() -> std::result::Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let file = CredentialFile::new(dir.path().join("settings/device.json"));
        #[cfg(windows)]
        allow_other_users_to_read(file.path().parent().ok_or("missing credential parent")?)?;
        file.save(&sample())?;
        file.save(&sample())?;
        assert_eq!(file.load()?, Some(sample()));
        assert!(!with_suffix(file.path(), ".tmp").exists(), "no temporary file is left behind");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(file.path())?.permissions().mode() & 0o777, 0o600);
        }
        Ok(())
    }

    #[cfg(windows)]
    fn allow_other_users_to_read(directory: &Path) -> std::io::Result<()> {
        fs::create_dir_all(directory)?;
        let status = std::process::Command::new("icacls.exe").arg(directory).args(["/grant", "*S-1-1-0:(OI)(CI)R"]).output()?.status;
        assert!(status.success(), "could not prepare the permissive synthetic folder");
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn inherited_credentials_access_is_refused() -> std::result::Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        allow_other_users_to_read(dir.path())?;
        let file = CredentialFile::new(dir.path().join("device.json"));
        fs::write(file.path(), serde_json::to_vec(&sample())?)?;
        assert!(matches!(file.load(), Err(ClientError::Credentials(ErrorKind::PermissionDenied))));
        Ok(())
    }

    #[test]
    fn a_corrupt_file_is_reported() -> std::result::Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let file = CredentialFile::new(dir.path().join("device.json"));
        write_private_new(file.path(), b"not json")?;
        assert!(matches!(file.load(), Err(ClientError::CorruptCredentials)));
        Ok(())
    }

    #[test]
    fn debug_never_shows_a_token() {
        let shown = format!("{:?}", sample());
        assert!(!shown.contains("access-secret-value") && !shown.contains("refresh-secret-value"));
        assert!(shown.contains("dev_test"));
    }

    #[test]
    fn remove_twice_is_fine() -> std::result::Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let file = CredentialFile::new(dir.path().join("device.json"));
        file.save(&sample())?;
        file.remove()?;
        file.remove()?;
        assert!(file.load()?.is_none());
        Ok(())
    }
}
