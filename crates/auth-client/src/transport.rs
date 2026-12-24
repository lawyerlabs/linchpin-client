//! HTTPS to the auth service: platform verification, no redirects, bounded answers.

use crate::{Error, Result, Secret};
use std::sync::Arc;
use std::time::Duration;
use url::Url;

const CALL_TIMEOUT: Duration = Duration::from_secs(20);
const BODY_LIMIT: u64 = 16 * 1024;

/// A validated `https://` service base URL. Holds no secret, so it may be persisted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server(Url);

impl Server {
    pub fn parse(input: &str) -> Result<Self> {
        let url = Url::parse(input.trim()).map_err(|_| Error::InvalidServer)?;
        let ok = url.scheme() == "https"
            && url.host().is_some()
            && url.path() == "/"
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none();
        if !ok {
            return Err(Error::InvalidServer);
        }
        Ok(Self(url))
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    pub(crate) fn endpoint(&self, path: &str) -> Url {
        // `path` is a fixed relative literal; joining onto a validated base cannot fail.
        let mut url = self.0.clone();
        url.set_path(&format!("/{path}"));
        url
    }
}

/// Asks a plan endpoint for the module-aware response shape (ADR 0019
/// decision 4). Services that do not recognise the capability answer the
/// legacy response, which clients already accept.
fn module_aware(mut url: Url) -> Url {
    url.query_pairs_mut().append_pair("capabilities", "modules.v1");
    url
}

/// Certificate roots. `Roots` is a caller-supplied PEM bundle for rehearsal under an owned test
/// CA: certificates are still fully verified, only the anchor differs. There is no bypass.
#[derive(Clone, Default)]
pub enum Trust {
    #[default]
    Platform,
    Roots(Arc<Vec<u8>>),
}

impl Trust {
    /// Validate every certificate in a dedicated PEM CA bundle before using it.
    /// Unlike `Roots`, this rejects non-certificate material and invalid DER.
    pub fn private_roots(pem: Vec<u8>) -> Result<Self> {
        use base64::Engine as _;
        let text = std::str::from_utf8(&pem).map_err(|_| Error::Untrusted)?;
        let mut lines = text.lines();
        let mut roots = rustls::RootCertStore::empty();
        while let Some(line) = lines.next() {
            if line.trim().is_empty() {
                continue;
            }
            if line.trim() != "-----BEGIN CERTIFICATE-----" {
                return Err(Error::Untrusted);
            }
            let mut encoded = String::new();
            let mut ended = false;
            for line in lines.by_ref() {
                if line.trim() == "-----END CERTIFICATE-----" {
                    ended = true;
                    break;
                }
                encoded.push_str(line.trim());
            }
            if !ended {
                return Err(Error::Untrusted);
            }
            let der = base64::engine::general_purpose::STANDARD.decode(encoded).map_err(|_| Error::Untrusted)?;
            roots.add(rustls::pki_types::CertificateDer::from(der)).map_err(|_| Error::Untrusted)?;
        }
        if roots.is_empty() {
            return Err(Error::Untrusted);
        }
        Ok(Self::Roots(Arc::new(pem)))
    }
}

#[cfg(test)]
mod private_roots_tests {
    use super::Trust;

