//! The JSON config file. Every value is checked before the service opens its store.

use std::fmt;
use std::fs::File;
use std::io::Read as _;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use linchpin_auth_client::admission::DraftAdmission;
use linchpin_auth_client::{Secret, Server, Trust};
use linchpin_draft_contract::firm::TrustedKey;
use serde::Deserialize;

use crate::access::PluginService;
use crate::assistant::{Client, valid_uuid};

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
    /// The public keys that may sign a firm template. Without one, no template is accepted.
    #[serde(default)]
    template_keys: Vec<PublicKey>,
    template_assistant: Option<AssistantConfig>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AssistantConfig {
    origin: String,
    deployment_id: String,
    credential_file: PathBuf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PublicKey {
    id: String,
    /// 32 bytes, base64url without padding.
    public_key: String,
}

/// The key of the synthetic fixtures. Its private half is public, so a service never trusts it.
const FIXTURE_KEY: &str = "diFE10_aMY4-l-l4RqueRKjzoYjNttAroQA1Td24fRM";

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

    pub fn template_keys(&self) -> Result<Vec<TrustedKey>, ConfigError> {
        let key = |k: &PublicKey| {
            let bytes = URL_SAFE_NO_PAD.decode(&k.public_key).ok().filter(|_| k.public_key != FIXTURE_KEY)?;
            Some(TrustedKey { id: k.id.clone(), key: bytes.try_into().ok()? })
        };
        self.template_keys.iter().map(|k| key(k).ok_or(ConfigError("template_keys"))).collect()
    }

    pub fn template_assistant(&self) -> Result<Option<Client>, ConfigError> {
        let Some(config) = &self.template_assistant else { return Ok(None) };
        let server = Server::parse(&config.origin).map_err(|_| ConfigError("template_assistant origin"))?;
        if !valid_uuid(&config.deployment_id) {
            return Err(ConfigError("template_assistant deployment_id"));
        }
        let mut raw = read_text(&config.credential_file, 4096).ok_or(ConfigError("template_assistant credential_file"))?;
        raw.truncate(raw.trim_end_matches(['\r', '\n']).len());
        if URL_SAFE_NO_PAD.decode(&raw).ok().is_none_or(|bytes| bytes.len() != 32) {
            return Err(ConfigError("template_assistant credential_file"));
        }
        Ok(Some(Client::new(server, config.deployment_id.clone(), Secret::from_string(raw))))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_of_the_test_fixtures_is_never_trusted() {
        let config = |public_key: &str| -> Config {
            serde_json::from_value(serde_json::json!({
                "listen": "127.0.0.1:1", "state_dir": "/x", "auth_origin": "x", "auth_installation_id": "x",
                "product_installation_id": "x", "auth_credential_file": "/x", "plugins_origin": "x",
                "plugins_credential_file": "/x", "template_keys": [{"id": "k", "public_key": public_key}],
            }))
            .unwrap()
        };
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../../../../linchpin/contracts/draft/fixtures/firm-template/test-key.json")).unwrap();
        assert!(config(fixture["public_key"].as_str().unwrap()).template_keys().is_err());
        assert_eq!(config(&URL_SAFE_NO_PAD.encode([3; 32])).template_keys().unwrap().len(), 1);
    }
}
