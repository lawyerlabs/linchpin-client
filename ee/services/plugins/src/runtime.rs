//! Production Auth, LM1 and HTTPS backend boundaries.
use crate::{AppState, Boundary, Failure, Outcome, WIRE_LIMIT, receipt::ReceiptFile, vault::KeyMount};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use linchpin_auth_client::{
    Secret, Server, Trust,
    admission::{AdmissionError, Phase, PluginAdmission, PluginOperation},
    entitlement::{ModuleId, valid_installation_id},
};
use linchpin_plugin_contract::app::AppPlugin;
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs::File,
    io::{ErrorKind, Read},
    net::SocketAddr,
    path::{Path, PathBuf},
    time::Duration,
};
use ureq::tls::{PemItem, RootCerts, TlsConfig, parse_pem};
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
    /// Without a key, the service starts and refuses each receipt.
    receipt_keys: BTreeMap<String, String>,
    #[serde(default)]
    hosted_legalx: bool,
    backends: BTreeMap<String, BackendConfig>,
    /// Operator-owned directory bind-mounted read-only into only the
    /// operator-started CanLII container. The plugin service projects
    /// `firm.canlii`/`api_key` there, in the file `canlii`; nothing else is projected.
    #[serde(default)]
    canlii_key_mount: Option<PathBuf>,
    /// The same for other packages: package ID to folder. The file is `api_key`.
    /// Each folder is for one package only.
    #[serde(default)]
    key_mounts: BTreeMap<String, PathBuf>,
    /// The key that encrypts saved plugin keys. The service makes it on the first start.
    /// Without this value, it is `plugin-vault.key` beside the database.
    #[serde(default)]
    pub vault_key_file: Option<PathBuf>,
    #[serde(default)]
    pub draft: Option<AppConfig>,
    #[serde(default)]
    pub finance: Option<AppConfig>,
    #[serde(default)]
    pub assistant: Option<AssistantConfig>,
    #[serde(default)]
    pub time: Option<AppConfig>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppConfig {
    pub receipt_file: PathBuf,
    pub manifest_file: PathBuf,
    pub signature_file: PathBuf,
    pub access_credential_file: PathBuf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssistantConfig {
    pub receipt_file: PathBuf,
    pub manifest_file: PathBuf,
    pub signature_file: PathBuf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BackendConfig {
    destination: String,
    credential_file: PathBuf,
    /// The CA of a backend in the same stack. Without it, only public CAs are trusted.
    #[serde(default)]
    ca_file: Option<PathBuf>,
}

pub struct Runtime {
    auth: PluginAdmission,
    receipt: ReceiptFile,
    apps: Vec<LoadedApp>,
    hosted_legalx: Option<ureq::Agent>,
    backends: BTreeMap<String, Backend>,
}

struct Backend {
    destination: String,
    credential_file: PathBuf,
    http: ureq::Agent,
}

/// Lets one process at a time use the key files and their database. Take it before
/// opening the service: startup copies a key, and a second process could copy an old one.
/// The locks are in the vault, mount and vault-key folders, so every path to them finds the same lock.
/// They end when the returned files close.
pub fn lock_state(database: &Path, mounts: &[KeyMount], key_file: Option<&Path>) -> Outcome<Vec<File>> {
    let vault = crate::vault::root_for(database)?;
    let key_folder = crate::vault::parent_of(key_file.unwrap_or(database));
    [vault.as_path(), key_folder]
        .into_iter()
        .chain(mounts.iter().map(|mount| mount.folder.as_path()))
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

    /// The folders that receive a plain-text key.
    pub fn key_mounts(&self) -> Vec<KeyMount> {
        let canlii = self.canlii_key_mount.iter().map(KeyMount::canlii);
        canlii.chain(self.key_mounts.iter().map(|(package, folder)| KeyMount::new(package, folder))).collect()
    }
}

impl Runtime {
    pub fn new(config: Config) -> Outcome<Self> {
        if !config.listen.ip().is_loopback()
            || !valid_installation_id(&config.deployment_id)
            || (config.hosted_legalx && config.backends.contains_key(crate::LEGALX))
            || config.backends.values().any(|b| b.destination == crate::LEGALX_URL)
            || !config.backends.values().all(|backend| approved_url(&backend.destination).is_some())
            // A wrong package ID would leave the backend without a key.
            || !config.key_mounts.keys().all(|package| config.backends.contains_key(package))
        {
            return Err(Failure::Invalid);
        }
        let receipt_keys = config
            .receipt_keys
            .iter()
            .map(|(id, encoded)| {
                let key = URL_SAFE_NO_PAD.decode(encoded).map_err(|_| Failure::Invalid)?;
                Ok((id.clone(), key.try_into().map_err(|_| Failure::Invalid)?))
            })
            .collect::<Outcome<BTreeMap<String, [u8; 32]>>>()?;
        // Before the config gives its parts away.
        let apps = AppPlugin::ALL.into_iter().filter_map(|app| load_app(app, &config, &receipt_keys)).collect();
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
        let backends = config
            .backends
            .into_iter()
            .map(|(package, backend)| {
                let http = agent(backend.ca_file.as_deref())?;
                Ok((package, Backend { destination: backend.destination, credential_file: backend.credential_file, http }))
            })
            .collect::<Outcome<_>>()?;
        let hosted_legalx = config.hosted_legalx.then(|| agent(None)).transpose()?;
        Ok(Self { hosted_legalx, auth, receipt: ReceiptFile::new(config.receipt_file, config.deployment_id, receipt_keys), apps, backends })
    }

    fn app_receipt(&self, module: ModuleId) -> Option<&ReceiptFile> {
        self.apps.iter().map(|loaded| &loaded.receipt).find(|receipt| receipt.module() == module)
    }

    fn backend(&self, package: &str) -> Outcome<&Backend> {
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

    fn require_active_module(&self, module: ModuleId) -> Outcome<()> {
        match module {
            ModuleId::ExternalPlugins => self.receipt.require_active(),
            _ => self.app_receipt(module).ok_or(Failure::NotActivated)?.require_active(),
        }
    }

    fn install_receipt(&self, module: ModuleId, receipt: &str) -> Outcome<()> {
        match module {
            ModuleId::ExternalPlugins => self.receipt.install(receipt),
            _ => self.app_receipt(module).ok_or(Failure::Unavailable)?.install(receipt),
        }
    }

    fn packaged_draft(&self) -> bool {
        self.apps.iter().any(|app| {
            app.app == AppPlugin::Draft
                && app.manifest_file == Path::new("/instance/app-packages/draft/manifest.json")
                && app.signature_file == Path::new("/instance/app-packages/draft/manifest.sig")
        })
    }

    fn app(&self, app: AppPlugin) -> Option<AppState> {
        let loaded = self.apps.iter().find(|loaded| loaded.app == app)?;
        let (receipt, expires_at) = loaded.receipt.state_and_expiry();
        Some(AppState {
            shipped: load_shipped(&loaded.manifest_file, &loaded.signature_file),
            available: loaded.available,
            receipt,
            expires_at,
            credential: loaded.credential,
        })
    }

    fn destination(&self, package: &str) -> Option<&str> {
        if package == crate::LEGALX && self.hosted_legalx.is_some() {
            return Some(crate::LEGALX_URL);
        }
        self.backends.get(package).map(|backend| backend.destination.as_str())
    }

    fn healthy(&self, package: &str) -> Outcome<()> {
        if package == crate::LEGALX
            && let Some(http) = &self.hosted_legalx
        {
            let reply = http.get("https://plugins.linchpinpractice.com/legalx/healthz").call().map_err(|_| Failure::Unavailable)?;
            return if reply.status().as_u16() == 200 { Ok(()) } else { Err(Failure::NotReady) };
        }
        let backend = self.backend(package)?;
        let mut url = approved_url(&backend.destination).ok_or(Failure::NotReady)?;
        url.set_path("/healthz");
        let token = credential(&backend.credential_file)?;
        let result =
            backend.http.get(url.as_str()).header("authorization", format!("Bearer {}", token.expose())).call().map_err(|_| Failure::Unavailable)?;
        if result.status().as_u16() == 204 { Ok(()) } else { Err(Failure::NotReady) }
    }

    fn post(&self, package: &str, raw: &[u8]) -> Outcome<(u16, Vec<u8>)> {
        let backend = self.backend(package)?;
        let token = credential(&backend.credential_file)?;
        send(&backend.http, &backend.destination, &token, raw)
    }

    fn post_legalx(&self, key: &Secret, raw: &[u8]) -> Outcome<(u16, Vec<u8>)> {
        send(self.hosted_legalx.as_ref().ok_or(Failure::NotReady)?, crate::LEGALX_URL, key, raw)
    }
}

fn send(http: &ureq::Agent, destination: &str, token: &Secret, raw: &[u8]) -> Outcome<(u16, Vec<u8>)> {
    let mut reply = http
        .post(destination)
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

/// With a CA file, the agent trusts only the CAs in it.
fn agent(ca_file: Option<&Path>) -> Outcome<ureq::Agent> {
    let mut tls = TlsConfig::builder();
    if let Some(path) = ca_file {
        let certificates = parse_pem(read_text(path, WIRE_LIMIT)?.as_bytes())
            .map(|item| match item {
                Ok(PemItem::Certificate(certificate)) => Ok(certificate),
                _ => Err(Failure::Invalid),
            })
            .collect::<Outcome<Vec<_>>>()?;
        if certificates.is_empty() {
            return Err(Failure::Invalid);
        }
        tls = tls.root_certs(RootCerts::new_with_certs(&certificates));
    }
    Ok(ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .https_only(true)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .tls_config(tls.build())
        .build()
        .into())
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

fn read_hex_credential(path: &Path) -> Outcome<[u8; 32]> {
    let mut raw = read_text(path, 4096)?;
    raw.truncate(raw.trim_end_matches(['\r', '\n']).len());
    if raw.len() != 64 || !raw.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(Failure::Invalid);
    }
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&raw[i * 2..i * 2 + 2], 16).map_err(|_| Failure::Invalid)?;
    }
    Ok(out)
}

/// Invalid bytes are the same as an absent manifest: the app does not open.
fn load_shipped(manifest_file: &Path, signature_file: &Path) -> Option<(Vec<u8>, [u8; 64])> {
    let mut manifest = Vec::new();
    File::open(manifest_file).ok()?.take(32 * 1024 + 1).read_to_end(&mut manifest).ok()?;
    if manifest.len() > 32 * 1024 {
        return None;
    }
    let signature = URL_SAFE_NO_PAD.decode(read_text(signature_file, 4096).ok()?).ok()?;
    Some((manifest, signature.try_into().ok()?))
}

struct LoadedApp {
    app: AppPlugin,
    receipt: ReceiptFile,
    /// `linchpin-stack` can replace these files while the service runs, so each use reads them.
    manifest_file: PathBuf,
    signature_file: PathBuf,
    credential: Option<[u8; 32]>,
    available: bool,
}

fn same_file(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    let key = |p: &Path| {
        // Follows a link to the file itself; a file that does not exist yet is compared by folder and name.
        if let Ok(file) = std::fs::canonicalize(p) {
            return file;
        }
        // An empty parent means the current directory, as ReceiptFile::folder does.
        let parent = p.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let parent = std::fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
        parent.join(p.file_name().unwrap_or_default())
    };
    key(a) == key(b)
}

/// Assistant is called by the staff gateway, so it has no service access credential.
fn load_assistant(config: &Config, receipt_keys: &BTreeMap<String, [u8; 32]>) -> Option<LoadedApp> {
    let own = config.assistant.as_ref()?;
    let available = [&config.receipt_file]
        .into_iter()
        .chain(config.draft.iter().chain(&config.finance).chain(&config.time).map(|app| &app.receipt_file))
        .all(|other| !same_file(&own.receipt_file, other));
    if !available {
        eprintln!("assistant unavailable: receipt path is also used by another module");
    }
    Some(LoadedApp {
        app: AppPlugin::Assistant,
        receipt: ReceiptFile::with_module(own.receipt_file.clone(), config.deployment_id.clone(), receipt_keys.clone(), ModuleId::Chat),
        manifest_file: own.manifest_file.clone(),
        signature_file: own.signature_file.clone(),
        credential: None,
        available,
    })
}

/// The faults of an app make it configured-but-unavailable; they never fail startup.
/// Each fault logs one fixed phrase: no paths, contents or secrets.
fn load_app(app: AppPlugin, config: &Config, receipt_keys: &BTreeMap<String, [u8; 32]>) -> Option<LoadedApp> {
    if app == AppPlugin::Assistant {
        return load_assistant(config, receipt_keys);
    }
    let settings = |app| match app {
        AppPlugin::Draft => config.draft.as_ref(),
        AppPlugin::Finance => config.finance.as_ref(),
        AppPlugin::Time => config.time.as_ref(),
        AppPlugin::Assistant => None,
    };
    let own = settings(app)?;
    let others: Vec<_> = AppPlugin::ALL.into_iter().filter(|other| *other != app).filter_map(settings).collect();
    let module = crate::Service::app_module(app);
    let mut available = true;
    let mut fault = |reason: &str| {
        available = false;
        eprintln!("{} unavailable: {reason}", app.name());
    };
    if same_file(&own.receipt_file, &config.receipt_file) {
        fault("receipt path is also used by External Plugins");
    }
    if others.iter().any(|other| same_file(&own.receipt_file, &other.receipt_file))
        || config.assistant.as_ref().is_some_and(|assistant| same_file(&own.receipt_file, &assistant.receipt_file))
    {
        fault("receipt path is also used by another app");
    }
    let credential = read_hex_credential(&own.access_credential_file).ok();
    match credential {
        None => fault("access credential file missing or malformed"),
        Some(credential) => {
            let mut files = vec![&config.management_credential_file, &config.staff_credential_file];
            files.extend(config.backends.values().map(|b| &b.credential_file));
            files.extend(others.iter().map(|other| &other.access_credential_file));
            if files.iter().any(|p| same_file(p, &own.access_credential_file))
                || files.iter().filter_map(|p| read_hex_credential(p).ok()).any(|o| o == credential)
            {
                fault("access credential is also used elsewhere");
            }
        }
    }
    if load_shipped(&own.manifest_file, &own.signature_file).is_none() {
        eprintln!("{} has no manifest on this server", app.name());
    }
    let receipt = ReceiptFile::with_module(own.receipt_file.clone(), config.deployment_id.clone(), receipt_keys.clone(), module);
    Some(LoadedApp {
        app,
        receipt,
        manifest_file: own.manifest_file.clone(),
        signature_file: own.signature_file.clone(),
        credential: credential.filter(|_| available),
        available,
    })
}
