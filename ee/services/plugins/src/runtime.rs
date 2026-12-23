//! Production Auth, LM1 and HTTPS backend boundaries.
use crate::{Boundary, Failure, Outcome, WIRE_LIMIT};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use linchpin_auth_client::{
    Secret, Server, Trust,
    admission::{AdmissionError, Phase, PluginAdmission, PluginOperation},
    entitlement::{ModuleId, Validity, valid_installation_id, verify_module},
};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs::File,
    io::{ErrorKind, Read},
    net::SocketAddr,
    path::{Path, PathBuf},
    time::Duration,
};
use url::Url;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub listen: SocketAddr,
    pub database: PathBuf,
    auth_origin: String,
    auth_ca_file: Option<PathBuf>,
    auth_installation_id: String,
    product_installation_id: String,
    management_credential_file: PathBuf,
    staff_credential_file: PathBuf,
    deployment_id: String,
    receipt_file: PathBuf,
    receipt_keys: BTreeMap<String, String>,
    backends: BTreeMap<String, BackendConfig>,
    /// Operator-owned directory bind-mounted read-only into only the
    /// operator-started CanLII container. The plugin service projects
    /// `firm.canlii`/`api_key` there; nothing else is projected.
    #[serde(default)]
    pub canlii_key_mount: Option<PathBuf>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BackendConfig {
    destination: String,
    credential_file: PathBuf,
}

pub struct Runtime {
    auth: PluginAdmission,
    deployment_id: String,
    receipt_file: PathBuf,
    receipt_keys: BTreeMap<String, [u8; 32]>,
    backends: BTreeMap<String, BackendConfig>,
    http: ureq::Agent,
}

/// Lets one process at a time use the key files and their database. Take it before
/// opening the service: startup copies a key, and a second process could copy an old one.
/// The locks are in the vault and mount folders, so every path to them finds the same lock.
/// They end when the returned files close.
pub fn lock_state(database: &Path, mount: Option<&Path>) -> Outcome<Vec<File>> {
    let vault = crate::vault::root_for(database)?;
    [Some(vault.as_path()), mount]
        .into_iter()
        .flatten()
        .map(|folder| {
            crate::vault::create_dir(folder)?;
            let file =
                File::options().create(true).write(true).truncate(false).open(folder.join("service.lock")).map_err(|_| Failure::Unavailable)?;
            file.try_lock().map_err(|_| Failure::Unavailable)?;
            Ok(file)
        })
        .collect()
}

impl Config {
    pub fn read(path: &Path) -> Outcome<Self> {
        serde_json::from_str(&read_text(path, WIRE_LIMIT)?).map_err(|_| Failure::Invalid)
    }
}

impl Runtime {
    pub fn new(config: Config) -> Outcome<Self> {
        if !config.listen.ip().is_loopback()
            || !valid_installation_id(&config.deployment_id)
            || config.receipt_keys.is_empty()
            || !config.backends.values().all(|backend| approved_url(&backend.destination).is_some())
        {
            return Err(Failure::Invalid);
        }
        let trust = match config.auth_ca_file {
            Some(path) => Trust::private_roots(read_text(&path, WIRE_LIMIT)?.into_bytes()).map_err(|_| Failure::Invalid)?,
            None => Trust::Platform,
        };
        let auth = PluginAdmission::new(
            Server::parse(&config.auth_origin).map_err(|_| Failure::Invalid)?,
            &trust,
            credential(&config.management_credential_file)?,
            credential(&config.staff_credential_file)?,
            config.auth_installation_id,
            config.product_installation_id,
        )
        .map_err(|_| Failure::Invalid)?;
        let receipt_keys = config
            .receipt_keys
            .into_iter()
            .map(|(id, encoded)| {
                let key = URL_SAFE_NO_PAD.decode(encoded).map_err(|_| Failure::Invalid)?;
                Ok((id, key.try_into().map_err(|_| Failure::Invalid)?))
            })
            .collect::<Outcome<_>>()?;
        let http = ureq::Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .https_only(true)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(10)))
            .build()
            .into();
        Ok(Self { auth, deployment_id: config.deployment_id, receipt_file: config.receipt_file, receipt_keys, backends: config.backends, http })
    }

    fn backend(&self, package: &str) -> Outcome<&BackendConfig> {
        self.backends.get(package).ok_or(Failure::NotReady)
    }
}

