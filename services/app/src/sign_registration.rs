//! Self-service Sign registration (`linchpin/contracts/sign/registration-v1.md`):
//! the calls to the licensing and Sign services, the small local record, and the
//! one state that the screens show. It adds no route and draws no page.
//!
//! An installation that needs a registration makes no call to either service
//! until an administrator registers.

use crate::firm_sign;
use crate::licence::Credential;
use crate::share::{self, Reply};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Publication details supplied by the operator after approval.
pub(crate) struct Policies {
    pub terms: String,
    pub privacy: String,
    pub version: String,
}

impl Policies {
    pub(crate) fn configured() -> Option<Self> {
        let url = |name| {
            let value = std::env::var(name).ok()?;
            let parsed = value.parse::<axum::http::Uri>().ok()?;
            (parsed.scheme_str() == Some("https") && parsed.authority().is_some_and(|a| !a.as_str().contains('@'))).then_some(value)
        };
        let version = std::env::var("LINCHPIN_SIGN_TERMS_VERSION").ok()?;
        if version.is_empty() || version.len() > 32 || !version.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')) {
            return None;
        }
        Some(Self { terms: url("LINCHPIN_SIGN_TERMS_URL")?, privacy: url("LINCHPIN_SIGN_PRIVACY_URL")?, version })
    }
}

const RECORD: &str = "registration.json";
/// The contract allows one state request in this time.
const ASK_AGAIN: Duration = Duration::from_secs(5);

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum OpsState {
    None,
    Pending,
    Expired,
    UnderReview,
    Active,
    MoveRequired,
    Moved,
    Suspended,
    Deactivated,
    Revoked,
    #[serde(other)]
    Unknown,
}

/// The licensing service's answer about this installation.
#[derive(Deserialize, Clone, Debug)]
pub struct Registration {
    pub state: OpsState,
    pub email: Option<String>,
    pub expires_at: Option<i64>,
    pub pending_email: Option<String>,
    pub contact: Option<String>,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum AccountState {
    Active,
    Suspended,
    Deactivated,
}

/// The Sign service's answer to `GET /v1/allowance`.
#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub struct Allowance {
    pub state: AccountState,
    pub used: u32,
    pub limit: Option<u32>,
    pub remaining: Option<u32>,
    pub resets_at: i64,
}

/// Why a call gave no answer to use.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CallError {
    InvalidEmail,
    /// Another credential holds this deployment.
    Conflict,
    RateLimited,
    /// The service has no registration, or it is switched off. Nothing was stored.
    NotAvailable,
    /// The call is not allowed in the current state.
    WrongState,
    MoveLimit,
    Denied,
    /// The typed code is not the emailed one.
    WrongCode {
        attempts_left: u32,
    },
    /// No code can be confirmed any more: send a new one.
    CodeSpent,
    CodeExpired,
    AttemptsUsed,
    InvalidCode,
    /// The new address has another account.
    EmailInUse,
    Unavailable,
}

/// The hosted services, as this installation sees them.
pub trait Hosted: Send + Sync + 'static {
    fn register(&self, email: &str) -> Result<Registration, CallError>;
    fn registration(&self) -> Result<Registration, CallError>;
    fn confirm(&self, code: &str) -> Result<Registration, CallError>;
    fn move_here(&self) -> Result<Registration, CallError>;
    fn deactivate(&self) -> Result<Registration, CallError>;
    fn allowance(&self, user: &str) -> Result<Allowance, CallError>;
}

/// What Sign is for this firm now. Every screen shows one of these.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum SignState {
    NotRegistered,
    /// A code was emailed and waits to be typed.
    CheckEmail {
        email: String,
    },
    CodeExpired {
        email: String,
    },
    ConfirmChange {
        email: String,
        expired: bool,
    },
    UnderReview {
        email: String,
        contact: Option<String>,
    },
    /// Registered, and the firm's own outgoing email is off.
    EmailNeeded {
        email: Option<String>,
    },
    /// Registered, and the Sign service does not answer for this firm yet.
    SigningNotReady {
        email: String,
    },
    Ready {
        email: Option<String>,
        /// Absent for a firm that was connected by hand and whose service gives no count.
        allowance: Option<Allowance>,
    },
    LimitReached {
        email: Option<String>,
        allowance: Allowance,
    },
    Suspended {
        email: Option<String>,
        contact: Option<String>,
    },
    /// The account is at another installation.
    Recovery {
        email: String,
        /// The address was confirmed here, so the account can move now.
        can_move: bool,
    },
    NotAvailableYet,
    Unavailable,
}

