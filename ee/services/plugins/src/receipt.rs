//! The Runtime's on-disk LM1 receipt. No grant or verification result is cached.
use crate::{Failure, Outcome, WIRE_LIMIT};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use linchpin_auth_client::entitlement::{ModuleGrant, ModuleId, Validity, verify_module};
use std::{
    collections::BTreeMap,
    fs::{File, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReceiptState {
    Current,
    Expired,
    Missing,
    Unverifiable,
}

pub struct ReceiptFile {
    path: PathBuf,
    deployment: String,
    keys: BTreeMap<String, [u8; 32]>,
    module: ModuleId,
}

impl ReceiptFile {
    pub fn new(path: PathBuf, deployment: String, keys: BTreeMap<String, [u8; 32]>) -> Self {
        Self::with_module(path, deployment, keys, ModuleId::ExternalPlugins)
    }

    pub fn with_module(path: PathBuf, deployment: String, keys: BTreeMap<String, [u8; 32]>, module: ModuleId) -> Self {
        Self { path, deployment, keys, module }
    }

    pub(crate) fn module(&self) -> ModuleId {
        self.module
    }

    fn folder(&self) -> &Path {
        self.path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."))
    }

    /// Only this service's user can read the file, and it is not a link.
    fn owner_only(&self) -> bool {
        let Ok(file) = std::fs::symlink_metadata(&self.path) else { return false };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.is_file() && file.permissions().mode() & 0o077 == 0
        }
        #[cfg(not(unix))]
        file.is_file()
    }

    fn verify(&self, raw: &str) -> Outcome<ModuleGrant> {
        verify_module(raw, &self.deployment, chrono::Utc::now().timestamp(), |id| self.keys.get(id).copied()).map_err(|_| Failure::Invalid)
    }

    /// Only an absent file is missing. Other I/O errors block replacement too.
    fn read(&self) -> Outcome<Option<Vec<u8>>> {
        let file = match File::open(&self.path) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(Failure::Unavailable),
        };
        let mut raw = Vec::new();
        file.take(WIRE_LIMIT as u64 + 1).read_to_end(&mut raw).map_err(|_| Failure::Unavailable)?;
        Ok(Some(raw))
    }

    pub fn state(&self) -> ReceiptState {
        self.state_and_expiry().0
    }

    /// The state, and the expiry time of a receipt that verifies.
    pub fn state_and_expiry(&self) -> (ReceiptState, Option<i64>) {
        let raw = match self.read() {
            Err(_) => return (ReceiptState::Unverifiable, None),
            Ok(None) => return (ReceiptState::Missing, None),
            Ok(Some(raw)) => raw,
        };
        let grant = std::str::from_utf8(&raw).ok().and_then(|text| self.verify(text.trim()).ok());
        match grant.filter(|grant| grant.module == self.module) {
            None => (ReceiptState::Unverifiable, None),
            Some(grant) if grant.validity == Validity::Current => (ReceiptState::Current, Some(grant.expires_at)),
            Some(grant) => (ReceiptState::Expired, Some(grant.expires_at)),
        }
    }

    pub fn require_active(&self) -> Outcome<()> {
        match self.state() {
            ReceiptState::Current => Ok(()),
            ReceiptState::Missing => Err(Failure::NotActivated),
            ReceiptState::Expired => Err(Failure::Inactive),
            ReceiptState::Unverifiable => Err(Failure::Unavailable),
        }
    }

    pub fn install(&self, raw: &str) -> Outcome<()> {
        // Lock the folder, so that another service process that uses this file also waits.
        let folder = File::open(self.folder()).map_err(|_| Failure::Unavailable)?;
        folder.lock().map_err(|_| Failure::Unavailable)?;
        let grant = self.verify(raw)?;
        if grant.module != self.module || grant.validity != Validity::Current {
            return Err(Failure::Invalid);
        }
        if let Some(installed) = self.read()?
            && let Ok(text) = std::str::from_utf8(&installed)
            // An operator's file can end with a newline. That is still the same receipt.
            && let text = text.trim()
            && let Ok(old) = self.verify(text)
        {
            if old.module != self.module {
                return Err(Failure::Invalid);
            }
            if grant.revision < old.revision || (grant.revision == old.revision && raw != text) {
                return Err(Failure::Rejected);
            }
            if grant.revision == old.revision && self.owner_only() {
                // An earlier install can have failed after the rename, before the folder was synced.
                return File::open(&self.path).and_then(|file| file.sync_all()).and_then(|()| folder.sync_all()).map_err(|_| Failure::Unavailable);
            }
        }
        self.replace(raw.as_bytes(), &folder).map_err(|_| Failure::Unavailable)
    }

    fn replace(&self, raw: &[u8], folder: &File) -> std::io::Result<()> {
        let parent = self.folder();
        let name = self.path.file_name().ok_or_else(|| std::io::Error::other("receipt path has no filename"))?;
        let mut prefix = name.to_os_string();
        prefix.push(".install-");
        // Only our reserved, random file names are leftovers. Never follow a link.
        for entry in std::fs::read_dir(parent)? {
            let entry = entry?;
            if let Some(suffix) = entry.file_name().as_encoded_bytes().strip_prefix(prefix.as_encoded_bytes())
                && suffix.len() == 32
                && suffix.iter().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                && !entry.file_type()?.is_dir()
            {
                std::fs::remove_file(entry.path())?;
            }
        }
        // Random, create-new names cannot be blocked by a file left by a crash.
        let mut random = [0; 24];
        getrandom::fill(&mut random).map_err(|_| std::io::Error::other("random source unavailable"))?;
        let mut name = prefix;
        name.push(URL_SAFE_NO_PAD.encode(random));
        let temporary = parent.join(name);
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
        let temporary = Temporary(temporary);
        file.write_all(raw)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temporary.0, &self.path)?;
        folder.sync_all()
    }
}

/// Remove only the file created by this attempt, including on a write failure.
struct Temporary(PathBuf);
impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
