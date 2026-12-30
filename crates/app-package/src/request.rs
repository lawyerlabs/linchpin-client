//! What the staff app and the installer of a firm's server say to each other. Each one writes one file
//! that the other one reads. The staff app downloads the packages and asks for an app. The installer has
//! no network. It trusts only the signature of a package, not the staff app.

use crate::{Package, PackageId, digest};
use serde::{Deserialize, Serialize};

/// In the download folder, beside the packages.
pub const REQUEST_FILE: &str = "request.json";
/// In the folder that only the installer writes.
pub const STATUS_FILE: &str = "status.json";
/// The installer writes its status at least this often, in seconds, when it waits.
pub const SEEN_EVERY: u64 = 15;
const MAX_BYTES: usize = 16 * 1024;

/// An administrator approved an app.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// A new value for each request, so that the installer does each one only once.
    pub id: String,
    pub app: String,
    /// The SHA-256 of the signed package file that the administrator approved.
    pub package: String,
    /// The same for the packages that the app needs. The installer adds only one that is in this list.
    pub needs: Vec<String>,
}

impl Request {
    pub fn read(raw: &[u8]) -> Option<(PackageId, Self)> {
        let request: Self = bounded(raw)?;
        let app = PackageId::ALL.into_iter().find(|app| app.name() == request.app)?;
        (digest(&request.id) && digest(&request.package) && request.needs.iter().all(|needed| digest(needed))).then_some((app, request))
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum State {
    #[default]
    Waiting,
    Installing,
    Installed,
    Failed,
}

/// What the installer did last, and what is installed.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct Status {
    /// The time of this status, in seconds since 1970.
    pub seen: u64,
    /// The last request that the installer accepted.
    pub request: Option<String>,
    pub state: State,
    /// Why the last request failed.
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub installed: Vec<Installed>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Installed {
    pub app: String,
    pub version: String,
    pub revision: u64,
}

impl From<&Package> for Installed {
    fn from(package: &Package) -> Self {
        Self { app: package.id.name().to_owned(), version: package.version.clone(), revision: package.revision }
    }
}

impl Status {
    pub fn read(raw: &[u8]) -> Option<Self> {
        bounded(raw)
    }

    /// The installer runs. During an installation it does not write, and an installation can be long.
    pub fn is_alive(&self, now: u64) -> bool {
        let limit = if self.state == State::Installing { 3600 } else { 4 * SEEN_EVERY };
        now.saturating_sub(self.seen) <= limit
    }

    pub fn installed(&self, app: PackageId) -> Option<&Installed> {
        self.installed.iter().find(|installed| installed.app == app.name())
    }
}

fn bounded<T: serde::de::DeserializeOwned>(raw: &[u8]) -> Option<T> {
    if raw.len() > MAX_BYTES { None } else { serde_json::from_slice(raw).ok() }
}