/// The status of the Signing step in Get started.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StepStatus {
    NotSetUp,
    CheckStatus,
    NeedsAttention,
    Done,
    Unavailable,
}

impl SignState {
    pub fn step(&self) -> StepStatus {
        match self {
            Self::NotRegistered => StepStatus::NotSetUp,
            Self::CheckEmail { .. } | Self::ConfirmChange { .. } | Self::UnderReview { .. } => StepStatus::CheckStatus,
            Self::CodeExpired { .. }
            | Self::EmailNeeded { .. }
            | Self::SigningNotReady { .. }
            | Self::LimitReached { .. }
            | Self::Suspended { .. }
            | Self::Recovery { .. } => StepStatus::NeedsAttention,
            Self::Ready { .. } => StepStatus::Done,
            Self::NotAvailableYet | Self::Unavailable => StepStatus::Unavailable,
        }
    }

    fn is_working(&self) -> bool {
        matches!(self, Self::Ready { .. } | Self::LimitReached { .. })
    }
}

#[derive(Serialize, Deserialize, Clone, Default)]
struct Record {
    email: String,
    /// Sign worked here once. Staff keep their records when it later stops.
    #[serde(default)]
    ready_once: bool,
}

type CachedRegistration = (Instant, Result<Registration, CallError>);

pub struct Registrar {
    hosted: Arc<dyn Hosted>,
    dir: PathBuf,
    /// False for an installation that was connected by hand before registration.
    required: bool,
    asked: Mutex<Option<CachedRegistration>>,
}

impl Registrar {
    pub fn new(hosted: Arc<dyn Hosted>, dir: PathBuf, required: bool) -> Self {
        Self { hosted, dir, required, asked: Mutex::new(None) }
    }

    /// Starts a registration, emails a new code, or asks to change the address.
    pub fn register(&self, email: &str) -> Result<(), CallError> {
        let email = email.trim();
        if !valid_email(email) {
            return Err(CallError::InvalidEmail);
        }
        let answer = self.hosted.register(email)?;
        let mut record = self.record().unwrap_or_default();
        if let Some(email) = &answer.email {
            record.email.clone_from(email);
        } else if answer.state != OpsState::Active || record.email.is_empty() {
            record.email = email.to_owned();
        }
        self.save(&record)?;
        self.remember(answer);
        Ok(())
    }