    #[test]
    fn private_roots_accept_only_a_fully_valid_bundle() {
        // Generate a disposable synthetic CA for this test; no fixture or real key is used.
        let dir = std::env::temp_dir().join(format!("linchpin-auth-roots-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let key = dir.join("key.pem");
        let cert = dir.join("cert.pem");
        let status = std::process::Command::new("openssl")
            .args([
                "req",
                "-x509",
                "-newkey",
                "ec",
                "-pkeyopt",
                "ec_paramgen_curve:prime256v1",
                "-nodes",
                "-subj",
                "/CN=Synthetic Test CA",
                "-days",
                "1",
                "-keyout",
            ])
            .arg(&key)
            .arg("-out")
            .arg(&cert)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
        let mut pem = std::fs::read(&cert).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        assert!(Trust::private_roots(pem.clone()).is_ok());
        pem.extend_from_slice(b"-----BEGIN CERTIFICATE-----\nAQID\n-----END CERTIFICATE-----\n");
        assert!(Trust::private_roots(pem).is_err());
    }

    #[test]
    fn private_roots_reject_empty_and_malformed_bundles() {
        for input in [
            b"".as_slice(),
            b"garbage",
            b"-----BEGIN CERTIFICATE-----\nAQID\n-----END CERTIFICATE-----\n",
            b"-----BEGIN PRIVATE KEY-----\nAQID\n-----END PRIVATE KEY-----\n",
        ] {
            assert!(Trust::private_roots(input.to_vec()).is_err());
        }
    }
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tokens {
    pub device_id: String,
    pub access_token: Secret,
    pub refresh_token: Secret,
    /// Absolute server expiry; the client also caps its conservative local lifetime.
    pub access_expires_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionInfo {
    pub user_id: String,
    pub display_name: String,
    pub device_id: String,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StaffUser {
    pub user_id: String,
    pub display_name: String,
    pub email: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StaffPage {
    pub users: Vec<StaffUser>,
    #[serde(deserialize_with = "present_staff_cursor")]
    pub next_after: Option<String>,
}

fn present_staff_cursor<'de, D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Option<String>, D::Error> {
    <Option<String> as serde::Deserialize>::deserialize(deserializer)
}

/// A short-lived bearer for exactly one audience (ADR 0013). The app holds it
/// in memory and sends it only to that audience's product, never to Auth.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Delegated {
    #[serde(rename = "delegated_token")]
    pub token: Secret,
    pub audience: String,
    /// The issuer. The caller compares it with the installation it expects.
    pub auth_installation_id: String,
    pub expires_at: i64,
}

/// The session delegate reply: the delegated credential plus the validated Auth user ID.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SessionDelegated {
    #[serde(rename = "delegated_token")]
    pub(crate) token: Secret,
    pub(crate) audience: String,
    pub(crate) auth_installation_id: String,
    pub(crate) expires_at: i64,
    pub(crate) user_id: String,
    /// Absent from older servers: read as staff.
    #[serde(default)]
    pub(crate) is_admin: bool,
    #[serde(default)]
    pub(crate) sign_profile: Option<crate::session_bridge::SignProfile>,
}

/// The TLS mode reply from `POST /internal/v1/tls/mode`. Carries no paths or keys.
#[derive(Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TlsMode {
    /// `reverse_proxy` or `private_firm`, as set by the Auth startup config.
    pub tls: String,
    pub auth_installation_id: String,
}

/// The reply from `POST /internal/v1/mail/status`: aggregate login-code
/// delivery outcomes since this Auth process started. Carries no recipients,
/// codes or server text.
#[derive(Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MailStatus {
    /// `false` once Auth's mail worker has stopped: no further code can be sent,
    /// whatever the counts below say.
    pub worker_running: bool,
    pub failed: u64,
    /// Unix seconds of the last failed delivery, or `None` if none has failed.
    pub last_failure_at: Option<i64>,
    /// Unix seconds of the last successful delivery, or `None` if none has succeeded.
    pub last_success_at: Option<i64>,
    /// `failed` or `timeout`, or `None` if no delivery has failed.
    pub last_failure_kind: Option<String>,
}

#[derive(serde::Deserialize)]
struct ErrorBody {
    error: String,
}

pub(crate) struct Transport {
    agent: ureq::Agent,
    server: Server,
}

impl Transport {
    pub(crate) fn new(server: Server, trust: &Trust) -> Result<Self> {
        let roots = match trust {
            Trust::Platform => ureq::tls::RootCerts::PlatformVerifier,
            Trust::Roots(pem) => {
                let mut certs = Vec::new();
                for item in ureq::tls::parse_pem(pem) {
                    if let ureq::tls::PemItem::Certificate(c) = item.map_err(|_| Error::Untrusted)? {
                        certs.push(c);
                    }
                }
                if certs.is_empty() {
                    return Err(Error::Untrusted);
                }
                ureq::tls::RootCerts::new_with_certs(&certs)
            }
        };
        let tls = ureq::tls::TlsConfig::builder().root_certs(roots).build();
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .https_only(true)
            .timeout_global(Some(CALL_TIMEOUT))
            .tls_config(tls)
            .build();
        Ok(Self { agent: config.into(), server })
    }

    pub(crate) fn server(&self) -> &Server {
        &self.server
    }

    /// A read-only reachability check before opening a browser or callback listener.
    pub(crate) fn probe(&self, timeout: Duration) -> Result<()> {
        let response = self
            .agent
            .head(self.server.endpoint("auth.js").as_str())
            .config()
            .timeout_global(Some(timeout.min(CALL_TIMEOUT)))
            .build()
            .call()
            .map_err(|error| map_transport(&error))?;
        match response.status().as_u16() {
            200 => Ok(()),
            502..=504 => Err(Error::Unavailable),
            _ => Err(Error::Protocol),
        }
    }

    pub(crate) fn post<T: serde::de::DeserializeOwned>(&self, path: &str, body: &serde_json::Value) -> Result<Option<T>> {
        self.post_with_timeout(path, body, CALL_TIMEOUT)
    }

