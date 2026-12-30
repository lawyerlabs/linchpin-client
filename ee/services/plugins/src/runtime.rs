//! Production Auth, LM1 and HTTPS backend boundaries.
use crate::{Boundary, Failure, Outcome, WIRE_LIMIT, vault::KeyMount};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use linchpin_auth_client::{
    Secret, Server, Trust,
    admission::{AdmissionError, Phase, PluginAdmission, PluginOperation},
    entitlement::{ModuleId, valid_installation_id},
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
    pub draft: Option<DraftConfig>,
    #[serde(default)]
    assistant: Option<AssistantConfig>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DraftConfig {
    pub receipt_file: PathBuf,
    pub manifest_file: PathBuf,
    pub signature_file: PathBuf,
    pub access_credential_file: PathBuf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AssistantConfig {
    manifest_file: PathBuf,
    signature_file: PathBuf,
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
    receipt: crate::receipt::ReceiptFile,
    draft_receipt: Option<crate::receipt::ReceiptFile>,
    draft_shipped: Option<(Vec<u8>, [u8; 64])>,
    assistant_shipped: Option<(Vec<u8>, [u8; 64])>,
    draft_credential: Option<[u8; 32]>,
    draft_available: bool,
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
            || !config.backends.values().all(|backend| approved_url(&backend.destination).is_some())
            // A wrong package ID would leave the backend without a key.
            || !config.key_mounts.keys().all(|package| config.backends.contains_key(package))
        {
            return Err(Failure::Invalid);
        }
        let draft_loaded = config.draft.as_ref().map(|draft| load_draft(draft, &config));
        let (draft_shipped, draft_credential, draft_available) = match &draft_loaded {
            Some(l) => (l.shipped.clone(), l.credential, l.available),
            None => (None, None, false),
        };
        let assistant_shipped = config.assistant.as_ref().and_then(|assistant| load_shipped(&assistant.manifest_file, &assistant.signature_file));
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
            .collect::<Outcome<BTreeMap<String, [u8; 32]>>>()?;
        let backends = config
            .backends
            .into_iter()
            .map(|(package, backend)| {
                let http = agent(backend.ca_file.as_deref())?;
                Ok((package, Backend { destination: backend.destination, credential_file: backend.credential_file, http }))
            })
            .collect::<Outcome<_>>()?;
        let draft_receipt = match draft_loaded {
            Some(l) => {
                Some(crate::receipt::ReceiptFile::with_module(l.receipt_file, config.deployment_id.clone(), receipt_keys.clone(), ModuleId::Draft))
            }
            None => None,
        };
        Ok(Self {
            auth,
            receipt: crate::receipt::ReceiptFile::new(config.receipt_file, config.deployment_id, receipt_keys),
            draft_receipt,
            draft_shipped,
            assistant_shipped,
            draft_credential,
            draft_available,
            backends,
        })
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
            ModuleId::Draft => self.draft_receipt.as_ref().map(|r| r.require_active()).unwrap_or(Err(Failure::NotActivated)),
            _ => self.receipt.require_active(),
        }
    }

    fn install_receipt(&self, module: ModuleId, receipt: &str) -> Outcome<()> {
        match module {
            ModuleId::Draft => self.draft_receipt.as_ref().map(|r| r.install(receipt)).unwrap_or(Err(Failure::Unavailable)),
            _ => self.receipt.install(receipt),
        }
    }

    fn draft_shipped(&self) -> Option<(Vec<u8>, [u8; 64])> {
        self.draft_shipped.clone()
    }
    fn assistant_shipped(&self) -> Option<(Vec<u8>, [u8; 64])> {
        self.assistant_shipped.clone()
    }
    fn draft_configured(&self) -> bool {
        self.draft_receipt.is_some()
    }
    fn draft_available(&self) -> bool {
        self.draft_receipt.is_some() && self.draft_available
    }
    fn draft_receipt_state(&self) -> crate::receipt::ReceiptState {
        self.draft_receipt.as_ref().map(|r| r.state()).unwrap_or(crate::receipt::ReceiptState::Missing)
    }
    fn draft_access_credential(&self) -> Option<[u8; 32]> {
        self.draft_credential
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
            backend.http.get(url.as_str()).header("authorization", format!("Bearer {}", token.expose())).call().map_err(|_| Failure::Unavailable)?;
        if result.status().as_u16() == 204 { Ok(()) } else { Err(Failure::NotReady) }
    }

    fn post(&self, package: &str, raw: &[u8]) -> Outcome<(u16, Vec<u8>)> {
        let backend = self.backend(package)?;
        let token = credential(&backend.credential_file)?;
        let mut reply = backend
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

/// Invalid shipped bytes mean Draft is unavailable, not a startup failure.
fn load_shipped(manifest_file: &Path, signature_file: &Path) -> Option<(Vec<u8>, [u8; 64])> {
    let mut manifest = Vec::new();
    File::open(manifest_file).ok()?.take(32 * 1024 + 1).read_to_end(&mut manifest).ok()?;
    if manifest.len() > 32 * 1024 {
        return None;
    }
    let signature = URL_SAFE_NO_PAD.decode(read_text(signature_file, 4096).ok()?).ok()?;
    Some((manifest, signature.try_into().ok()?))
}

struct DraftLoaded {
    receipt_file: PathBuf,
    shipped: Option<(Vec<u8>, [u8; 64])>,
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

/// Draft faults make Draft configured-but-unavailable; they never fail startup.
/// Each fault logs one fixed phrase: no paths, contents or secrets.
fn load_draft(draft: &DraftConfig, config: &Config) -> DraftLoaded {
    let mut available = true;
    if same_file(&draft.receipt_file, &config.receipt_file) {
        available = false;
        eprintln!("draft unavailable: receipt path is also used by External Plugins");
    }
    let credential = match read_hex_credential(&draft.access_credential_file) {
        Ok(c) => Some(c),
        Err(_) => {
            available = false;
            eprintln!("draft unavailable: access credential file missing or malformed");
            None
        }
    };
    if let Some(c) = credential {
        let mut others = vec![config.management_credential_file.clone(), config.staff_credential_file.clone()];
        others.extend(config.backends.values().map(|b| b.credential_file.clone()));
        if others.iter().any(|p| same_file(p, &draft.access_credential_file))
            || others.iter().filter_map(|p| read_hex_credential(p).ok()).any(|o| o == c)
        {
            available = false;
            eprintln!("draft unavailable: access credential is also used elsewhere");
        }
    }
    let shipped = load_shipped(&draft.manifest_file, &draft.signature_file);
    if shipped.is_none() {
        available = false;
        eprintln!("draft unavailable: manifest or signature not valid");
    }
    DraftLoaded { receipt_file: draft.receipt_file.clone(), shipped, credential: if available { credential } else { None }, available }
}
