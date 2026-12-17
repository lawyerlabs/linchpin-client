//! Bounded read projection for the AI service activity response.

use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::fmt;

const MAX_BODY_BYTES: usize = 512 * 1024;
const MAX_RETAINED: usize = 1024;

/// Original synthetic records in the same shape as the service response.
pub(crate) const FIXTURE_RESPONSE: &[u8] = br#"{
    "events": [{"at":"2026-12-12T15:00:00Z","action":"connect","provider":"openai"}],
    "synthetic_runs": [{"at":"2026-12-12T15:01:00Z","provider":"openai","succeeded":true}]
}"#;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    OpenAi,
    OpenRouter,
}

impl Provider {
    pub fn name(self) -> &'static str {
        match self {
            Self::OpenAi => "OpenAI",
            Self::OpenRouter => "OpenRouter",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ConnectionAction {
    Connect,
    Rotate,
    Disconnect,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ConnectionEvent {
    pub at: DateTime<Utc>,
    pub action: ConnectionAction,
    pub provider: Provider,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SyntheticOutcome {
    pub at: DateTime<Utc>,
    pub provider: Provider,
    pub succeeded: bool,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Activity {
    pub events: Vec<ConnectionEvent>,
    #[serde(default)]
    pub synthetic_runs: Vec<SyntheticOutcome>,
}

/// Fixed diagnostic text keeps response content out of errors.
#[derive(Debug)]
pub struct InvalidActivity;

impl fmt::Display for InvalidActivity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Invalid AI activity response")
    }
}

impl std::error::Error for InvalidActivity {}

impl Activity {
    pub fn decode(body: &[u8]) -> Result<Self, InvalidActivity> {
        if body.len() > MAX_BODY_BYTES {
            return Err(InvalidActivity);
        }
        let activity: Self = serde_json::from_slice(body).map_err(|_| InvalidActivity)?;
        if activity.events.len() > MAX_RETAINED || activity.synthetic_runs.len() > MAX_RETAINED {
            return Err(InvalidActivity);
        }
        Ok(activity)
    }
}

/// Transport for the private staff endpoint. The Auth host supplies a
/// deployment origin and a credential scoped to the AI service.
pub struct AiReadClient {
    authority: ureq::http::uri::Authority,
    agent: ureq::Agent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivityReadError {
    InvalidOrigin,
    SignInRequired,
    Denied,
    Unavailable,
    Transport,
    InvalidResponse,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyntheticModelTestOutcome {
    Completion,
    AccessOnly,
    Failed,
    TargetUnavailable,
    StaleResult,
}

impl AiReadClient {
    pub fn new(origin: &str) -> Result<Self, ActivityReadError> {
        use std::time::Duration;
        use ureq::http::uri::Scheme;

        let uri = origin.parse::<ureq::http::Uri>().map_err(|_| ActivityReadError::InvalidOrigin)?;
        if uri.scheme() != Some(&Scheme::HTTPS) || uri.path() != "/" || uri.query().is_some() {
            return Err(ActivityReadError::InvalidOrigin);
        }
        let authority = uri.authority().filter(|value| !value.as_str().contains('@')).ok_or(ActivityReadError::InvalidOrigin)?;
        let root = format!("https://{authority}");
        if origin.strip_suffix('/').unwrap_or(origin) != root {
            return Err(ActivityReadError::InvalidOrigin);
        }
        let tls = ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
        let agent = ureq::Agent::config_builder()
            .https_only(true)
            .proxy(None)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(10)))
            .tls_config(tls)
            .build()
            .into();
        Ok(Self { authority: authority.clone(), agent })
    }

    /// Read once on a worker thread. The credential is held only in the
    /// request, and response bodies and transport errors are never logged. The
    /// HTTP transport requires an ASCII bearer credential.
    pub fn read(&self, bearer: &str) -> Result<Activity, ActivityReadError> {
        let body = self.get("/v1/admin/ai/activity", bearer)?;
        Activity::decode(&body).map_err(|_| ActivityReadError::InvalidResponse)
    }

    pub fn read_models(&self, bearer: &str) -> Result<ModelConfiguration, ActivityReadError> {
        ModelConfiguration::decode(&self.get("/v1/admin/ai/models", bearer)?)
    }

    pub fn read_providers(&self, bearer: &str) -> Result<ProviderConnections, ActivityReadError> {
        let body = self.get("/v1/admin/ai/providers", bearer)?;
        let connections: ProviderConnections = serde_json::from_slice(&body).map_err(|_| ActivityReadError::InvalidResponse)?;
        match connections.providers.as_slice() {
            [] | [_] | [Provider::OpenAi, Provider::OpenRouter] | [Provider::OpenRouter, Provider::OpenAi] => Ok(connections),
            _ => Err(ActivityReadError::InvalidResponse),
        }
    }

    fn get(&self, path: &'static str, bearer: &str) -> Result<Vec<u8>, ActivityReadError> {
        let (endpoint, credential) = self.authorized_endpoint(path, bearer)?;
        let response =
            self.agent.get(endpoint).header(ureq::http::header::AUTHORIZATION, credential).call().map_err(|_| ActivityReadError::Transport)?;
        match response.status().as_u16() {
            401 => return Err(ActivityReadError::SignInRequired),
            403 => return Err(ActivityReadError::Denied),
            503 => return Err(ActivityReadError::Unavailable),
            200 => {}
            _ => return Err(ActivityReadError::InvalidResponse),
        }
        Self::json_body(response)
    }

    /// Exercise the local stub without changing provider or model policy.
    pub fn test_synthetic_model(&self, bearer: &str, model_id: &str) -> Result<SyntheticModelTestOutcome, ActivityReadError> {
        use SyntheticModelTestOutcome::{AccessOnly, Completion, Failed, StaleResult, TargetUnavailable};

        if !matches!(self.authority.host(), "127.0.0.1" | "[::1]") {
            return Err(ActivityReadError::InvalidOrigin);
        }
        let (endpoint, credential) = self.authorized_endpoint("/v1/admin/ai/model-tests", bearer)?;
        let response = self
            .agent
            .post(endpoint)
            .header(ureq::http::header::AUTHORIZATION, credential)
            .send_form([("model_id", model_id)])
            .map_err(|_| ActivityReadError::Transport)?;
        let status = response.status().as_u16();
        match status {
            401 => return Err(ActivityReadError::SignInRequired),
            403 => return Err(ActivityReadError::Denied),
            503 => return Err(ActivityReadError::Unavailable),
            200 | 409 | 502 => {}
            _ => return Err(ActivityReadError::InvalidResponse),
        }

        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct TestResponse {
            synthetic: bool,
            outcome: String,
        }

        let body = Self::json_body(response)?;
        let result: TestResponse = serde_json::from_slice(&body).map_err(|_| ActivityReadError::InvalidResponse)?;
        match (status, result.synthetic, result.outcome.as_str()) {
            (200, true, "simulated_completion") => Ok(Completion),
            (502, true, "simulated_access_only") => Ok(AccessOnly),
            (502, true, "simulation_failed") => Ok(Failed),
            (409, true, "target_unavailable") => Ok(TargetUnavailable),
            (409, true, "stale_result") => Ok(StaleResult),
            _ => Err(ActivityReadError::InvalidResponse),
        }
    }

    fn authorized_endpoint(&self, path: &'static str, bearer: &str) -> Result<(ureq::http::Uri, ureq::http::HeaderValue), ActivityReadError> {
        let endpoint = ureq::http::Uri::builder()
            .scheme(ureq::http::uri::Scheme::HTTPS)
            .authority(self.authority.clone())
            .path_and_query(path)
            .build()
            .map_err(|_| ActivityReadError::InvalidOrigin)?;
        if bearer.is_empty() || bearer.len() > 4096 || !bearer.bytes().all(|byte| byte.is_ascii_graphic() && byte != b',') {
            return Err(ActivityReadError::SignInRequired);
        }
        let mut credential = ureq::http::HeaderValue::from_str(&format!("Bearer {bearer}")).map_err(|_| ActivityReadError::SignInRequired)?;
        credential.set_sensitive(true);
        Ok((endpoint, credential))
    }

    fn json_body(mut response: ureq::http::Response<ureq::Body>) -> Result<Vec<u8>, ActivityReadError> {
        if response.headers().get(ureq::http::header::CONTENT_TYPE).and_then(|value| value.to_str().ok()) != Some("application/json") {
            return Err(ActivityReadError::InvalidResponse);
        }
        let body =
            response.body_mut().with_config().limit(MAX_BODY_BYTES as u64 + 1).read_to_vec().map_err(|_| ActivityReadError::InvalidResponse)?;
        if body.len() > MAX_BODY_BYTES {
            return Err(ActivityReadError::InvalidResponse);
        }
        Ok(body)
    }
}

/// Saved connection names projected by the AI service.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderConnections {
    pub providers: Vec<Provider>,
}

/// Model configuration as projected by the AI service, without connection
/// references, route bindings, or credential generations.
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ModelConfiguration {
    pub synthetic: bool,
    pub catalog: Vec<CatalogModel>,
    pub surfaces: Vec<ModelSurface>,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CatalogModel {
    pub id: String,
    pub label: String,
    pub model: String,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ModelSurface {
    pub id: String,
    pub granted: Vec<String>,
    #[serde(deserialize_with = "Option::deserialize")]
    pub assignment: Option<ModelAssignment>,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ModelAssignment {
    pub model_id: String,
    pub connection_available: bool,
}

impl ModelConfiguration {
    pub fn decode(body: &[u8]) -> Result<Self, ActivityReadError> {
        if body.len() > MAX_BODY_BYTES {
            return Err(ActivityReadError::InvalidResponse);
        }
        serde_json::from_slice(body).map_err(|_| ActivityReadError::InvalidResponse)
    }
}

/// A read operation bound by the host to one staff session. It must obtain
/// only a current credential for that session, and return sign-in required
/// after revocation. The host clears or replaces it on identity changes.
pub struct AiReader<T> {
    synthetic: bool,
    read: std::sync::Arc<dyn Fn() -> Result<T, ActivityReadError> + Send + Sync>,
}

pub type ActivityReader = AiReader<Activity>;
pub type ModelReader = AiReader<ModelConfiguration>;
pub type ProviderReader = AiReader<ProviderConnections>;

impl<T> AiReader<T> {
    pub fn authenticated(read: impl Fn() -> Result<T, ActivityReadError> + Send + Sync + 'static) -> Self {
        Self { synthetic: false, read: std::sync::Arc::new(read) }
    }

    pub fn synthetic(read: impl Fn() -> Result<T, ActivityReadError> + Send + Sync + 'static) -> Self {
        Self { synthetic: true, read: std::sync::Arc::new(read) }
    }
}

type ReadResult<T> = Result<T, ActivityReadError>;

pub(crate) enum SessionReadState<T> {
    Idle,
    Loading(std::sync::mpsc::Receiver<ReadResult<T>>),
    Loaded(T),
    Failed(ActivityReadError),
}

pub(crate) struct SessionRead<T> {
    reader: AiReader<T>,
    pub(crate) state: SessionReadState<T>,
}

impl<T: Send + 'static> SessionRead<T> {
    pub(crate) fn new(reader: AiReader<T>) -> Self {
        Self { reader, state: SessionReadState::Idle }
    }

    pub(crate) fn is_synthetic(&self) -> bool {
        self.reader.synthetic
    }

    pub(crate) fn start(&mut self, ctx: egui::Context) {
        if matches!(self.state, SessionReadState::Loading(_)) {
            return;
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        let read = self.reader.read.clone();
        self.state = match std::thread::Builder::new().name("admin-ai-read".into()).spawn(move || {
            if sender.send(read()).is_ok() {
                ctx.request_repaint();
            }
        }) {
            Ok(_) => SessionReadState::Loading(receiver),
            Err(_) => SessionReadState::Failed(ActivityReadError::Transport),
        };
    }

    pub(crate) fn poll(&mut self, ctx: &egui::Context) {
        use std::sync::mpsc::TryRecvError;
        let SessionReadState::Loading(receiver) = &self.state else {
            return;
        };
        self.state = match receiver.try_recv() {
            Ok(Ok(activity)) => SessionReadState::Loaded(activity),
            Ok(Err(error)) => SessionReadState::Failed(error),
            Err(TryRecvError::Disconnected) => SessionReadState::Failed(ActivityReadError::Transport),
            Err(TryRecvError::Empty) => {
                // The worker wakes the window on delivery. The paced fallback
                // also notices a worker exit without a result.
                ctx.request_repaint_after(std::time::Duration::from_millis(250));
                return;
            }
        };
    }
}