    /// Confirms the address with the code that the administrator typed.
    pub fn confirm(&self, code: &str) -> Result<(), CallError> {
        // People copy a code with the spaces around it.
        let code: String = code.chars().filter(|c| !c.is_whitespace()).collect();
        if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
            return Err(CallError::InvalidCode);
        }
        let code = zeroize::Zeroizing::new(code);
        match self.hosted.confirm(&code) {
            Ok(answer) => {
                self.remember(answer);
                Ok(())
            }
            Err(error) => {
                if matches!(error, CallError::CodeSpent | CallError::CodeExpired | CallError::AttemptsUsed) {
                    let mut asked = self.asked.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    if let Some((_, Ok(answer))) = asked.as_mut() {
                        match answer.state {
                            OpsState::Pending => answer.state = OpsState::Expired,
                            OpsState::Active if answer.pending_email.is_some() => answer.expires_at = Some(0),
                            _ => (),
                        }
                    }
                }
                Err(error)
            }
        }
    }

    pub fn move_here(&self) -> Result<(), CallError> {
        let answer = self.hosted.move_here()?;
        self.remember(answer);
        Ok(())
    }

    pub fn turn_off(&self) -> Result<(), CallError> {
        let answer = self.hosted.deactivate()?;
        self.remember(answer);
        Ok(())
    }

    /// Asks the services, when this installation may, and gives the state to show.
    pub fn state(&self, user: &str, mail_on: bool) -> SignState {
        let Some(mut record) = self.record() else {
            return if self.required { SignState::NotRegistered } else { self.connected_by_hand(user, mail_on) };
        };
        let state = match self.ask() {
            Ok(answer) => {
                if let Some(email) = answer.email.as_ref().filter(|e| **e != record.email && valid_email(e)) {
                    record.email.clone_from(email);
                    let _ = self.save(&record);
                }
                resolve(answer, &record.email, mail_on, || self.hosted.allowance(user))
            }
            Err(CallError::NotAvailable) => SignState::NotAvailableYet,
            Err(_) => SignState::Unavailable,
        };
        if state.is_working() && !record.ready_once {
            record.ready_once = true;
            let _ = self.save(&record);
        }
        state
    }

    /// True when a staff Sign page shows the request tools. An installation where Sign
    /// worked once keeps them, so that staff can still read and collect.
    pub fn staff_may_use(&self) -> bool {
        !self.required || self.record().is_some_and(|record| record.ready_once)
    }

    /// Firms added by hand do not need the allowance endpoint on older services.
    fn connected_by_hand(&self, user: &str, mail_on: bool) -> SignState {
        match self.hosted.allowance(user) {
            Err(CallError::Denied) => SignState::NotRegistered,
            Ok(allowance) if allowance.state != AccountState::Active || mail_on => counted(None, allowance),
            Ok(_) | Err(CallError::NotAvailable) if !mail_on => SignState::EmailNeeded { email: None },
            Err(CallError::NotAvailable) => SignState::Ready { email: None, allowance: None },
            _ => SignState::Unavailable,
        }
    }

    fn ask(&self) -> Result<Registration, CallError> {
        // Keep the lock for the request so concurrent page loads cannot exceed the rate limit.
        let mut asked = self.asked.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((at, answer)) = &*asked
            && at.elapsed() < ASK_AGAIN
        {
            return answer.clone();
        }
        let answer = self.hosted.registration();
        *asked = Some((Instant::now(), answer.clone()));
        answer
    }

    fn remember(&self, answer: Registration) {
        *self.asked.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((Instant::now(), Ok(answer)));
    }

    /// An unreadable record counts as present: the services then give the state.
    fn record(&self) -> Option<Record> {
        match std::fs::read(self.dir.join(RECORD)) {
            Ok(bytes) => Some(serde_json::from_slice(&bytes).unwrap_or_default()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => Some(Record::default()),
        }
    }

    fn save(&self, record: &Record) -> Result<(), CallError> {
        let bytes = serde_json::to_vec(record).map_err(|_| CallError::Unavailable)?;
        linchpin_sealed_store::atomic_write(&self.dir, &self.dir.join(RECORD), &bytes).map_err(|_| {
            log::warn!("Sign registration record was not saved");
            CallError::Unavailable
        })
    }
}

fn resolve(answer: Registration, saved: &str, mail_on: bool, allowance: impl FnOnce() -> Result<Allowance, CallError>) -> SignState {
    let email = answer.email.clone().unwrap_or_else(|| saved.to_owned());
    let contact = answer.contact.clone();
    match answer.state {
        OpsState::None | OpsState::Deactivated => SignState::NotRegistered,
        OpsState::Pending => SignState::CheckEmail { email },
        OpsState::Expired => SignState::CodeExpired { email },
        OpsState::UnderReview => SignState::UnderReview { email, contact },
        OpsState::MoveRequired => SignState::Recovery { email, can_move: true },
        OpsState::Moved => SignState::Recovery { email, can_move: false },
        OpsState::Suspended | OpsState::Revoked => SignState::Suspended { email: Some(email), contact },
        OpsState::Unknown => SignState::Unavailable,
        OpsState::Active if answer.pending_email.is_some() => SignState::ConfirmChange {
            email: answer.pending_email.unwrap_or_default(),
            expired: answer.expires_at.is_some_and(|at| u64::try_from(at).is_ok_and(|at| at <= crate::router::now_secs())),
        },
        OpsState::Active => match allowance() {
            Ok(allowance) if allowance.state == AccountState::Active && !mail_on => SignState::EmailNeeded { email: Some(email) },
            Ok(allowance) => counted(Some(email), allowance),
            Err(_) => SignState::SigningNotReady { email },
        },
    }
}

fn counted(email: Option<String>, allowance: Allowance) -> SignState {
    match allowance.state {
        AccountState::Suspended => SignState::Suspended { email, contact: None },
        AccountState::Deactivated => SignState::NotRegistered,
        AccountState::Active if allowance.remaining == Some(0) => SignState::LimitReached { email, allowance },
        AccountState::Active => SignState::Ready { email, allowance: Some(allowance) },
    }
}

