//! Verify an opaque company and matter selection against the installed Register service.
use crate::{
    draft::DraftExchange,
    router::session_cookie,
    share::{HttpForward, Method, ShareForward, Upstream, is_loopback_origin},
};
use axum::http::{HeaderMap, StatusCode as Code};
use linchpin_auth_client::{Secret, Server, Trust, session_bridge::SessionBridge};
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, sync::Arc, time::Duration};

use linchpin_auth_client::admission::REGISTER_STAFF_AUDIENCE as AUDIENCE;
const PATH: &str = "/staff/v1/matters/resolve";
const MAX_REPLY: u64 = 512;
const WAIT: Duration = Duration::from_secs(4);
const DENIED: Code = Code::FORBIDDEN;
static LOOKUPS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);

/// One installed Register connection. The browser selects only a company and matter.
pub struct Register {
    exchange: Arc<dyn DraftExchange>,
    forward: Arc<dyn ShareForward>,
}

#[derive(Serialize)]
struct Lookup<'a> {
    company: &'a str,
    matter: &'a str,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Resolved {
    matter: String,
    revision: String,
}

fn lower_hex(value: &str, length: usize) -> bool {
    value.len() == length && value.bytes().all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

pub(super) fn valid_company(value: &str) -> bool {
    lower_hex(value, 32)
}

pub(super) fn valid_matter(value: &str) -> bool {
    value.len() == 36
        && value != "00000000-0000-0000-0000-000000000000"
        && value.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'),
        })
}

impl Register {
    /// Load the optional loopback origin and the dedicated Register staff exchange credential.
    pub fn configured(server: Server, trust: &Trust, firm: &str) -> Option<Arc<Self>> {
        let origin = std::env::var("LINCHPIN_CHAT_REGISTER_ORIGIN").ok()?;
        let credential_file = PathBuf::from(std::env::var_os("LINCHPIN_CHAT_REGISTER_CREDENTIAL_FILE")?);
        if !is_loopback_origin(&origin) || !credential_file.is_absolute() || !firm.strip_prefix("lpa_").is_some_and(|id| lower_hex(id, 32)) {
            return None;
        }
        let credential = super::credential(&credential_file)?;
        let exchange = SessionBridge::new(server, trust, credential, AUDIENCE, firm).ok()?;
        let forward = HttpForward::with_limit(&origin, MAX_REPLY);
        Some(Arc::new(Self::new(Arc::new(exchange), Arc::new(forward))))
    }

    /// Supply the Register-specific delegation and forwarding implementations.
    pub fn new(exchange: Arc<dyn DraftExchange>, forward: Arc<dyn ShareForward>) -> Self {
        Self { exchange, forward }
    }

    /// Resolve only for the currently admitted actor. No matter fields reach the app.
    pub(super) async fn resolve(&self, headers: &HeaderMap, actor: &str, company: &str, matter: &str) -> Result<String, Code> {
        if !valid_company(company) || !valid_matter(matter) || !lower_hex(actor, 32) {
            return Err(DENIED);
        }
        let session = Secret::from_string(session_cookie(headers).ok_or(DENIED)?);
        let body = serde_json::to_vec(&Lookup { company, matter }).map_err(|_| DENIED)?;
        let slot = LOOKUPS.try_acquire().map_err(|_| DENIED)?;
        let (expected_actor, expected_matter) = (actor.to_owned(), matter.to_owned());
        let (exchange, forward) = (Arc::clone(&self.exchange), Arc::clone(&self.forward));
        let task = tokio::task::spawn_blocking(move || {
            let _slot = slot;
            let (delegated, user) = exchange.delegate(session).map_err(|_| DENIED)?;
            if user != expected_actor || delegated.expose().is_empty() {
                return Err(DENIED);
            }
            let reply = forward
                .forward(Upstream {
                    method: Method::Post,
                    path: PATH.into(),
                    content_type: "application/json",
                    bearer: delegated.expose().to_owned(),
                    headers: Vec::new(),
                    body: body.into(),
                })
                .map_err(|_| DENIED)?;
            if reply.status != Code::OK.as_u16() || reply.body.len() as u64 > MAX_REPLY {
                return Err(DENIED);
            }
            let response: Resolved = serde_json::from_slice(&reply.body).map_err(|_| DENIED)?;
            if response.matter != expected_matter || !lower_hex(&response.revision, 64) {
                return Err(DENIED);
            }
            Ok(response.revision)
        });
        tokio::time::timeout(WAIT, task).await.map_err(|_| DENIED)?.map_err(|_| DENIED)?
    }
}

#[derive(Clone)]
pub(super) struct Selection {
    company: String,
    matter: String,
    revision: String,
    pub(super) project: String,
}

fn project_id(company: &str, matter: &str, revision: &str) -> String {
    super::session_tag(&format!("assistant-register\0{company}\0{matter}\0{revision}"))
}

impl Selection {
    pub(super) async fn select(
        gateway: &super::AssistantGateway,
        headers: &HeaderMap,
        actor: &str,
        company: String,
        matter: String,
    ) -> Result<Self, Code> {
        let register = gateway.register.as_ref().ok_or(DENIED)?;
        let revision = register.resolve(headers, actor, &company, &matter).await?;
        let project = project_id(&company, &matter, &revision);
        Ok(Self { company, matter, revision, project })
    }