impl Boundary for Runtime {
    fn authenticate(&self, bearer: &str, operation: PluginOperation, phase: Phase) -> Outcome<String> {
        self.auth.check(bearer, operation, phase).map_err(|error| match error {
            AdmissionError::Denied => Failure::Denied,
            AdmissionError::Unavailable => Failure::Unavailable,
        })
    }

    fn require_active_module(&self) -> Outcome<()> {
        let raw = read_text(&self.receipt_file, WIRE_LIMIT)?;
        let grant = verify_module(raw.trim(), &self.deployment_id, chrono::Utc::now().timestamp(), |key| self.receipt_keys.get(key).copied())
            .map_err(|_| Failure::Unavailable)?;
        if grant.module == ModuleId::ExternalPlugins && grant.validity == Validity::Current { Ok(()) } else { Err(Failure::Inactive) }
    }

    fn destination(&self, package: &str) -> Option<&str> {
        self.backends.get(package).map(|backend| backend.destination.as_str())
    }

    fn healthy(&self, package: &str) -> Outcome<()> {
        let backend = self.backend(package)?;
        let mut url = approved_url(&backend.destination).ok_or(Failure::NotReady)?;
        url.set_path("/healthz");
        let token = credential(&backend.credential_file)?;
        let result =
            self.http.get(url.as_str()).header("authorization", format!("Bearer {}", token.expose())).call().map_err(|_| Failure::Unavailable)?;
        if result.status().as_u16() == 204 { Ok(()) } else { Err(Failure::NotReady) }
    }

    fn post(&self, package: &str, raw: &[u8]) -> Outcome<(u16, Vec<u8>)> {
        let backend = self.backend(package)?;
        let token = credential(&backend.credential_file)?;
        let mut reply = self
            .http
            .post(&backend.destination)
            .config()
            .timeout_global(Some(Duration::from_secs(25)))
            .build()
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {}", token.expose()))
            .send(raw)
            .map_err(|_| Failure::Unavailable)?;
        if !reply
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.split(';').next().is_some_and(|kind| kind.trim().eq_ignore_ascii_case("application/json")))
        {
            return Err(Failure::Unavailable);
        }
        let status = reply.status().as_u16();
        let body = reply.body_mut().with_config().limit(WIRE_LIMIT as u64 + 1).read_to_vec().map_err(|_| Failure::Unavailable)?;
        if body.len() > WIRE_LIMIT {
            return Err(Failure::Unavailable);
        }
        Ok((status, body))
    }
}

fn approved_url(raw: &str) -> Option<Url> {
    let url = Url::parse(raw).ok()?;
    (url.scheme() == "https"
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none())
    .then_some(url)
}

fn read_text(path: &Path, limit: usize) -> Outcome<String> {
    let file = File::open(path).map_err(|e| if e.kind() == ErrorKind::NotFound { Failure::Inactive } else { Failure::Unavailable })?;
    let mut raw = String::new();
    file.take(limit as u64 + 1).read_to_string(&mut raw).map_err(|_| Failure::Unavailable)?;
    if raw.len() > limit { Err(Failure::Unavailable) } else { Ok(raw) }
}

fn credential(path: &Path) -> Outcome<Secret> {
    let mut raw = read_text(path, 4096)?;
    raw.truncate(raw.trim_end_matches(['\r', '\n']).len());
    if raw.is_empty() || !raw.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(Failure::Invalid);
    }
    Ok(Secret::from_string(raw))
}