    pub(crate) fn post_with_timeout<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        body: &serde_json::Value,
        timeout: Duration,
    ) -> Result<Option<T>> {
        let bytes = zeroize::Zeroizing::new(serde_json::to_vec(body).map_err(|_| Error::Protocol)?);
        let response = self
            .agent
            .post(self.server.endpoint(path).as_str())
            .header("Content-Type", "application/json")
            .config()
            .timeout_global(Some(timeout.min(CALL_TIMEOUT)))
            .build()
            .send(&bytes[..])
            .map_err(|e| map_transport(&e))?;
        answer(response)
    }

    pub(crate) fn product_plan(
        &self,
        token: &Secret,
        receipt: Option<&str>,
    ) -> std::result::Result<crate::plan::PlanSnapshot, crate::plan::PlanError> {
        use crate::plan::{PlanError, PlanSnapshot};

        let bearer = zeroize::Zeroizing::new(format!("Bearer {}", token.expose()));
        let response = if let Some(receipt) = receipt {
            #[derive(serde::Serialize)]
            struct Activate<'a> {
                receipt: &'a str,
            }
            let bytes = zeroize::Zeroizing::new(serde_json::to_vec(&Activate { receipt }).map_err(|_| PlanError::InvalidResponse)?);
            self.agent
                .post(module_aware(self.server.endpoint("manage/v1/plan/activation")).as_str())
                .header("Authorization", bearer.as_str())
                .header("Content-Type", "application/json")
                .send(&bytes[..])
        } else {
            self.agent.get(module_aware(self.server.endpoint("manage/v1/plan")).as_str()).header("Authorization", bearer.as_str()).call()
        };
        let mut response = response.map_err(|_| PlanError::Unavailable)?;
        match response.status().as_u16() {
            200 => {
                let bytes = response.body_mut().with_config().limit(BODY_LIMIT).read_to_vec().map_err(|_| PlanError::InvalidResponse)?;
                serde_json::from_slice::<PlanSnapshot>(&bytes).map_err(|_| PlanError::InvalidResponse)?.validate()
            }
            400 if receipt.is_some() => Err(PlanError::ReceiptRefused),
            401 => Err(PlanError::SignInRequired),
            403 => Err(PlanError::Denied),
            409 if receipt.is_some() => Err(PlanError::Conflict),
            502..=504 => Err(PlanError::Unavailable),
            _ => Err(PlanError::InvalidResponse),
        }
    }

