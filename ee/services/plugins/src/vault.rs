//! Per-package provider-key vault. Keys are never stored in SQLite, never logged,
//! and never returned. Files are named by hash (no package-controlled paths),
//! written atomically with owner-only permissions.
//! The backend bearer is a distinct credential-file secret and is never
//! accepted, stored, or compared here.
//!
//! Mount projection is a single, explicit exception: when configured, the
//! `firm.canlii`/`api_key` entry is also projected into an operator-owned
//! directory that only the operator-started CanLII container bind-mounts
//! read-only at `CANLII_API_KEY_FILE`. No other package or secret is ever
//! projected, and no generic host-volume feature exists.
use crate::{Failure, Outcome};
use linchpin_plugin_contract::sha256_hex;
use std::{fs, io::Write, path::PathBuf};

pub const CANLII_PACKAGE: &str = "firm.canlii";
pub const CANLII_SECRET: &str = "api_key";
pub const CANLII_MOUNT_FILE: &str = "canlii";

fn is_canlii_mount(package: &str, secret: &str) -> bool {
    package == CANLII_PACKAGE && secret == CANLII_SECRET
}

fn write_atomic(path: &PathBuf, value: &str) -> Outcome<()> {
    let tmp = path.with_extension("tmp");
    let result = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&tmp)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        file.write_all(value.as_bytes())?;
        file.sync_all()?;
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map_err(|_| Failure::Unavailable)
}

fn ensure_dir(path: &PathBuf) -> Outcome<()> {
    fs::create_dir_all(path).map_err(|_| Failure::Unavailable)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(|_| Failure::Unavailable)?;
    }
    Ok(())
}

pub fn validate_value(value: &str) -> Outcome<()> {
    if value.is_empty() || value.len() > 4096 || !value.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(Failure::Invalid);
    }
    Ok(())
}

pub struct FileKeyVault {
    root: PathBuf,
    mount: Option<PathBuf>,
}

impl FileKeyVault {
    pub fn new(root: PathBuf) -> Self {
        Self { root, mount: None }
    }
    pub fn with_mount(root: PathBuf, mount: PathBuf) -> Self {
        Self { root, mount: Some(mount) }
    }
    fn file(&self, package: &str, secret: &str) -> PathBuf {
        self.root.join(format!("{}-{}", sha256_hex(package.as_bytes()), sha256_hex(secret.as_bytes())))
    }
    fn mount_file(&self) -> Option<PathBuf> {
        self.mount.as_ref().map(|dir| dir.join(CANLII_MOUNT_FILE))
    }
    fn project(&self, value: &str) -> Outcome<()> {
        if let Some(dir) = &self.mount {
            ensure_dir(dir)?;
            write_atomic(&dir.join(CANLII_MOUNT_FILE), value)?;
        }
        Ok(())
    }
    fn unproject(&self) -> Outcome<()> {
        if let Some(path) = self.mount_file() {
            match fs::remove_file(&path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(_) => Err(Failure::Unavailable),
            }
        } else {
            Ok(())
        }
    }
}

impl FileKeyVault {
    pub(crate) fn set(&self, package: &str, secret: &str, value: &str) -> Outcome<()> {
        validate_value(value)?;
        // Project before the vault write: a failed vault write leaves the
        // presence gate blocking dispatch, never a key that status hides.
        if is_canlii_mount(package, secret) {
            self.project(value)?;
        }
        ensure_dir(&self.root)?;
        write_atomic(&self.file(package, secret), value)
    }
    pub(crate) fn has(&self, package: &str, secret: &str) -> bool {
        self.file(package, secret).is_file()
    }
    pub(crate) fn delete(&self, package: &str, secret: &str) -> Outcome<()> {
        // Unproject first: a failed unproject must not leave a deleted key
        // live in the mount. Vault removal after it is retryable.
        if is_canlii_mount(package, secret) {
            self.unproject()?;
        }
        match fs::remove_file(self.file(package, secret)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(Failure::NotFound),
            Err(_) => Err(Failure::Unavailable),
        }
    }
    pub(crate) fn delete_package(&self, package: &str) -> Outcome<()> {
        if package == CANLII_PACKAGE {
            self.unproject()?;
        }
        // Only files whose package hash matches; scan directory, never follow package input as a path.
        let prefix = format!("{}-", sha256_hex(package.as_bytes()));
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(_) => return Err(Failure::Unavailable),
        };
        for entry in entries {
            let entry = entry.map_err(|_| Failure::Unavailable)?;
            if entry.file_name().to_string_lossy().starts_with(&prefix) {
                fs::remove_file(entry.path()).map_err(|_| Failure::Unavailable)?;
            }
        }
        Ok(())
    }
    pub(crate) fn project_existing(&self) -> Outcome<()> {
        if self.mount.is_some() && !self.has(CANLII_PACKAGE, CANLII_SECRET) {
            return self.unproject();
        }
        if self.mount.is_some() && self.has(CANLII_PACKAGE, CANLII_SECRET) {
            let value = fs::read_to_string(self.file(CANLII_PACKAGE, CANLII_SECRET)).map_err(|_| Failure::Unavailable)?;
            validate_value(value.trim_end_matches(['\r', '\n']))?;
            self.project(value.trim_end_matches(['\r', '\n']))?;
        }
        Ok(())
    }
}

pub fn secret_ids(manifest: &linchpin_plugin_contract::Manifest) -> Vec<(String, bool)> {
    let secrets = match manifest.backend() {
        linchpin_plugin_contract::Backend::Existing { secrets } => secrets,
        linchpin_plugin_contract::Backend::Container { secrets, .. } => secrets,
    };
    secrets.iter().map(|s| (s.id.clone(), s.required)).collect()
}
