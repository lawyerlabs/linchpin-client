//! Member administration seam for the People pages (#385).
//! Production uses `MembersClient`; tests inject a fake so no network is called.

pub use linchpin_auth_client::members::{Member, MemberDevice, MemberLink, MemberPasskey};
use linchpin_auth_client::{Result as AuthResult, Secret, members::MembersClient};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// The `MembersClient` operations the People pages use. Every call carries the
/// administrator's live session token; Auth re-checks the role on each one.
pub trait Members: Send + Sync + 'static {
    fn list(&self, session: &Secret) -> AuthResult<Vec<Member>>;
    fn add(&self, session: &Secret, email: &str, display_name: &str, is_admin: bool) -> AuthResult<String>;
    fn set_active(&self, session: &Secret, user_id: &str, active: bool) -> AuthResult<()>;
    fn set_admin(&self, session: &Secret, user_id: &str, is_admin: bool) -> AuthResult<()>;
    fn devices(&self, session: &Secret, user_id: &str) -> AuthResult<Vec<MemberDevice>>;
    fn revoke_device(&self, session: &Secret, device_id: &str) -> AuthResult<()>;
    fn recovery(&self, session: &Secret, user_id: &str) -> AuthResult<Secret>;
    fn links(&self, session: &Secret, owner_id: &str) -> AuthResult<Vec<MemberLink>>;
    fn grant_link(&self, session: &Secret, caller_id: &str, owner_id: &str) -> AuthResult<()>;
    fn revoke_link(&self, session: &Secret, caller_id: &str, owner_id: &str) -> AuthResult<()>;
    fn draft_links(&self, session: &Secret, owner_id: &str) -> AuthResult<Vec<MemberLink>>;
    /// Sends the all-client-files acknowledgement: call this only after the administrator confirmed that warning.
    fn grant_draft_link(&self, session: &Secret, caller_id: &str, owner_id: &str) -> AuthResult<()>;
    fn revoke_draft_link(&self, session: &Secret, caller_id: &str, owner_id: &str) -> AuthResult<()>;
    fn passkeys(&self, session: &Secret, user_id: &str) -> AuthResult<Vec<MemberPasskey>>;
    fn remove_passkey(&self, session: &Secret, passkey_id: &str) -> AuthResult<()>;
    fn strict_new_device(&self, session: &Secret) -> AuthResult<bool>;
    fn set_strict_new_device(&self, session: &Secret, enabled: bool) -> AuthResult<()>;
}

impl Members for MembersClient {
    fn list(&self, session: &Secret) -> AuthResult<Vec<Member>> {
        MembersClient::list(self, session)
    }
    fn add(&self, session: &Secret, email: &str, display_name: &str, is_admin: bool) -> AuthResult<String> {
        MembersClient::add(self, session, email, display_name, is_admin)
    }
    fn set_active(&self, session: &Secret, user_id: &str, active: bool) -> AuthResult<()> {
        MembersClient::set_active(self, session, user_id, active)
    }
    fn set_admin(&self, session: &Secret, user_id: &str, is_admin: bool) -> AuthResult<()> {
        MembersClient::set_admin(self, session, user_id, is_admin)
    }
    fn devices(&self, session: &Secret, user_id: &str) -> AuthResult<Vec<MemberDevice>> {
        MembersClient::devices(self, session, user_id)
    }
    fn revoke_device(&self, session: &Secret, device_id: &str) -> AuthResult<()> {
        MembersClient::revoke_device(self, session, device_id)
    }
    fn recovery(&self, session: &Secret, user_id: &str) -> AuthResult<Secret> {
        MembersClient::recovery(self, session, user_id)
    }
    fn links(&self, session: &Secret, owner_id: &str) -> AuthResult<Vec<MemberLink>> {
        MembersClient::links(self, session, owner_id)
    }
    fn grant_link(&self, session: &Secret, caller_id: &str, owner_id: &str) -> AuthResult<()> {
        MembersClient::grant_link(self, session, caller_id, owner_id)
    }
    fn revoke_link(&self, session: &Secret, caller_id: &str, owner_id: &str) -> AuthResult<()> {
        MembersClient::revoke_link(self, session, caller_id, owner_id)
    }
    fn draft_links(&self, session: &Secret, owner_id: &str) -> AuthResult<Vec<MemberLink>> {
        MembersClient::draft_links(self, session, owner_id)
    }
    fn grant_draft_link(&self, session: &Secret, caller_id: &str, owner_id: &str) -> AuthResult<()> {
        MembersClient::grant_draft_link(self, session, caller_id, owner_id)
    }
    fn revoke_draft_link(&self, session: &Secret, caller_id: &str, owner_id: &str) -> AuthResult<()> {
        MembersClient::revoke_draft_link(self, session, caller_id, owner_id)
    }
    fn passkeys(&self, session: &Secret, user_id: &str) -> AuthResult<Vec<MemberPasskey>> {
        MembersClient::passkeys(self, session, user_id)
    }
    fn remove_passkey(&self, session: &Secret, passkey_id: &str) -> AuthResult<()> {
        MembersClient::remove_passkey(self, session, passkey_id)
    }
    fn strict_new_device(&self, session: &Secret) -> AuthResult<bool> {
        MembersClient::strict_new_device(self, session)
    }
    fn set_strict_new_device(&self, session: &Secret, enabled: bool) -> AuthResult<()> {
        MembersClient::set_strict_new_device(self, session, enabled)
    }
}