    pub(crate) fn plan_check<T: serde::de::DeserializeOwned>(
        &self,
        credential: &Secret,
        check: &impl serde::Serialize,
        timeout: Duration,
    ) -> Result<T> {
        #[derive(serde::Serialize)]
        struct Wire<'a, Body> {
            version: u32,
            #[serde(flatten)]
            check: &'a Body,
        }
        let bytes = zeroize::Zeroizing::new(serde_json::to_vec(&Wire { version: 1, check }).map_err(|_| Error::Protocol)?);
        let bearer = zeroize::Zeroizing::new(format!("Bearer {}", credential.expose()));
        let response = self
            .agent
            .post(self.server.endpoint("internal/v1/admission/check").as_str())
            .header("Content-Type", "application/json")
            .header("Authorization", bearer.as_str())
            .config()
            .timeout_global(Some(timeout))
            .build()
            .send(&bytes[..])
            .map_err(|e| map_transport(&e))?;
        answer(response)?.ok_or(Error::Protocol)
    }

    /// Exchanges a live browser session token for a short-lived delegated
    /// credential.  Called server-side by `linchpin-app`; the session token never
    /// leaves the private network.  Requires `--admission` on the Auth server.
    pub(crate) fn session_delegate(&self, service_credential: &Secret, session_token: &Secret, audience: &str) -> Result<SessionDelegated> {
        let bearer = zeroize::Zeroizing::new(format!("Bearer {}", service_credential.expose()));
        let body = zeroize::Zeroizing::new(
            serde_json::to_vec(&serde_json::json!({
                "session_token": session_token.expose(),
                "audience": audience,
            }))
            .map_err(|_| Error::Protocol)?,
        );
        let response = self
            .agent
            .post(self.server.endpoint("internal/v1/session/delegate").as_str())
            .header("Content-Type", "application/json")
            .header("Authorization", bearer.as_str())
            .config()
            .timeout_global(Some(CALL_TIMEOUT))
            .build()
            .send(&body[..])
            .map_err(|e| map_transport(&e))?;
        answer(response)?.ok_or(Error::Protocol)
    }

    pub(crate) fn tls_mode(&self, service_credential: &Secret, audience: &str) -> Result<TlsMode> {
        let bearer = zeroize::Zeroizing::new(format!("Bearer {}", service_credential.expose()));
        let body = zeroize::Zeroizing::new(serde_json::to_vec(&serde_json::json!({ "audience": audience })).map_err(|_| Error::Protocol)?);
        let response = self
            .agent
            .post(self.server.endpoint("internal/v1/tls/mode").as_str())
            .header("Content-Type", "application/json")
            .header("Authorization", bearer.as_str())
            .config()
            .timeout_global(Some(CALL_TIMEOUT))
            .build()
            .send(&body[..])
            .map_err(|e| map_transport(&e))?;
        answer(response)?.ok_or(Error::Protocol)
    }

    pub(crate) fn mail_status(&self, service_credential: &Secret, audience: &str) -> Result<MailStatus> {
        let bearer = zeroize::Zeroizing::new(format!("Bearer {}", service_credential.expose()));
        let body = zeroize::Zeroizing::new(serde_json::to_vec(&serde_json::json!({ "audience": audience })).map_err(|_| Error::Protocol)?);
        let response = self
            .agent
            .post(self.server.endpoint("internal/v1/mail/status").as_str())
            .header("Content-Type", "application/json")
            .header("Authorization", bearer.as_str())
            .config()
            .timeout_global(Some(CALL_TIMEOUT))
            .build()
            .send(&body[..])
            .map_err(|e| map_transport(&e))?;
        answer(response)?.ok_or(Error::Protocol)
    }

    /// One internal member-administration call (`POST /internal/v1/members/<operation>`).
    /// The session token is serialized into a zeroized buffer next to the operation fields.
    pub(crate) fn members<T: serde::de::DeserializeOwned>(
        &self,
        service_credential: &Secret,
        operation: &str,
        session_token: &Secret,
        fields: &impl serde::Serialize,
    ) -> Result<Option<T>> {
        #[derive(serde::Serialize)]
        struct Wire<'a, Fields> {
            session_token: &'a str,
            #[serde(flatten)]
            fields: &'a Fields,
        }
        let bytes =
            zeroize::Zeroizing::new(serde_json::to_vec(&Wire { session_token: session_token.expose(), fields }).map_err(|_| Error::Protocol)?);
        let bearer = zeroize::Zeroizing::new(format!("Bearer {}", service_credential.expose()));
        let response = self
            .agent
            .post(self.server.endpoint(&format!("internal/v1/members/{operation}")).as_str())
            .header("Content-Type", "application/json")
            .header("Authorization", bearer.as_str())
            .config()
            .timeout_global(Some(CALL_TIMEOUT))
            .build()
            .send(&bytes[..])
            .map_err(|e| map_transport(&e))?;
        answer(response)
    }

    /// `POST /internal/v1/draft/linked-owners` with the Draft service credential.
    pub(crate) fn draft_linked_owners<T: serde::de::DeserializeOwned>(
        &self,
        credential: &Secret,
        product_installation_id: &str,
        subject: &Secret,
    ) -> Result<Option<T>> {
        let bytes = zeroize::Zeroizing::new(
            serde_json::to_vec(&serde_json::json!({
                "product_installation_id": product_installation_id,
                "subject_token": subject.expose(),
            }))
            .map_err(|_| Error::Protocol)?,
        );
        let bearer = zeroize::Zeroizing::new(format!("Bearer {}", credential.expose()));
        let response = self
            .agent
            .post(self.server.endpoint("internal/v1/draft/linked-owners").as_str())
            .header("Content-Type", "application/json")
            .header("Authorization", bearer.as_str())
            .config()
            .timeout_global(Some(CALL_TIMEOUT))
            .build()
            .send(&bytes[..])
            .map_err(|e| map_transport(&e))?;
        answer(response)
    }

    pub(crate) fn delegate(&self, access: &Secret, audience: &str) -> Result<Delegated> {
        let bearer = zeroize::Zeroizing::new(format!("Bearer {}", access.expose()));
        let body = zeroize::Zeroizing::new(serde_json::to_vec(&serde_json::json!({ "audience": audience })).map_err(|_| Error::Protocol)?);
        let response = self
            .agent
            .post(self.server.endpoint("native/delegate").as_str())
            .header("Content-Type", "application/json")
            .header("Authorization", bearer.as_str())
            .send(&body[..])
            .map_err(|e| map_transport(&e))?;
        answer(response)?.ok_or(Error::Protocol)
    }

    pub(crate) fn session(&self, access: &Secret) -> Result<SessionInfo> {
        let bearer = zeroize::Zeroizing::new(format!("Bearer {}", access.expose()));
        let response = self
            .agent
            .get(self.server.endpoint("native/session").as_str())
            .header("Authorization", bearer.as_str())
            .call()
            .map_err(|e| map_transport(&e))?;
        answer(response)?.ok_or(Error::Protocol)
    }

    pub(crate) fn staff_page(&self, access: &Secret, after: &str) -> Result<StaffPage> {
        let bearer = zeroize::Zeroizing::new(format!("Bearer {}", access.expose()));
        let response = self
            .agent
            .get(self.server.endpoint("native/admin/users").as_str())
            .query("after", after)
            .header("Authorization", bearer.as_str())
            .call()
            .map_err(|e| map_transport(&e))?;
        answer(response)?.ok_or(Error::Protocol)
    }
}

