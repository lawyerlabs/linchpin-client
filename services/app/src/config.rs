//! Runtime configuration loaded from a JSON file.
use std::net::SocketAddr;
use std::path::PathBuf;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Loopback socket address, e.g. `127.0.0.1:7000`.
    pub listen: SocketAddr,
    /// Private Auth HTTPS base URL, e.g. `https://auth.example.invalid`.
    pub auth_origin: String,
    /// Optional PEM trust anchors used only for HTTPS connections to Auth.
    #[serde(default)]
    pub auth_ca_file: Option<PathBuf>,
    /// Auth installation ID (`lpa_…`) this deployment is bound to.
    pub auth_installation_id: String,
    /// Audience registered for session delegation, e.g.
    /// `linchpin:app:session`.
    pub audience: String,
    /// Path to a file containing the 64-character hex service credential.
    pub service_credential_file: PathBuf,
    /// Expected `Host` header value, e.g. `firm.example.ts.net`.  Requests
    /// with any other host are rejected 421 (Misdirected Request) so the
    /// service never acts for the wrong firm.
    pub expected_hostname: String,

    /// Plan management configuration for Sign and Share.  Optional; plan
    /// routes show "not yet available" when absent (ADR 0014).
    #[serde(default)]
    pub plan: Option<PlanConfig>,

    /// Share in the browser (#279). Optional; `/app/share` keeps its
    /// "not available yet" frame when absent.
    #[serde(default)]
    pub share: Option<ShareConfig>,

    /// Sign in the browser (#278). Optional; `/app/sign` keeps its
    /// "not available yet" frame when absent.
    #[serde(default)]
    pub sign: Option<SignConfig>,

    /// Firm settings state directory. Absent: `sign.state_dir` when Sign is
    /// configured, otherwise firm settings are not configured. Present: the
    /// store opens here even without Sign.
    #[serde(default)]
    pub firm_settings: Option<FirmSettingsConfig>,

    #[serde(default)]
    pub capture: Option<CaptureConfig>,

    /// Annual licence delivery (#311). Optional; admin page says "not configured"
    /// when absent. Requires `plan` to also be configured.
    #[serde(default)]
    pub licence: Option<LicenceConfig>,

    /// Staff assistant (`answer-from-sources`). Optional; absent fails
    /// closed with `not_entitled` (ADR 0019).
    #[serde(default)]
    pub assistant: Option<AssistantConfig>,
    /// External Plugins management. Without it, the pages say that it is not configured.
    #[serde(default)]
    pub plugins: Option<PluginsConfig>,
    /// Draft in the browser (ADR 0026). Without it, the menu does not show Draft.
    #[serde(default)]
    pub draft: Option<DraftConfig>,
}

/// Browser Draft: the Draft service's loopback listener, its credential and the editor files.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DraftConfig {
    /// The Draft service, e.g. `http://127.0.0.1:8098`.
    pub origin: String,
    /// Path to the service credential for `linchpin:draft:staff`.
    pub credential_file: PathBuf,
    /// The editor bundle: the folder with `assets.json`.
    pub editor_dir: PathBuf,
}

/// Connection to the plugin service's loopback listener.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginsConfig {
    pub origin: String,
    /// Path to the service credential for `linchpin:plugins:management`.
    pub credential_file: PathBuf,
    /// Path to the service credential for `linchpin:plugins:staff`. Without it, staff do not see Plugins.
    #[serde(default)]
    pub staff_credential_file: Option<PathBuf>,
    /// The signed Linchpin plugin catalogue. Without it, administrators can upload plugins only.
    #[serde(default)]
    pub catalogue: Option<PluginCatalogueConfig>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginCatalogueConfig {
    pub url: String,
    /// Trusted public keys: key ID to the standard base64 of a 32-byte Ed25519 key.
    pub keys: std::collections::BTreeMap<String, String>,
}

