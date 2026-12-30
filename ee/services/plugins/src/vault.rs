//! Per-package provider-key vault. Keys are never stored in SQLite, never logged,
//! and never returned. Files are named by hash (no package-controlled paths),
//! encrypted with the vault key and written atomically with owner-only permissions.
//! The vault key is a file outside the vault folder, so a copy of the folder alone
//! does not show a key.
//! The backend bearer is a distinct credential-file secret and is never
//! accepted, stored, or compared here.
//!
//! Mount projection is the one exception: the operator can name one folder for a
//! package. The `api_key` of that package is also written there, and only the
//! container of that package mounts the folder, read-only at `/run/plugin-keys`.
//! The container user ID must equal the owner of the key file. A package without a
//! folder, and any other secret, is never projected. A manifest cannot name a folder.
//! The projected copy is plain text, so each folder must be in memory (tmpfs).
//! Startup writes the copies again.
use crate::{Failure, Outcome};
use linchpin_plugin_contract::sha256_hex;
use linchpin_sealed_store::{Cipher, StoreError, load_or_create_key, read_capped, remove_leftovers};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

/// Makes a rename or removal in `dir` survive a power loss.
#[cfg(unix)]
fn sync_dir(dir: &Path) -> std::io::Result<()> {
    fs::File::open(dir)?.sync_all()
}
#[cfg(not(unix))]
fn sync_dir(_dir: &Path) -> std::io::Result<()> {
    Ok(())
}

pub(crate) fn parent_of(path: &Path) -> &Path {
    path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."))
}

/// The vault folder beside the database. Refuses a linked database, because the
/// real file could be in the mounted folder or belong to a different vault.
pub(crate) fn root_for(database: &Path) -> Outcome<PathBuf> {
    if database.is_symlink() {
        return Err(Failure::Invalid);
    }
    Ok(parent_of(database).join("plugin-keys"))
}

/// Only an absent or empty file counts as no key. Other errors stay errors.
fn has_content(path: &Path) -> Outcome<bool> {
    match fs::metadata(path) {
        Ok(file) => Ok(file.len() > 0),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(Failure::Unavailable),
    }
}

/// Removes a file if it exists. Empties it first: if a power loss restores the
/// name, the key does not return, also where a folder cannot be synced. Syncs also when it is absent, because an earlier
/// removal can have failed at the sync.
fn remove_file(path: &Path) -> Outcome<()> {
    let absent = |e: std::io::Error| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(Failure::Unavailable) };
    // A link is only unlinked: its source belongs to the operator.
    if fs::symlink_metadata(path).is_ok_and(|file| file.is_file()) {
        fs::File::options().write(true).truncate(true).open(path).and_then(|file| file.sync_all()).or_else(absent)?;
    }
    fs::remove_file(path).or_else(absent)?;
    sync_dir(parent_of(path)).or_else(absent)
}

pub(crate) fn create_dir(path: &Path) -> Outcome<()> {
    if !path.is_dir() {
        fs::create_dir_all(path).and_then(|()| sync_dir(parent_of(path))).map_err(|_| Failure::Unavailable)?;
    }
    Ok(())
}

pub const CANLII_PACKAGE: &str = "firm.canlii";
/// The only secret that is projected.
pub const MOUNT_SECRET: &str = "api_key";

/// The folder that receives the plain-text key of one package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyMount {
    pub(crate) package: String,
    pub(crate) folder: PathBuf,
    pub(crate) file: &'static str,
}

impl KeyMount {
    /// The key is in the file `api_key`.
    pub fn new(package: impl Into<String>, folder: impl Into<PathBuf>) -> Self {
        Self { package: package.into(), folder: folder.into(), file: MOUNT_SECRET }
    }
    /// `canlii_key_mount`: running CanLII containers read the file `canlii`.
    pub fn canlii(folder: impl Into<PathBuf>) -> Self {
        Self { file: "canlii", ..Self::new(CANLII_PACKAGE, folder) }
    }
    fn path(&self) -> PathBuf {
        self.folder.join(self.file)
    }
}

fn write_atomic(path: &PathBuf, value: &[u8]) -> Outcome<()> {
    let tmp = path.with_extension("tmp");
    let result = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&tmp)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        file.write_all(value)?;
        file.sync_all()?;
        fs::rename(&tmp, path)?;
        sync_dir(parent_of(path))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map_err(|_| Failure::Unavailable)
}

fn ensure_dir(path: &PathBuf) -> Outcome<()> {
    create_dir(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(|_| Failure::Unavailable)?;
    }
    Ok(())
}