fn answer<T: serde::de::DeserializeOwned>(mut response: ureq::http::Response<ureq::Body>) -> Result<Option<T>> {
    let status = response.status().as_u16();
    let body = zeroize::Zeroizing::new(response.body_mut().with_config().limit(BODY_LIMIT).read_to_vec().map_err(|_| Error::Protocol)?);
    match status {
        204 if body.is_empty() => Ok(None),
        200 | 201 => serde_json::from_slice(&body).map(Some).map_err(|_| Error::Protocol),
        _ => Err(map_status(status, &body)),
    }
}

/// Maps a non-success answer. Redirects are never followed and are protocol errors.
pub fn map_status(status: u16, body: &[u8]) -> Error {
    let code = serde_json::from_slice::<ErrorBody>(body).ok().map(|b| b.error);
    match code.as_deref() {
        Some("invalid_request" | "rejected") => Error::Rejected,
        Some("not_permitted") if status == 403 => Error::Denied,
        Some("not_found") if status == 404 => Error::NotFound,
        Some("last_active_admin") if status == 409 => Error::LastActiveAdmin,
        Some("email_in_use") if status == 409 => Error::Conflict("email_in_use"),
        Some("staff_limit_reached") if status == 409 => Error::Conflict("staff_limit_reached"),
        Some("draft_link_limit_reached") if status == 409 => Error::Conflict("draft_link_limit_reached"),
        Some("recovery_not_ready") if status == 409 => Error::Conflict("recovery_not_ready"),
        Some("admin_required") if status == 403 => Error::Denied,
        Some("account_disabled") => Error::AccountDisabled,
        Some("device_revoked") => Error::DeviceRevoked,
        Some("expired") => Error::Expired,
        Some("unavailable" | "rate_limited") => Error::Unavailable,
        _ if matches!(status, 502..=504) => Error::Unavailable,
        _ => Error::Protocol,
    }
}

fn map_transport(e: &ureq::Error) -> Error {
    match e {
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) => Error::Untrusted,
        ureq::Error::Io(_) | ureq::Error::Timeout(_) | ureq::Error::HostNotFound | ureq::Error::ConnectionFailed => Error::Unreachable,
        _ => Error::Protocol,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::thread::{self, JoinHandle};
    use std::time::Instant;

    // Synthetic HTTP fixtures only; production Server parsing and TLS stay unchanged.
    pub(crate) fn loopback() -> (Transport, TcpListener) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let server = Server(Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap());
        let config = ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).timeout_global(Some(Duration::from_secs(2))).build();
        (Transport { server, agent: config.into() }, listener)
    }

    pub(crate) fn respond(
        listener: TcpListener,
        status: u16,
        reply: impl FnOnce(&serde_json::Value) -> String + Send + 'static,
    ) -> JoinHandle<(String, serde_json::Value)> {
        thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(3);
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
                    Err(e) => panic!("fixture did not receive a request: {e}"),
                }
            };
            stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            stream.set_write_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut reader = BufReader::new(&mut stream);
            let mut head = String::new();
            let mut length = None;
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = Some(value.trim().parse::<usize>().unwrap());
                }
                head.push_str(&line);
            }
            let length = length.unwrap();
            assert!(length < 16 * 1024);
            let mut bytes = vec![0; length];
            reader.read_exact(&mut bytes).unwrap();
            let body = serde_json::from_slice(&bytes).unwrap();
            let response = reply(&body);
            write!(
                stream,
                "HTTP/1.1 {status} Fixture\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
                response.len()
            )
            .unwrap();
            (head, body)
        })
    }

    #[test]
    fn module_aware_appends_capability_query() {
        let url = module_aware(Url::parse("https://example.invalid/manage/v1/plan").unwrap());
        assert_eq!(url.query(), Some("capabilities=modules.v1"));
    }
}