/// Share sender-management seam. The management credential never reaches the browser.
pub trait ShareManagement: Send + Sync + 'static {
    fn senders(&self, session: Secret) -> Result<Vec<ShareSender>, ShareManagementError>;
    fn add_sender(&self, session: Secret, auth_user_id: &str, display_name: &str) -> Result<ShareAdd, ShareManagementError>;
    fn disable_sender(&self, session: Secret, sender_id: &str) -> Result<(), ShareManagementError>;
    fn enable_sender(&self, session: Secret, sender_id: &str) -> Result<(), ShareManagementError>;
    fn enrolment_code(&self, session: Secret, sender_id: &str) -> Result<ShareEnrolment, ShareManagementError>;
    fn devices(&self, session: Secret, sender_id: &str) -> Result<Vec<ShareDevice>, ShareManagementError>;
    fn revoke_device(&self, session: Secret, device_id: &str) -> Result<(), ShareManagementError>;
}

/// Trades the current browser session for the Share-management bearer. The
/// service credential remains at Auth; Share receives only this delegated token.
pub trait ShareManagementExchange: Send + Sync + 'static {
    fn delegate(&self, session: Secret) -> AuthResult<Secret>;
}

impl ShareManagementExchange for linchpin_auth_client::session_bridge::SessionBridge {
    fn delegate(&self, session: Secret) -> AuthResult<Secret> {
        self.exchange(session).map(|delegated| delegated.token)
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShareSender {
    pub sender_id: String,
    pub display_name: String,
    pub linked: bool,
    pub auth_user_id: Option<String>,
    pub disabled_at: Option<i64>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShareDevice {
    pub device_id: String,
    pub sender_id: String,
    pub name: String,
    pub created_at: i64,
    pub revoked_at: Option<i64>,
}

#[derive(Clone, Debug)]
pub enum ShareAdd {
    Created,
    Disabled(String),
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShareEnrolment {
    pub code: String,
    pub expires_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareManagementError {
    Unavailable,
    Denied,
    NotFound,
    Conflict,
    Invalid,
}

pub struct ShareManagementClient {
    agent: ureq::Agent,
    origin: String,
    installation: String,
    exchange: std::sync::Arc<dyn ShareManagementExchange>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SenderPage {
    senders: Vec<ShareSender>,
    next_after: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Devices {
    devices: Vec<ShareDevice>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SenderResult {
    sender_id: String,
    #[serde(default)]
    disabled: bool,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeviceResult {
    device_id: String,
}

#[derive(Serialize)]
struct NewSender<'a> {
    auth_user_id: &'a str,
    display_name: &'a str,
}

impl ShareManagementClient {
    pub fn new(origin: &str, installation: &str, exchange: std::sync::Arc<dyn ShareManagementExchange>) -> Self {
        let agent = ureq::Agent::config_builder()
            .proxy(None)
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(5)))
            // The management address is private, so its certificate can come from the firm's own CA.
            .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
            .build()
            .into();
        Self { agent, origin: origin.trim_end_matches('/').to_owned(), installation: installation.to_owned(), exchange }
    }

    fn delegated(&self, session: Secret) -> Result<Secret, ShareManagementError> {
        self.exchange.delegate(session).map_err(|_| ShareManagementError::Unavailable)
    }

    fn request<T: serde::de::DeserializeOwned>(
        &self,
        bearer: &Secret,
        suffix: &str,
        body: Option<Vec<u8>>,
        timeout: Duration,
    ) -> Result<(u16, T), ShareManagementError> {
        let url = format!("{}/manage/v2/installations/{}/{}", self.origin, self.installation, suffix);
        let authorization = format!("Bearer {}", bearer.expose());
        let response = match body {
            Some(body) => self
                .agent
                .post(&url)
                .header("authorization", &authorization)
                .header("content-type", "application/json")
                .config()
                .timeout_global(Some(timeout))
                .build()
                .send(body),
            None => self.agent.get(&url).header("authorization", &authorization).config().timeout_global(Some(timeout)).build().call(),
        }
        .map_err(|_| ShareManagementError::Unavailable)?;
        let status = response.status().as_u16();
        let bytes = response.into_body().with_config().limit(128 * 1024).read_to_vec().map_err(|_| ShareManagementError::Invalid)?;
        if !(200..300).contains(&status) && status != 409 {
            return Err(match status {
                403 => ShareManagementError::Denied,
                404 => ShareManagementError::NotFound,
                409 => ShareManagementError::Conflict,
                500..=599 => ShareManagementError::Unavailable,
                _ => ShareManagementError::Invalid,
            });
        }
        serde_json::from_slice(&bytes).map(|value| (status, value)).map_err(|_| ShareManagementError::Invalid)
    }

    fn one_request<T: serde::de::DeserializeOwned>(
        &self,
        session: Secret,
        suffix: &str,
        body: Option<Vec<u8>>,
    ) -> Result<(u16, T), ShareManagementError> {
        let bearer = self.delegated(session)?;
        self.request(&bearer, suffix, body, Duration::from_secs(15))
    }

    fn sender_path(id: &str) -> Result<&str, ShareManagementError> {
        id.strip_prefix("snd_")
            .filter(|rest| !rest.is_empty() && rest.len() <= 128 && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
            .map(|_| id)
            .ok_or(ShareManagementError::Invalid)
    }

    fn device_path(id: &str) -> Result<&str, ShareManagementError> {
        id.strip_prefix("dev_")
            .filter(|rest| !rest.is_empty() && rest.len() <= 128 && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
            .map(|_| id)
            .ok_or(ShareManagementError::Invalid)
    }
}

impl ShareManagement for ShareManagementClient {
    fn senders(&self, session: Secret) -> Result<Vec<ShareSender>, ShareManagementError> {
        const BUDGET: Duration = Duration::from_secs(15);
        let bearer = self.delegated(session)?;
        let started = std::time::Instant::now();
        let mut all = Vec::new();
        let mut after: Option<String> = None;
        for _ in 0..100 {
            let suffix = after.as_ref().map_or_else(
                || "senders".to_owned(),
                |id| format!("senders?after={}", url::form_urlencoded::byte_serialize(id.as_bytes()).collect::<String>()),
            );
            let remaining = BUDGET.checked_sub(started.elapsed()).ok_or(ShareManagementError::Unavailable)?;
            let (_, page): (_, SenderPage) = self.request(&bearer, &suffix, None, remaining)?;
            if page.senders.len() > 100 || page.next_after.as_ref().is_some_and(|id| Some(id) == after.as_ref()) {
                return Err(ShareManagementError::Invalid);
            }
            all.extend(page.senders);
            if all.len() > 10_000 {
                return Err(ShareManagementError::Invalid);
            }
            after = page.next_after;
            if after.is_none() {
                return Ok(all);
            }
        }
        Err(ShareManagementError::Invalid)
    }

    fn add_sender(&self, session: Secret, auth_user_id: &str, display_name: &str) -> Result<ShareAdd, ShareManagementError> {
        let body = serde_json::to_vec(&NewSender { auth_user_id, display_name }).map_err(|_| ShareManagementError::Invalid)?;
        let (status, result): (_, SenderResult) = self.one_request(session, "senders", Some(body))?;
        Self::sender_path(&result.sender_id)?;
        match status {
            201 => Ok(ShareAdd::Created),
            409 if result.error.as_deref() == Some("already_linked") && result.disabled => Ok(ShareAdd::Disabled(result.sender_id)),
            409 if result.error.as_deref() == Some("already_linked") => Err(ShareManagementError::Conflict),
            _ => Err(ShareManagementError::Invalid),
        }
    }

    fn disable_sender(&self, session: Secret, sender_id: &str) -> Result<(), ShareManagementError> {
        let sender_id = Self::sender_path(sender_id)?;
        let (_, result): (_, SenderResult) = self.one_request(session, &format!("senders/{sender_id}/disable"), Some(b"{}".to_vec()))?;
        (result.sender_id == sender_id).then_some(()).ok_or(ShareManagementError::Invalid)
    }

    fn enable_sender(&self, session: Secret, sender_id: &str) -> Result<(), ShareManagementError> {
        let sender_id = Self::sender_path(sender_id)?;
        let (_, result): (_, SenderResult) = self.one_request(session, &format!("senders/{sender_id}/enable"), Some(b"{}".to_vec()))?;
        (result.sender_id == sender_id).then_some(()).ok_or(ShareManagementError::Invalid)
    }

    fn enrolment_code(&self, session: Secret, sender_id: &str) -> Result<ShareEnrolment, ShareManagementError> {
        let sender_id = Self::sender_path(sender_id)?;
        let (_, result) = self.one_request(session, &format!("senders/{sender_id}/enrolment-code"), Some(b"{}".to_vec()))?;
        Ok(result)
    }

    fn devices(&self, session: Secret, sender_id: &str) -> Result<Vec<ShareDevice>, ShareManagementError> {
        let sender_id = Self::sender_path(sender_id)?;
        let (_, result): (_, Devices) = self.one_request(session, &format!("devices?sender={sender_id}"), None)?;
        if result.devices.iter().all(|device| device.sender_id == sender_id) { Ok(result.devices) } else { Err(ShareManagementError::Invalid) }
    }

    fn revoke_device(&self, session: Secret, device_id: &str) -> Result<(), ShareManagementError> {
        let device_id = Self::device_path(device_id)?;
        let (_, result): (_, DeviceResult) = self.one_request(session, &format!("devices/{device_id}/revoke"), Some(b"{}".to_vec()))?;
        (result.device_id == device_id).then_some(()).ok_or(ShareManagementError::Invalid)
    }
}

#[cfg(test)]
mod tests {
    use super::{ShareManagement, ShareManagementClient, ShareManagementExchange};
    use linchpin_auth_client::{Error, Result as AuthResult, Secret};
    use std::{
        io::{Read, Write},
        sync::{Arc, Mutex},
    };

    struct Exchange {
        sessions: Arc<Mutex<Vec<String>>>,
    }

    impl ShareManagementExchange for Exchange {
        fn delegate(&self, session: Secret) -> AuthResult<Secret> {
            self.sessions.lock().unwrap().push(session.expose().to_owned());
            Ok(Secret::from_string("delegated-share-token".into()))
        }
    }

    #[test]
    fn management_request_exchanges_current_session_and_forwards_only_delegated_bearer() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let authorization = Arc::new(Mutex::new(String::new()));
        let captured = authorization.clone();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 4096];
            let size = stream.read(&mut request).unwrap();
            *captured.lock().unwrap() = String::from_utf8_lossy(&request[..size]).into_owned();
            stream
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 32\r\nconnection: close\r\n\r\n{\"senders\":[],\"next_after\":null}")
                .unwrap();
        });
        let sessions = Arc::new(Mutex::new(Vec::new()));
        let client = ShareManagementClient::new(&format!("http://{address}"), "lps_test", Arc::new(Exchange { sessions: sessions.clone() }));

        assert!(client.senders(Secret::from_string("current-browser-session".into())).unwrap().is_empty());
        assert_eq!(*sessions.lock().unwrap(), ["current-browser-session"]);
        let request = authorization.lock().unwrap();
        assert!(request.to_ascii_lowercase().contains("authorization: bearer delegated-share-token\r\n"));
        assert!(!request.contains("current-browser-session"));
    }

    #[test]
    fn exchange_failure_never_reaches_share() {
        struct Failing;
        impl ShareManagementExchange for Failing {
            fn delegate(&self, _: Secret) -> AuthResult<Secret> {
                Err(Error::Unavailable)
            }
        }
        let client = ShareManagementClient::new("http://127.0.0.1:1", "lps_test", Arc::new(Failing));
        assert!(client.senders(Secret::from_string("session".into())).is_err());
    }

    #[test]
    fn sender_list_follows_pages_and_accepts_unlinked_rows() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let captured = requests.clone();
        let server = std::thread::spawn(move || {
            for body in [
                r#"{"senders":[{"sender_id":"snd_null","display_name":"Legacy","linked":false,"auth_user_id":null,"disabled_at":null}],"next_after":"snd_null"}"#,
                r#"{"senders":[{"sender_id":"snd_test","display_name":"Ada","linked":true,"auth_user_id":"member","disabled_at":null}],"next_after":null}"#,
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = [0; 4096];
                let size = stream.read(&mut request).unwrap();
                captured.lock().unwrap().push(String::from_utf8_lossy(&request[..size]).into_owned());
                stream
                    .write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                            body.len()
                        )
                        .as_bytes(),
                    )
                    .unwrap();
            }
        });
        let client =
            ShareManagementClient::new(&format!("http://{address}"), "lps_test", Arc::new(Exchange { sessions: Arc::new(Mutex::new(Vec::new())) }));

        let senders = client.senders(Secret::from_string("session".into())).unwrap();
        server.join().unwrap();

        assert_eq!(senders.len(), 2);
        assert!(senders[0].auth_user_id.is_none());
        assert_eq!(senders[1].auth_user_id.as_deref(), Some("member"));
        assert!(requests.lock().unwrap()[1].contains("/senders?after=snd_null"));
    }
}