const VALUE_LIMIT: usize = 4096;
/// More than a sealed value of the largest size.
const RECORD_LIMIT: usize = VALUE_LIMIT + 64;
/// First byte of a sealed record. A plain-text key has only printable characters, so it never starts with it.
const SEALED: u8 = 1;

pub fn validate_value(value: &str) -> Outcome<()> {
    if value.is_empty() || value.len() > VALUE_LIMIT || !value.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(Failure::Invalid);
    }
    Ok(())
}

pub struct FileKeyVault {
    root: PathBuf,
    mounts: Vec<KeyMount>,
    cipher: Cipher,
}

/// Prefix of the temporary file that `load_or_create_key` writes.
const KEY_LEFTOVER: &str = ".tmp-key-";

/// The vault key beside the database, used when the configuration names no other file.
pub(crate) fn default_key_file(database: &Path) -> PathBuf {
    parent_of(database).join("plugin-vault.key")
}

/// True for `<sha256>-<sha256>`, the only names that `FileKeyVault::file` makes.
fn is_record_name(path: &Path) -> bool {
    let hash = |part: &str| part.len() == 64 && part.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    path.file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.split_once('-'))
        .is_some_and(|(package, secret)| hash(package) && hash(secret))
}

/// The file name is the hash of the package and the secret, so a record opens only in its own place.
fn record_context(path: &Path) -> Vec<u8> {
    let mut context = b"linchpin-plugin-key-v1\0".to_vec();
    context.extend_from_slice(path.file_name().unwrap_or_default().as_encoded_bytes());
    context
}

impl FileKeyVault {
    /// Loads the vault key, or makes it on the first start. The caller holds the state lock.
    pub(crate) fn open(root: PathBuf, mounts: Vec<KeyMount>, key_file: &Path) -> Outcome<Self> {
        let folder = parent_of(key_file);
        // The cleanup below must never match the key itself.
        if key_file.file_name().is_none_or(|name| name.as_encoded_bytes().starts_with(KEY_LEFTOVER.as_bytes())) {
            return Err(Failure::Invalid);
        }
        remove_leftovers(folder, KEY_LEFTOVER).map_err(|_| Failure::Unavailable)?;
        let key = load_or_create_key(key_file, folder).map_err(|error| {
            eprintln!("plugin vault key: {error}");
            Failure::Unavailable
        })?;
        Ok(Self { root, mounts, cipher: Cipher::new(&key) })
    }

    /// The saved value. `None` if there is none, or if the vault key does not open it: the administrator then
    /// saves the plugin key again.
    fn read(&self, path: &Path) -> Outcome<Option<String>> {
        if !has_content(path)? {
            return Ok(None);
        }
        let opened = read_capped(path, RECORD_LIMIT).and_then(|record| self.cipher.open(&record, &record_context(path)));
        match opened {
            Ok(value) => Ok(String::from_utf8(value.to_vec()).ok()),
            Err(StoreError::NotFound | StoreError::Corrupt | StoreError::TooLarge) => Ok(None),
            Err(_) => Err(Failure::Unavailable),
        }
    }

    fn write(&self, path: &PathBuf, value: &str) -> Outcome<()> {
        let record = self.cipher.seal(value.as_bytes(), &record_context(path)).map_err(|_| Failure::Unavailable)?;
        write_atomic(path, &record)
    }

    /// Removes keys that an earlier version saved as plain text, and reports records that do not open.
    /// Plain text is never accepted: a person who can write here but does not have the vault key could replace a key.
    pub(crate) fn check_records(&self) -> Outcome<()> {
        for path in self.entries()? {
            // The folder can be a link to a folder with other files, so only names that this vault writes count.
            if !is_record_name(&path) || path.is_dir() || !has_content(&path)? {
                continue;
            }
            let mut first = [0u8];
            fs::File::open(&path).and_then(|mut file| file.read_exact(&mut first)).map_err(|_| Failure::Unavailable)?;
            if first != [SEALED] {
                remove_file(&path)?;
                eprintln!("a plugin key that was not encrypted was removed: save the plugin key again");
            } else if self.read(&path)?.is_none() {
                eprintln!("a saved plugin key does not open with the vault key: save the plugin key again");
            }
        }
        Ok(())
    }

    pub(crate) fn legalx_key(&self) -> Outcome<Option<linchpin_auth_client::Secret>> {
        Ok(self
            .read(&self.file(crate::LEGALX, MOUNT_SECRET))?
            .filter(|key| crate::valid_firm_key(key))
            .map(linchpin_auth_client::Secret::from_string))
    }