    pub(super) async fn verify(&self, gateway: &super::AssistantGateway, headers: &HeaderMap, actor: &str) -> Result<(), Code> {
        let register = gateway.register.as_ref().ok_or(DENIED)?;
        let current = register.resolve(headers, actor, &self.company, &self.matter).await?;
        if current != self.revision {
            return Err(DENIED);
        }
        Ok(())
    }
}

pub(super) fn controls(selection: Option<&Selection>, fields: &str) -> String {
    let button = super::Button::quiet("Start matter chat").sends("action", "matter");
    let status = selection.map_or(String::new(), |s| format!("<p>Register matter {}. Start new chat to leave this matter.</p>", s.matter));
    format!(
        r#"{status}<details><summary>Choose a synthetic Register matter</summary>
        <form method="post" action="{}">{fields}
        <input type="hidden" name="question" value=""><input type="hidden" name="source" value="">
        <div class="field-row"><label>Company ID <input name="company" maxlength="32" required></label>
        <label>Matter ID <input name="matter" maxlength="36" required></label></div>
        <p>Starts an empty chat. Only sample excerpts are sent to the model.</p>{button}</form></details>"#,
        super::PANEL
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::share::{ForwardError, Reply};
    use linchpin_auth_client::Error;
    use serde_json::{Value, json};
    use std::sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    };

    const COMPANY: &str = "0123456789abcdef0123456789abcdef";
    const MATTER: &str = "01234567-89ab-4cde-8f01-23456789abcd";
    const ACTOR: &str = "11111111111111111111111111111111";
    const OTHER: &str = "22222222222222222222222222222222";
    const SESSION: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const DELEGATED: &str = "synthetic-register-token";

    struct Exchange(&'static str);
    impl DraftExchange for Exchange {
        fn delegate(&self, token: Secret) -> linchpin_auth_client::Result<(Secret, String)> {
            if token.expose() != SESSION {
                return Err(Error::Rejected);
            }
            Ok((Secret::from_string(DELEGATED.into()), self.0.into()))
        }
    }

    struct Forward {
        calls: AtomicUsize,
        reply: Mutex<Reply>,
    }
    impl ShareForward for Forward {
        fn forward(&self, request: Upstream) -> Result<Reply, ForwardError> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            assert_eq!(request.method, Method::Post);
            assert_eq!(request.path, PATH);
            assert_eq!(request.bearer, DELEGATED);
            assert!(request.headers.is_empty());
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            assert_eq!(body, json!({"company":COMPANY,"matter":MATTER}));
            let reply = self.reply.lock().unwrap();
            Ok(Reply { status: reply.status, body: reply.body.clone() })
        }
    }

    #[tokio::test]
    async fn register_lookup_exposes_only_the_same_matter_revision_for_the_admitted_actor() {
        let revision = "f".repeat(64);
        assert_ne!(project_id(COMPANY, MATTER, &revision), project_id(COMPANY, MATTER, &"a".repeat(64)));
        let body = json!({"matter":MATTER,"revision":revision}).to_string().into_bytes();
        let forward = Arc::new(Forward { calls: AtomicUsize::new(0), reply: Mutex::new(Reply { status: 200, body }) });
        let register = Register::new(Arc::new(Exchange(ACTOR)), forward.clone());
        let mut headers = HeaderMap::new();
        assert_eq!(register.resolve(&headers, ACTOR, COMPANY, MATTER).await, Err(DENIED));
        headers.insert("cookie", format!("__Host-auth-session={SESSION}").parse().unwrap());
        assert_eq!(register.resolve(&headers, OTHER, COMPANY, MATTER).await, Err(DENIED));
        assert_eq!(register.resolve(&headers, ACTOR, "other", MATTER).await, Err(DENIED));
        assert_eq!(register.resolve(&headers, ACTOR, COMPANY, &MATTER.to_uppercase()).await, Err(DENIED));
        assert_eq!(forward.calls.load(Ordering::Relaxed), 0);
        assert_eq!(register.resolve(&headers, ACTOR, COMPANY, MATTER).await, Ok(revision.clone()));
        for (code, body) in [
            (404, json!({"matter":MATTER,"revision":revision})),
            (503, json!({"matter":MATTER,"revision":revision})),
            (200, json!({"matter":OTHER,"revision":revision})),
            (200, json!({"matter":MATTER,"revision":"bad"})),
            (200, json!({"matter":MATTER,"revision":revision,"client_name":"synthetic-refusal-marker"})),
            (200, json!({"matter":MATTER,"revision":"f".repeat(1024)})),
        ] {
            *forward.reply.lock().unwrap() = Reply { status: code, body: body.to_string().into_bytes() };
            assert_eq!(register.resolve(&headers, ACTOR, COMPANY, MATTER).await, Err(DENIED));
        }
        assert_eq!(forward.calls.load(Ordering::Relaxed), 7);
    }
}
