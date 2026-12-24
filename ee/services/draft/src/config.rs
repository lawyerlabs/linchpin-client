//! The JSON config file. Every value is checked before the service opens its store.

use std::fmt;
use std::fs::File;
use std::io::Read as _;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use linchpin_auth_client::admission::DraftAdmission;
use linchpin_auth_client::{Secret, Server, Trust};
use serde::Deserialize;

use crate::access::PluginService;

const CONFIG_LIMIT: u64 = 64 * 1024;
const CA_LIMIT: u64 = 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub listen: SocketAddr,
    pub state_dir: PathBuf,
    auth_origin: String,
    auth_ca_file: Option<PathBuf>,
    auth_installation_id: String,
    pub product_installation_id: String,
    /// The service credential for Auth, bound to `linchpin:draft:staff`.
    auth_credential_file: PathBuf,
    /// `http://` and a loopback IP address with a port.
    plugins_origin: String,
    /// The `access_credential_file` of the plugin service.
    plugins_credential_file: PathBuf,
}

/// Names the setting that is wrong. Never its value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConfigError(pub &'static str);

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "config: {}", self.0)
    }
}
impl std::error::Error for ConfigError {}

impl Config {
    pub fn read(path: &Path) -> Result<Self, ConfigError> {
        let raw = read_text(path, CONFIG_LIMIT).ok_or(ConfigError("the file cannot be read"))?;
        let config: Self = serde_json::from_str(&raw).map_err(|_| ConfigError("the file is not valid"))?;
        if !config.listen.ip().is_loopback() {
            return Err(ConfigError("listen is not a loopback address"));
        }
        if !loopback_origin(&config.plugins_origin) {
            return Err(ConfigError("plugins_origin is not a loopback origin"));
        }
        Ok(config)
    }

    pub fn auth(&self) -> Result<DraftAdmission, ConfigError> {
        let trust = match &self.auth_ca_file {
            Some(path) => Trust::private_roots(read_text(path, CA_LIMIT).ok_or(ConfigError("auth_ca_file"))?.into_bytes())
                .map_err(|_| ConfigError("auth_ca_file"))?,
            None => Trust::Platform,
        };
        DraftAdmission::new(
            Server::parse(&self.auth_origin).map_err(|_| ConfigError("auth_origin"))?,
            &trust,
            credential(&self.auth_credential_file).ok_or(ConfigError("auth_credential_file"))?,
            self.auth_installation_id.clone(),
            self.product_installation_id.clone(),
        )
        .map_err(|_| ConfigError("auth settings"))
    }

    pub fn plugins(&self) -> Result<PluginService, ConfigError> {
        let secret = credential(&self.plugins_credential_file).ok_or(ConfigError("plugins_credential_file"))?;
        Ok(PluginService::new(&self.plugins_origin, secret))
    }
}

fn loopback_origin(origin: &str) -> bool {
    // `SocketAddr` parses only literal IP addresses, so a host name is refused here.
    origin
        .strip_prefix("http://")
        .map(|authority| authority.strip_suffix('/').unwrap_or(authority))
        .and_then(|authority| authority.parse::<SocketAddr>().ok())
        .is_some_and(|address| address.ip().is_loopback())
}

fn read_text(path: &Path, limit: u64) -> Option<String> {
    let mut raw = String::new();
    File::open(path).ok()?.take(limit + 1).read_to_string(&mut raw).ok()?;
    (raw.len() as u64 <= limit).then_some(raw)
}

fn credential(path: &Path) -> Option<Secret> {
    let mut raw = read_text(path, 4096)?;
    raw.truncate(raw.trim_end_matches(['\r', '\n']).len());
    is_hex64(&raw).then(|| Secret::from_string(raw))
}

/// The form of every service credential and delegated staff token.
pub(crate) fn is_hex64(raw: &str) -> bool {
    raw.len() == 64 && raw.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}