/// The contract's bounds. The service checks the address again.
fn valid_email(s: &str) -> bool {
    s.len() <= 254
        && s.split_once('@').is_some_and(|(name, host)| !name.is_empty() && !host.is_empty() && !host.contains('@'))
        && !s.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// The two hosted services over HTTPS, with the installation's licensing credential.
pub struct HostedHttp {
    agent: ureq::Agent,
    ops: String,
    sign: String,
    terms_version: Option<String>,
    deployment_id: String,
    credential: Arc<Credential>,
}

impl HostedHttp {
    pub fn new(ops_origin: &str, sign_origin: &str, deployment_id: String, credential: Arc<Credential>) -> Result<Self, &'static str> {
        firm_sign::check_origin(ops_origin)?;
        firm_sign::check_origin(sign_origin)?;
        let config = ureq::Agent::config_builder()
            .proxy(None)
            .https_only(true)
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(5)))
            .timeout_global(Some(Duration::from_secs(20)))
            .http_status_as_error(false)
            .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
            .build();
        Ok(Self {
            agent: config.into(),
            ops: ops_origin.trim_end_matches('/').to_owned(),
            sign: sign_origin.trim_end_matches('/').to_owned(),
            terms_version: Policies::configured().map(|p| p.version),
            deployment_id,
            credential,
        })
    }

    fn ops(&self, route: &str, email: Option<&str>, code: Option<&str>) -> Result<Registration, CallError> {
        #[derive(Serialize)]
        struct Body<'a> {
            deployment: &'a str,
            credential: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            email: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            terms_version: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            code: Option<&'a str>,
        }
        let terms_version = if email.is_some() { Some(self.terms_version.as_deref().ok_or(CallError::NotAvailable)?) } else { None };
        let body = Body { deployment: &self.deployment_id, credential: self.credential.b64(), email, terms_version, code };
        let body = zeroize::Zeroizing::new(serde_json::to_vec(&body).map_err(|_| CallError::Unavailable)?);
        let sent = self
            .agent
            .post(format!("{}/v1/sign/{route}", self.ops))
            .header("content-type", "application/json")
            .header("user-agent", "linchpin-app")
            .send(&body[..]);
        answer(read(sent)?)
    }
}

impl Hosted for HostedHttp {
    fn register(&self, email: &str) -> Result<Registration, CallError> {
        self.ops("register", Some(email), None)
    }

    fn registration(&self) -> Result<Registration, CallError> {
        self.ops("registration", None, None)
    }

    fn confirm(&self, code: &str) -> Result<Registration, CallError> {
        self.ops("confirm", None, Some(code))
    }

    fn move_here(&self) -> Result<Registration, CallError> {
        self.ops("move", None, None)
    }

    fn deactivate(&self) -> Result<Registration, CallError> {
        self.ops("deactivate", None, None)
    }

    fn allowance(&self, user: &str) -> Result<Allowance, CallError> {
        if !firm_sign::valid_hex32(user) {
            return Err(CallError::Unavailable);
        }
        let auth = zeroize::Zeroizing::new(format!("Bearer {}", self.credential.b64()));
        let sent = self
            .agent
            .get(format!("{}/v1/allowance", self.sign))
            .header("authorization", auth.as_str())
            .header("x-linchpin-deployment", &self.deployment_id)
            .header("x-linchpin-user", user)
            .call();
        let reply = read(sent)?;
        match reply.status {
            200 => serde_json::from_slice(&reply.body).map_err(|_| CallError::Unavailable),
            403 => Err(CallError::Denied),
            404 => Err(CallError::NotAvailable),
            _ => Err(CallError::Unavailable),
        }
    }
}

