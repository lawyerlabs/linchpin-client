//! The two access boundaries of the HTTP service: Auth, and the plugin service that
//! holds the Draft approval, the staff access list and the licence.

use std::time::Duration;

use linchpin_auth_client::Secret;
use linchpin_auth_client::admission::{AdmissionError, DraftAdmission, DraftGrant, DraftOperation, LinkedOwner, Phase};
use serde::Deserialize;

use crate::ids::Id;

const REPLY_LIMIT: u64 = 4096;

/// Auth decisions for `linchpin:draft:staff`.
pub trait Auth: Send + Sync + 'static {
    fn check(
        &self,
        subject: &Secret,
        operation: DraftOperation,
        phase: Phase,
        target: &str,
        owner: Option<&str>,
    ) -> Result<DraftGrant, AdmissionError>;
    fn linked_owners(&self, subject: &Secret) -> Result<Vec<LinkedOwner>, AdmissionError>;
}

impl Auth for DraftAdmission {
    fn check(
        &self,
        subject: &Secret,
        operation: DraftOperation,
        phase: Phase,
        target: &str,
        owner: Option<&str>,
    ) -> Result<DraftGrant, AdmissionError> {
        DraftAdmission::check(self, subject, operation, phase, target, owner)
    }
    fn linked_owners(&self, subject: &Secret) -> Result<Vec<LinkedOwner>, AdmissionError> {
        DraftAdmission::linked_owners(self, subject)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PluginAccess {
    pub access: bool,
    pub licence_active: bool,
    /// The person may import and publish firm templates.
    pub templates: bool,
}

pub trait Plugins: Send + Sync + 'static {
    /// `None` is any failure to get an answer; the caller refuses the request.
    fn access(&self, staff: &Id) -> Option<PluginAccess>;
}

/// `POST /service/v1/apps/draft/access` of the plugin service.
pub struct PluginService {
    http: ureq::Agent,
    url: String,
    credential: Secret,
}

impl PluginService {
    /// `origin` is a loopback origin; see `config.rs`.
    pub fn new(origin: &str, credential: Secret) -> Self {
        let http = ureq::Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(5)))
            .build()
            .into();
        Self { http, url: format!("{}/service/v1/apps/draft/access", origin.trim_end_matches('/')), credential }
    }
}

impl Plugins for PluginService {
    fn access(&self, staff: &Id) -> Option<PluginAccess> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Reply {
            access: bool,
            #[serde(default)]
            licence: serde_json::Value,
            #[serde(default)]
            templates: bool,
        }
        let body = serde_json::to_vec(&serde_json::json!({"staff": staff})).ok()?;
        let mut reply = self
            .http
            .post(&self.url)
            .header("content-type", "application/json")
            .header("x-linchpin-draft-templates", "1")
            .header("authorization", format!("Bearer {}", self.credential.expose()))
            .send(&body[..])
            .ok()?;
        if reply.status().as_u16() != 200 {
            return None;
        }
        let bytes = reply.body_mut().with_config().limit(REPLY_LIMIT).read_to_vec().ok()?;
        let reply: Reply = serde_json::from_slice(&bytes).ok()?;
        Some(PluginAccess { access: reply.access, licence_active: reply.licence == "active", templates: reply.templates })
    }
}