    fn file(&self, package: &str, secret: &str) -> PathBuf {
        self.root.join(format!("{}-{}", sha256_hex(package.as_bytes()), sha256_hex(secret.as_bytes())))
    }
    /// The packages that have a folder for their key.
    pub(crate) fn mounted_packages(&self) -> impl Iterator<Item = &str> {
        self.mounts.iter().map(|mount| mount.package.as_str())
    }
    fn mount(&self, package: &str) -> Option<&KeyMount> {
        self.mounts.iter().find(|mount| mount.package == package)
    }
    fn project(&self, package: &str, value: &str) -> Outcome<()> {
        if let Some(mount) = self.mount(package) {
            ensure_dir(&mount.folder)?;
            write_atomic(&mount.path(), value.as_bytes())?;
        }
        Ok(())
    }
    pub(crate) fn unproject(&self, package: &str) -> Outcome<()> {
        if let Some(path) = self.mount(package).map(KeyMount::path) {
            remove_file(&path)?;
            remove_file(&path.with_extension("tmp"))?;
        }
        Ok(())
    }

    pub(crate) fn cleanup_tmp(&self) -> Outcome<()> {
        for path in self.entries()? {
            if path.extension().is_some_and(|extension| extension == "tmp") {
                remove_file(&path)?;
            }
        }
        for mount in &self.mounts {
            remove_file(&mount.path().with_extension("tmp"))?;
        }
        Ok(())
    }

    fn entries(&self) -> Outcome<Vec<PathBuf>> {
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(_) => return Err(Failure::Unavailable),
        };
        entries.map(|entry| entry.map(|entry| entry.path()).map_err(|_| Failure::Unavailable)).collect()
    }

    /// A saved key that this manifest does not declare.
    pub(crate) fn has_undeclared(&self, package: &str, manifest: &linchpin_plugin_contract::Manifest) -> Outcome<bool> {
        let declared: Vec<PathBuf> = secret_ids(manifest).iter().map(|(id, _)| self.file(package, id)).collect();
        for path in self.package_files(package)? {
            if !declared.contains(&path.with_extension("")) && has_content(&path)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Matches the package hash; package input is never followed as a path.
    fn package_files(&self, package: &str) -> Outcome<Vec<PathBuf>> {
        let prefix = format!("{}-", sha256_hex(package.as_bytes()));
        let mut files = self.entries()?;
        files.retain(|path| path.file_name().is_some_and(|name| name.to_string_lossy().starts_with(&prefix)));
        Ok(files)
    }
}

impl FileKeyVault {
    pub(crate) fn set(&self, package: &str, secret: &str, value: &str) -> Outcome<()> {
        validate_value(value)?;
        // Project before the vault write: a failed vault write leaves the
        // presence gate blocking dispatch, never a key that status hides.
        if secret == MOUNT_SECRET {
            self.project(package, value)?;
        }
        ensure_dir(&self.root)?;
        self.write(&self.file(package, secret), value)
    }
    /// Also true for a record that does not open, so that it can be deleted.
    pub(crate) fn has_file(&self, package: &str, secret: &str) -> Outcome<bool> {
        has_content(&self.file(package, secret))
    }
    /// True only for a key that can be used.
    pub(crate) fn has(&self, package: &str, secret: &str) -> Outcome<bool> {
        Ok(self.read(&self.file(package, secret))?.is_some())
    }
    pub(crate) fn delete(&self, package: &str, secret: &str) -> Outcome<()> {
        // Unproject first: a failed unproject must not leave a deleted key
        // live in the mount. Vault removal after it is retryable.
        if secret == MOUNT_SECRET {
            self.unproject(package)?;
        }
        let path = self.file(package, secret);
        remove_file(&path)?;
        remove_file(&path.with_extension("tmp"))
    }
    pub(crate) fn delete_package(&self, package: &str) -> Outcome<()> {
        self.unproject(package)?;
        for path in self.package_files(package)? {
            remove_file(&path)?;
        }
        if self.root.is_dir() { sync_dir(&self.root).map_err(|_| Failure::Unavailable) } else { Ok(()) }
    }
    pub(crate) fn project_existing(&self, package: &str) -> Outcome<()> {
        match self.read(&self.file(package, MOUNT_SECRET))? {
            Some(value) => self.project(package, &value),
            None => self.unproject(package),
        }
    }
}

pub fn secret_ids(manifest: &linchpin_plugin_contract::Manifest) -> Vec<(String, bool)> {
    let secrets = match manifest.backend() {
        linchpin_plugin_contract::Backend::Existing { secrets } => secrets,
        linchpin_plugin_contract::Backend::Container { secrets, .. } => secrets,
    };
    secrets.iter().map(|s| (s.id.clone(), s.required)).collect()
}