fn read(sent: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<Reply, CallError> {
    let response = sent.map_err(|_| CallError::Unavailable)?;
    share::read_reply(response).map_err(|_| CallError::Unavailable)
}

/// The licensing service's status and error code, as the contract lists them.
fn answer(reply: Reply) -> Result<Registration, CallError> {
    #[derive(Deserialize)]
    struct Refusal {
        error: String,
        #[serde(default)]
        attempts_left: u32,
    }
    if reply.status == 200 {
        let answer: Registration = serde_json::from_slice(&reply.body).map_err(|_| CallError::Unavailable)?;
        let texts = [&answer.email, &answer.pending_email, &answer.contact];
        if texts.iter().any(|t| t.as_ref().is_some_and(|t| t.len() > 254 || t.chars().any(char::is_control))) {
            return Err(CallError::Unavailable);
        }
        return Ok(answer);
    }
    let refusal = serde_json::from_slice::<Refusal>(&reply.body).ok();
    let (code, attempts_left) = refusal.map(|r| (r.error, r.attempts_left)).unwrap_or_default();
    Err(match (reply.status, code.as_str()) {
        (400, "invalid_email") => CallError::InvalidEmail,
        (403, _) => CallError::Denied,
        // A server without the feature answers in plain text.
        (404, _) | (503, "registration_closed") => CallError::NotAvailable,
        (409, "deployment_conflict") => CallError::Conflict,
        (409, "wrong_code") => CallError::WrongCode { attempts_left },
        (409, "code_expired") => CallError::CodeExpired,
        (409, "too_many_attempts") => CallError::AttemptsUsed,
        (409, "no_code") => CallError::CodeSpent,
        (409, "email_in_use") => CallError::EmailInUse,
        (409, _) => CallError::WrongState,
        (429, "move_limit") => CallError::MoveLimit,
        (429, _) => CallError::RateLimited,
        _ => CallError::Unavailable,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read as _, Write as _};

    const USER: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const DEPLOYMENT: &str = "123e4567-e89b-12d3-a456-426614174000";

    /// A loopback server that gives the next scripted reply to each request and keeps the requests.
    fn server(replies: Vec<(u16, &'static str)>) -> (HostedHttp, Arc<Mutex<Vec<String>>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let origin = format!("http://{}", listener.local_addr().expect("address"));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        std::thread::spawn(move || {
            for (status, body) in replies {
                let Ok((mut stream, _)) = listener.accept() else { return };
                let mut request = Vec::new();
                let mut chunk = [0u8; 4096];
                loop {
                    let n = stream.read(&mut chunk).unwrap_or(0);
                    request.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&request);
                    let complete = text.split_once("\r\n\r\n").is_some_and(|(head, body)| {
                        let length = head
                            .to_ascii_lowercase()
                            .split_once("content-length:")
                            .and_then(|(_, rest)| rest.split_once("\r\n").map_or(rest, |(n, _)| n).trim().parse::<usize>().ok());
                        body.len() >= length.unwrap_or(0)
                    });
                    if n == 0 || complete {
                        break;
                    }
                }
                log.lock().unwrap().push(String::from_utf8_lossy(&request).into_owned());
                let head = format!("HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len());
                let _ = stream.write_all(format!("{head}{body}").as_bytes());
            }
        });
        let file = tempfile::tempdir().unwrap();
        let credential = crate::licence::load_or_create_credential(&file.path().join("credential")).expect("credential");
        // `new` allows only https.
        let agent = ureq::Agent::config_builder().proxy(None).http_status_as_error(false).build().into();
        let hosted = HostedHttp {
            agent,
            ops: origin.clone(),
            sign: origin,
            terms_version: Some("synthetic-test".into()),
            deployment_id: DEPLOYMENT.into(),
            credential: Arc::new(credential),
        };
        (hosted, seen)
    }

    fn registrar(replies: Vec<(u16, &'static str)>, required: bool) -> (Registrar, Arc<Mutex<Vec<String>>>, tempfile::TempDir) {
        let (hosted, seen) = server(replies);
        let dir = tempfile::tempdir().unwrap();
        (Registrar::new(Arc::new(hosted), dir.path().to_owned(), required), seen, dir)
    }

    const PENDING: &str = r#"{"state":"pending","email":"admin@example.test","expires_at":1798848000}"#;
    const ACTIVE: &str = r#"{"state":"active","email":"admin@example.test","later_field":true}"#;
    const THREE_USED: &str = r#"{"state":"active","plan":"free","used":3,"limit":10,"remaining":7,"resets_at":1801526400,"observed_at":1798761600}"#;
    const ALL_USED: &str = r#"{"state":"active","plan":"free","used":10,"limit":10,"remaining":0,"resets_at":1801526400,"observed_at":1798761600}"#;

    #[test]
    fn nothing_is_sent_before_an_administrator_registers() {
        let (registrar, seen, _dir) = registrar(vec![], true);
        assert_eq!(registrar.state(USER, true), SignState::NotRegistered);
        assert!(!registrar.staff_may_use());
        assert_eq!(registrar.register("not an address"), Err(CallError::InvalidEmail));
        assert!(seen.lock().unwrap().is_empty());
    }

    #[test]
    fn registration_sends_only_what_the_contract_lists_and_waits_for_the_code() {
        let (registrar, seen, _dir) = registrar(vec![(200, PENDING)], true);
        registrar.register(" admin@example.test ").unwrap();
        // The answer to `register` is new enough to show without a second request.
        assert_eq!(registrar.state(USER, true), SignState::CheckEmail { email: "admin@example.test".into() });
        let requests = seen.lock().unwrap();
        assert_eq!(requests.len(), 1);
        assert!(requests[0].starts_with("POST /v1/sign/register "));
        let body: serde_json::Value = serde_json::from_str(requests[0].split_once("\r\n\r\n").unwrap().1).unwrap();
        let mut keys: Vec<_> = body.as_object().unwrap().keys().collect();
        keys.sort();
        assert_eq!(keys, ["credential", "deployment", "email", "terms_version"]);
    }

    #[test]
    fn a_typed_code_is_sent_without_its_spaces_and_an_accepted_one_shows_the_account() {
        let (registrar, seen, _dir) = registrar(vec![(200, PENDING), (200, ACTIVE), (200, THREE_USED)], true);
        registrar.register("admin@example.test").unwrap();
        assert_eq!(registrar.confirm("12345"), Err(CallError::InvalidCode));
        registrar.confirm(" 482 913 ").unwrap();
        assert!(matches!(registrar.state(USER, true), SignState::Ready { .. }));
        let requests = seen.lock().unwrap();
        assert!(requests[1].starts_with("POST /v1/sign/confirm "), "a short code sends nothing");
        let body: serde_json::Value = serde_json::from_str(requests[1].split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(body["code"], "482913");
        assert!(body.get("email").is_none());
    }

    #[test]
    fn a_spent_code_shows_that_a_new_code_is_needed_without_polling_again() {
        let refusal = r#"{"error":"too_many_attempts"}"#;
        let (registrar, seen, _dir) = registrar(vec![(200, PENDING), (409, refusal)], true);
        registrar.register("admin@example.test").unwrap();
        assert_eq!(registrar.confirm("000000"), Err(CallError::AttemptsUsed));
        assert_eq!(registrar.state(USER, true), SignState::CodeExpired { email: "admin@example.test".into() });
        assert_eq!(seen.lock().unwrap().len(), 2);
    }

    #[test]
    fn a_wrong_code_can_be_followed_by_resend_and_a_repeat_confirmation() {
        let wrong = r#"{"error":"wrong_code","attempts_left":4}"#;
        let (registrar, seen, _dir) = registrar(vec![(200, PENDING), (409, wrong), (200, PENDING), (200, ACTIVE), (200, ACTIVE)], true);
        registrar.register("admin@example.test").unwrap();
        assert_eq!(registrar.confirm("000000"), Err(CallError::WrongCode { attempts_left: 4 }));
        registrar.register("admin@example.test").unwrap();
        registrar.confirm("482913").unwrap();
        registrar.confirm("482913").unwrap(); // The same installation can confirm again safely.
        let requests = seen.lock().unwrap();
        assert_eq!(requests.iter().filter(|request| request.starts_with("POST /v1/sign/register ")).count(), 2);
        assert_eq!(requests.iter().filter(|request| request.starts_with("POST /v1/sign/confirm ")).count(), 3);
    }

    #[test]
    fn a_service_without_registration_stores_nothing_here() {
        for (status, body) in [(404, "404 page not found\n"), (503, r#"{"error":"registration_closed"}"#)] {
            let (registrar, _seen, dir) = registrar(vec![(status, body)], true);
            assert_eq!(registrar.register("admin@example.test"), Err(CallError::NotAvailable));
            assert!(!dir.path().join(RECORD).exists());
        }
    }

    #[test]
    fn ready_needs_the_account_the_sign_service_and_outgoing_email() {
        let email = || "admin@example.test".to_owned();
        let active = || serde_json::from_str::<Registration>(ACTIVE).unwrap();
        let free = || Ok(serde_json::from_str::<Allowance>(THREE_USED).unwrap());
        assert_eq!(resolve(active(), "", false, free), SignState::EmailNeeded { email: Some(email()) });
        assert_eq!(resolve(active(), "", true, || Err(CallError::Unavailable)), SignState::SigningNotReady { email: email() });
        assert!(matches!(resolve(active(), "", true, free), SignState::Ready { .. }));
        let full = resolve(active(), "", true, || Ok(serde_json::from_str(ALL_USED).unwrap()));
        assert!(matches!(full, SignState::LimitReached { .. }));
        assert_eq!(full.step(), StepStatus::NeedsAttention);
    }

    #[test]
    fn every_licensing_state_has_its_own_screen_state() {
        for (state, step) in [
            ("none", StepStatus::NotSetUp),
            ("deactivated", StepStatus::NotSetUp),
            ("pending", StepStatus::CheckStatus),
            ("under_review", StepStatus::CheckStatus),
            ("expired", StepStatus::NeedsAttention),
            ("move_required", StepStatus::NeedsAttention),
            ("moved", StepStatus::NeedsAttention),
            ("suspended", StepStatus::NeedsAttention),
            ("revoked", StepStatus::NeedsAttention),
            ("a_later_state", StepStatus::Unavailable),
        ] {
            let answer: Registration = serde_json::from_value(serde_json::json!({ "state": state })).unwrap();
            let shown = resolve(answer, "admin@example.test", true, || panic!("{state}: only an active account asks the Sign service"));
            assert_eq!(shown.step(), step, "{state}");
        }
    }

    #[test]
    fn staff_keep_the_sign_page_after_the_account_stops() {
        let (hosted, _) = server(vec![(200, ACTIVE), (200, THREE_USED)]);
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(RECORD), br#"{"email":"admin@example.test"}"#).unwrap();
        let first = Registrar::new(Arc::new(hosted), dir.path().to_owned(), true);
        assert!(!first.staff_may_use());
        assert!(matches!(first.state(USER, true), SignState::Ready { .. }));
        assert!(first.staff_may_use());
        // A restart, with both services gone.
        let (gone, _) = server(vec![]);
        let later = Registrar::new(Arc::new(gone), dir.path().to_owned(), true);
        assert!(later.staff_may_use());
    }

    #[test]
    fn a_firm_that_was_connected_by_hand_keeps_working() {
        let working = |reply: (u16, &'static str)| registrar(vec![reply], false).0.state(USER, true);
        assert!(matches!(working((200, THREE_USED)), SignState::Ready { allowance: Some(_), .. }));
        // An earlier Sign service has no such route.
        assert!(matches!(working((404, r#"{"error":"not_found"}"#)), SignState::Ready { allowance: None, .. }));
        assert_eq!(working((403, r#"{"error":"access_denied"}"#)), SignState::NotRegistered);
        assert_eq!(working((503, r#"{"error":"admission_unavailable"}"#)), SignState::Unavailable);
    }

    #[test]
    fn refusals_keep_their_meaning() {
        for (status, body, expected) in [
            (400, r#"{"error":"invalid_email"}"#, CallError::InvalidEmail),
            (409, r#"{"error":"wrong_code","attempts_left":3}"#, CallError::WrongCode { attempts_left: 3 }),
            (409, r#"{"error":"code_expired"}"#, CallError::CodeExpired),
            (409, r#"{"error":"no_code"}"#, CallError::CodeSpent),
            (409, r#"{"error":"email_in_use"}"#, CallError::EmailInUse),
            (409, r#"{"error":"deployment_conflict"}"#, CallError::Conflict),
            (409, r#"{"error":"not_verified"}"#, CallError::WrongState),
            (429, r#"{"error":"rate_limited"}"#, CallError::RateLimited),
            (429, r#"{"error":"move_limit"}"#, CallError::MoveLimit),
            (503, r#"{"error":"unavailable"}"#, CallError::Unavailable),
            (200, "not json", CallError::Unavailable),
        ] {
            let (hosted, _) = server(vec![(status, body)]);
            assert_eq!(hosted.move_here().map(|_| ()), Err(expected), "{status} {body}");
        }
    }
}
