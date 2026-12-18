//! Staff operations for Share's private management listener.
use linchpin_auth_client::{Client, Config, Server, SessionInfo, Trust};
use serde::{Deserialize, Serialize};
use std::{
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};
use zeroize::Zeroizing;

const AUDIENCE: &str = "linchpin:share:management";
const LIMIT: u64 = 128 * 1024;

#[derive(Clone)]
pub struct Connection {
    auth: Server,
    share: Server,
    issuer: String,
    installation: String,
    actor: Option<SessionInfo>,
    config_path: PathBuf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    auth_origin: String,
    auth_installation_id: String,
    share_management_origin: String,
    share_installation_id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    SignInRequired,
    Denied,
    Unavailable,
    InvalidResponse,
    InvalidRequest,
    NotAvailable,
    Conflict,
    ResultWithheld,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sender {
    pub sender_id: String,
    pub display_name: String,
    pub linked: bool,
    #[serde(deserialize_with = "present")]
    pub disabled_at: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Device {
    pub device_id: String,
    pub sender_id: String,
    pub name: String,
    pub created_at: i64,
    #[serde(deserialize_with = "present")]
    pub revoked_at: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SenderPage {
    senders: Vec<Sender>,
    #[serde(deserialize_with = "present")]
    next_after: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Devices {
    devices: Vec<Device>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SenderResult {
    sender_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeviceResult {
    device_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Enrolment {
    #[serde(deserialize_with = "secret")]
    pub code: Zeroizing<String>,
    pub expires_at: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Verification {
    pub share_installation_id: String,
    pub auth_installation_id: String,
    pub recipient_origin: String,
    pub bundle_id: String,
    pub observed_at: i64,
    pub recipient_verified: bool,
    pub storage_status: StorageStatus,
    pub cleanup_complete: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StorageStatus {
    Available,
    Unverified,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct VerificationContext {
    pub share_installation_id: String,
    pub auth_installation_id: String,
    pub recipient_origin: String,
    pub bundle_id: String,
}

impl Verification {
    pub fn matches_context(&self, context: &VerificationContext) -> bool {
        self.share_installation_id == context.share_installation_id
            && self.auth_installation_id == context.auth_installation_id
            && self.recipient_origin == context.recipient_origin
            && self.bundle_id == context.bundle_id
    }
}

fn secret<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Zeroizing<String>, D::Error> {
    String::deserialize(deserializer).map(Zeroizing::new)
}

fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(deserializer: D) -> Result<Option<T>, D::Error> {
    Option::deserialize(deserializer)
}

#[derive(Serialize)]
struct NewSender<'a> {
    auth_user_id: &'a str,
    display_name: &'a str,
}

impl Connection {
    pub fn load(path: &Path) -> Result<Self, Failure> {
        let mut data = Vec::new();
        std::fs::File::open(path).and_then(|f| f.take(8193).read_to_end(&mut data)).map_err(|_| Failure::Unavailable)?;
        if data.len() > 8192 {
            return Err(Failure::InvalidResponse);
        }
        let config: Settings = serde_json::from_slice(&data).map_err(|_| Failure::InvalidResponse)?;
        if !config
            .auth_installation_id
            .strip_prefix("lpa_")
            .is_some_and(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
        {
            return Err(Failure::InvalidResponse);
        }
        if !installation_id(&config.share_installation_id, "lps_") {
            return Err(Failure::InvalidResponse);
        }
        Ok(Self {
            auth: Server::parse(&config.auth_origin).map_err(|_| Failure::InvalidResponse)?,
            share: Server::parse(&config.share_management_origin).map_err(|_| Failure::InvalidResponse)?,
            issuer: config.auth_installation_id,
            installation: config.share_installation_id,
            actor: None,
            config_path: path.to_owned(),
        })
    }

    pub(crate) fn same_settings(&self, other: &Self) -> bool {
        self.auth == other.auth && self.share == other.share && self.issuer == other.issuer && self.installation == other.installation
    }

    fn settings_current(&self) -> bool {
        Self::load(&self.config_path).is_ok_and(|current| self.same_settings(&current))
    }

    pub(crate) fn bind_actor(&mut self, actor: &SessionInfo) {
        self.actor = Some(actor.clone());
    }
    pub(crate) fn auth_server(&self) -> &Server {
        &self.auth
    }

    pub fn staff(&self) -> Result<Vec<linchpin_auth_client::StaffUser>, Failure> {
        if !self.settings_current() {
            return Err(Failure::Unavailable);
        }
        let state_dir = crate::default_state_dir().ok_or(Failure::Unavailable)?;
        let mut auth = Client::new(Config {
            server: self.auth.clone(),
            trust: Trust::Platform,
            state_dir,
            device_name: "Linchpin Admin".into(),
            bus_address: None,
        })
        .map_err(map_auth)?;
        let before = auth.session().map_err(map_auth)?;
        if self.actor.as_ref().is_some_and(|actor| actor != &before) {
            return Err(Failure::SignInRequired);
        }
        let delegated = auth.delegate(AUDIENCE).map_err(map_auth)?;
        if delegated.auth_installation_id != self.issuer || delegated.audience != AUDIENCE {
            return Err(Failure::Denied);
        }
        let users = auth.staff_directory().map_err(map_auth)?;
        if auth.session().map_err(map_auth)? != before || !self.settings_current() {
            return Err(Failure::SignInRequired);
        }
        Ok(users)
    }

    fn request<T: serde::de::DeserializeOwned>(&self, path: &str, body: Option<&[u8]>) -> Result<T, Failure> {
        if !self.settings_current() {
            return Err(Failure::Unavailable);
        }
        let state_dir = crate::default_state_dir().ok_or(Failure::Unavailable)?;
        let mut auth = Client::new(Config {
            server: self.auth.clone(),
            trust: Trust::Platform,
            state_dir,
            device_name: "Linchpin Admin".into(),
            bus_address: None,
        })
        .map_err(map_auth)?;
        let before = auth.session().map_err(map_auth)?;
        if self.actor.as_ref().is_some_and(|actor| actor != &before) {
            return Err(Failure::SignInRequired);
        }
        let delegated = auth.delegate(AUDIENCE).map_err(map_auth)?;
        if delegated.auth_installation_id != self.issuer || delegated.audience != AUDIENCE {
            return Err(Failure::Denied);
        }
        let tls = ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .https_only(true)
            .proxy(None)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(15)))
            .tls_config(tls)
            .build()
            .into();
        let suffix = path.strip_prefix("manage/v1/").ok_or(Failure::InvalidRequest)?;
        let url = format!("{}manage/v2/installations/{}/{suffix}", self.share.as_str(), self.installation);
        let bearer = Zeroizing::new(format!("Bearer {}", delegated.token.expose()));
        let response = match body {
            Some(body) => agent.post(&url).header("Authorization", bearer.as_str()).header("Content-Type", "application/json").send(body),
            None => agent.get(&url).header("Authorization", bearer.as_str()).call(),
        }
        .map_err(|_| if body.is_some() { Failure::ResultWithheld } else { Failure::Unavailable })?;
        let mut response = response;
        let status = response.status().as_u16();
        let bytes = Zeroizing::new(
            response
                .body_mut()
                .with_config()
                .limit(LIMIT)
                .read_to_vec()
                .map_err(|_| if body.is_some() { Failure::ResultWithheld } else { Failure::InvalidResponse })?,
        );
        let after = auth.session().map_err(|error| if body.is_some() { Failure::ResultWithheld } else { map_auth(error) })?;
        if before != after || !self.settings_current() {
            return Err(if body.is_some() { Failure::ResultWithheld } else { Failure::SignInRequired });
        }
        if !(200..300).contains(&status) {
            let code =
                serde_json::from_slice::<serde_json::Value>(&bytes).ok().and_then(|v| v.get("error").and_then(|v| v.as_str()).map(str::to_owned));
            return Err(if code.as_deref() == Some("result_withheld") {
                Failure::ResultWithheld
            } else if code.as_deref() == Some("verification_unavailable") && status == 503 {
                Failure::Unavailable
            } else {
                match status {
                    400 => Failure::InvalidRequest,
                    401 => Failure::SignInRequired,
                    403 => Failure::Denied,
                    404 => Failure::NotAvailable,
                    409 => Failure::Conflict,
                    500..=599 if body.is_some() => Failure::ResultWithheld,
                    502..=504 => Failure::Unavailable,
                    _ => Failure::InvalidResponse,
                }
            });
        }
        serde_json::from_slice(&bytes).map_err(|_| if body.is_some() { Failure::ResultWithheld } else { Failure::InvalidResponse })
    }

    pub fn senders(&self) -> Result<Vec<Sender>, Failure> {
        let mut all = Vec::new();
        let mut cursor = None;
        for _ in 0..100 {
            let path = cursor.as_ref().map_or_else(|| "manage/v1/senders".to_owned(), |id| format!("manage/v1/senders?after={id}"));
            let mut page: SenderPage = self.request(&path, None)?;
            if page.senders.iter().any(|s| !valid_id(&s.sender_id, "snd_") || s.display_name.trim().is_empty() || s.display_name.len() > 200)
                || page.next_after.as_ref().is_some_and(|id| !valid_id(id, "snd_") || Some(id) == cursor.as_ref())
            {
                return Err(Failure::InvalidResponse);
            }
            for sender in &mut page.senders {
                sender.display_name = safe_label(&sender.display_name);
            }
            all.extend(page.senders);
            if all.len() > 10000 {
                return Err(Failure::InvalidResponse);
            }
            cursor = page.next_after;
            if cursor.is_none() {
                return Ok(all);
            }
        }
        Err(Failure::InvalidResponse)
    }

    pub fn devices(&self, sender: &str) -> Result<Vec<Device>, Failure> {
        if !valid_id(sender, "snd_") {
            return Err(Failure::InvalidResponse);
        }
        let mut page: Devices = self.request(&format!("manage/v1/devices?sender={sender}"), None)?;
        if page.devices.len() > 10000
            || page
                .devices
                .iter()
                .any(|d| !valid_id(&d.device_id, "dev_") || d.sender_id != sender || !(1..=64).contains(&d.name.chars().count()) || d.created_at <= 0)
        {
            return Err(Failure::InvalidResponse);
        }
        for device in &mut page.devices {
            device.name = safe_label(&device.name);
        }
        Ok(page.devices)
    }

    pub fn add_sender(&self, user: &str, name: &str) -> Result<(), Failure> {
        if user.is_empty()
            || user.len() > 128
            || user.chars().any(char::is_control)
            || name.trim().is_empty()
            || name.len() > 200
            || name.chars().any(char::is_control)
        {
            return Err(Failure::InvalidRequest);
        }
        let body = serde_json::to_vec(&NewSender { auth_user_id: user, display_name: name }).map_err(|_| Failure::InvalidResponse)?;
        let response: SenderResult = self.request("manage/v1/senders", Some(&body))?;
        if !valid_id(&response.sender_id, "snd_") {
            return Err(Failure::ResultWithheld);
        }
        Ok(())
    }
    pub fn disable(&self, sender: &str) -> Result<(), Failure> {
        self.action(sender, "snd_", "senders", "disable")
    }
    pub fn revoke(&self, device: &str) -> Result<(), Failure> {
        self.action(device, "dev_", "devices", "revoke")
    }
    fn action(&self, id: &str, prefix: &str, kind: &str, action: &str) -> Result<(), Failure> {
        if !valid_id(id, prefix) {
            return Err(Failure::InvalidResponse);
        }
        let path = format!("manage/v1/{kind}/{id}/{action}");
        let matches = if kind == "senders" {
            self.request::<SenderResult>(&path, Some(b"{}"))?.sender_id == id
        } else {
            self.request::<DeviceResult>(&path, Some(b"{}"))?.device_id == id
        };
        if matches { Ok(()) } else { Err(Failure::ResultWithheld) }
    }
    pub fn issue(&self, sender: &str) -> Result<Enrolment, Failure> {
        if !valid_id(sender, "snd_") {
            return Err(Failure::InvalidResponse);
        }
        let code: Enrolment = self.request(&format!("manage/v1/senders/{sender}/enrolment-code"), Some(b"{}"))?;
        let now = chrono::Utc::now().timestamp();
        if code.code.is_empty()
            || code.code.len() > 128
            || !code.code.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            || code.expires_at <= now
            || code.expires_at > now.saturating_add(3600)
        {
            return Err(Failure::ResultWithheld);
        }
        Ok(code)
    }

    pub fn verify(&self) -> Result<Verification, Failure> {
        let result: Verification = self.request("manage/v1/verification/synthetic", Some(b"{}"))?;
        self.validate_verification(&result)?;
        Ok(result)
    }

    fn validate_verification(&self, result: &Verification) -> Result<(), Failure> {
        self.validate_context(&result.share_installation_id, &result.auth_installation_id, &result.recipient_origin, &result.bundle_id)?;
        if result.observed_at <= 0
            || result.observed_at > chrono::Utc::now().timestamp().saturating_add(300)
            || (result.storage_status == StorageStatus::Available && !result.recipient_verified)
        {
            return Err(Failure::ResultWithheld);
        }
        Ok(())
    }

    pub fn verification_context(&self) -> Result<VerificationContext, Failure> {
        let result: VerificationContext = self.request("manage/v1/verification/context", None)?;
        self.validate_context(&result.share_installation_id, &result.auth_installation_id, &result.recipient_origin, &result.bundle_id)?;
        Ok(result)
    }

    fn validate_context(&self, installation: &str, issuer: &str, origin: &str, bundle: &str) -> Result<(), Failure> {
        let hash_valid =
            bundle.strip_prefix("sha256:").is_some_and(|hash| hash.len() == 64 && hash.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')));
        if issuer != self.issuer
            || installation != self.installation
            || origin.len() > 1024
            || origin.chars().any(char::is_control)
            || Server::parse(origin).is_err()
            || !hash_valid
        {
            return Err(Failure::ResultWithheld);
        }
        Ok(())
    }
}

fn valid_id(id: &str, prefix: &str) -> bool {
    id.strip_prefix(prefix).is_some_and(|s| !s.is_empty() && s.len() <= 128 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
}

fn safe_label(label: &str) -> String {
    label.chars().map(|ch| if ch.is_control() { '\u{fffd}' } else { ch }).collect()
}

fn installation_id(id: &str, prefix: &str) -> bool {
    id.strip_prefix(prefix).is_some_and(|suffix| suffix.len() == 32 && suffix.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

fn map_auth(error: linchpin_auth_client::Error) -> Failure {
    match error {
        linchpin_auth_client::Error::NotSignedIn | linchpin_auth_client::Error::Expired | linchpin_auth_client::Error::Rejected => {
            Failure::SignInRequired
        }
        linchpin_auth_client::Error::DeviceRevoked | linchpin_auth_client::Error::AccountDisabled | linchpin_auth_client::Error::Denied => {
            Failure::Denied
        }
        _ => Failure::Unavailable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_identifiers_cannot_escape_the_management_path() {
        assert!(valid_id("snd_example", "snd_"));
        for id in ["snd_", "snd_a/disable", "snd_a?other=1", "dev_example", "snd_a#x"] {
            assert!(!valid_id(id, "snd_"));
        }
    }

    #[test]
    fn service_labels_cannot_inject_terminal_controls() {
        assert_eq!(safe_label("Desk\u{1b}[31m"), "Desk\u{fffd}[31m");
        assert_eq!(safe_label("Bureau é"), "Bureau é");
    }

    #[test]
    fn enrolment_response_keeps_code_in_a_zeroizing_buffer() {
        let response: Enrolment = serde_json::from_str(r#"{"code":"SYNTHETIC","expires_at":123}"#).expect("synthetic response");
        assert_eq!(response.code.as_str(), "SYNTHETIC");
        assert_eq!(response.expires_at, 123);
        assert!(serde_json::from_str::<Enrolment>(r#"{"code":"x","expires_at":123,"extra":"x"}"#).is_err());
    }

    #[test]
    fn changed_installation_invalidates_the_connection_and_verification_evidence() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let path = dir.path().join("config.json");
        let original = r#"{"auth_origin":"https://auth.example.test","auth_installation_id":"lpa_00000000000000000000000000000001","share_management_origin":"https://share.example.test","share_installation_id":"lps_00000000000000000000000000000002"}"#;
        std::fs::write(&path, original).expect("config");
        let connection = Connection::load(&path).expect("valid config");
        let evidence = Verification {
            auth_installation_id: connection.issuer.clone(),
            share_installation_id: connection.installation.clone(),
            recipient_origin: "https://recipient.example.test".into(),
            bundle_id: format!("sha256:{}", "a".repeat(64)),
            observed_at: chrono::Utc::now().timestamp(),
            recipient_verified: true,
            storage_status: StorageStatus::Available,
            cleanup_complete: true,
        };
        assert!(connection.validate_verification(&evidence).is_ok());
        let changed = original.replace("lps_00000000000000000000000000000002", "lps_00000000000000000000000000000003");
        std::fs::write(&path, changed).expect("changed config");
        let newer = Connection::load(&path).expect("new config");
        assert!(!connection.settings_current());
        assert!(!connection.same_settings(&newer));
        assert!(matches!(newer.validate_verification(&evidence), Err(Failure::ResultWithheld)));
    }
}