/// Staff assistant configuration. `mock` serves the B2 contract mock
/// over synthetic sources only; `loopback` dispatches to the Go AI
/// workflow completion endpoint on a literal loopback address.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssistantConfig {
    #[serde(default)]
    pub mock: bool,
    #[serde(default)]
    pub loopback: Option<AssistantLoopbackConfig>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssistantLoopbackConfig {
    /// Loopback base URL of the firm-hosted local model runtime,
    /// e.g. `http://127.0.0.1:8096`.
    pub base_url: String,
    /// Model id served by that runtime, as approved for this firm.
    pub model: String,
}

/// Browser Share: the private staff listener, its credential and the module.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShareConfig {
    /// Share's private staff listener, e.g. `http://127.0.0.1:8095`.
    pub staff_origin: String,
    /// Path to the service credential bound to `linchpin:share:staff`.
    pub credential_file: PathBuf,
    /// Recipient site origin, e.g. `https://share.firm.example`.
    pub public_origin: String,
    /// Directory holding `share.js` and `share_bg.wasm`.
    pub module_dir: PathBuf,
}

/// Browser Sign: the page module and the firm-side draft store (ADR 0017).
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignConfig {
    /// Directory holding `sign.js` and `sign_bg.wasm`.
    pub module_dir: PathBuf,
    /// Directory for `draft.key` and encrypted draft files. Created if absent.
    pub state_dir: PathBuf,
    /// Hosted firm signing service HTTPS origin.
    pub firm_origin: Option<String>,
    /// Auth credential bound to `linchpin:sign:staff`.
    pub credential_file: Option<PathBuf>,
    /// Auth product installation receiving Sign staff decisions.
    pub installation_id: Option<String>,
    /// Without mail delivery, staff can save drafts but cannot Send.
    pub mail: Option<SignMailConfig>,
}

/// Firm settings state directory (`firm-settings.bin` and `firm.key`).
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FirmSettingsConfig {
    pub state_dir: PathBuf,
}

/// `{ "executable": "/abs/path" }` or `{ "smtp": { ... } }`, the same shape
/// as Auth `email_delivery` (#375).
pub use linchpin_sendmail::MailDelivery as SignMailConfig;

/// Annual licence delivery: activation by code and receipt fetch (#311).
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LicenceConfig {
    /// Licensing authority HTTPS base URL, e.g. `https://licence.example.invalid`.
    pub origin: String,
    /// UUID assigned to this deployment at registration.
    pub deployment_id: String,
    /// Path to the Setup-provisioned 32-byte random credential file (base64url
    /// no-pad). Startup refuses an absent file; it never creates or replaces it.
    pub credential_file: PathBuf,
}

/// Per-product plan management endpoints, used by #277 routes.
/// Each product needs its own service credential bound to its management
/// audience (`linchpin:sign:management` / `linchpin:share:management`).
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanConfig {
    /// Sign management HTTPS base URL (private, loopback or VPN), e.g.
    /// `https://sign.example.invalid`.
    pub sign_origin: String,
    /// Path to the service credential for `linchpin:sign:management`.
    pub sign_credential_file: PathBuf,
    /// Share management HTTPS base URL.
    pub share_origin: String,
    /// Path to the service credential for `linchpin:share:management`.
    pub share_credential_file: PathBuf,
    /// Auth admission for licence actions (#311). Required when `licence` is set.
    /// Reuses the two credentials above; each must be minted with
    /// `--product-installation-id` set to its installation below.
    #[serde(default)]
    pub admission: Option<AdmissionConfig>,
}

/// Product installation IDs (`lps_…`) that let linchpin-app ask Auth whether a
/// session may activate a plan before it calls the licensing authority.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdmissionConfig {
    pub sign_installation_id: String,
    pub share_installation_id: String,
}

/// Optional local recording storage and offline Candle model.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaptureConfig {
    pub data_dir: PathBuf,
    pub model_dir: PathBuf,
}
