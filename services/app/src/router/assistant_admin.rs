//! Admin gateway for the signed Assistant runtime. Browser requests cannot carry model input.
use super::{
    AppState, HeaderMap, StatusCode, admin_gate,
    assistant_plugin::{credential, firm_id, package_active},
    ui::{Button, Message},
};
use crate::{
    assistant::{TestAccess, chat_grant},
    share::{HttpForward, Method, ShareForward, Upstream, is_loopback_origin},
};
use linchpin_auth_client::{Secret, admission::Phase};
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, sync::Arc};
use tokio::sync::Semaphore;

const TEST_PATH: &str = "/app/admin/ai/test";

#[derive(Clone)]
pub(super) struct Integration(pub(super) Option<Arc<AssistantAdminGateway>>);

pub struct AssistantAdminGateway {
    runtime: HttpForward,
    staff_file: PathBuf,
    admin_file: PathBuf,
    permission: Box<dyn TestAccess>,
    tests: Arc<Semaphore>,
}

impl AssistantAdminGateway {
    pub fn configured(origin: &str, staff_file: PathBuf, admin_file: PathBuf, permission: Box<dyn TestAccess>) -> Result<Arc<Self>, &'static str> {
        if !is_loopback_origin(origin) {
            return Err("Assistant runtime origin must be loopback HTTP");
        }
        if !staff_file.is_absolute() || !admin_file.is_absolute() {
            return Err("Assistant admin gateway requires absolute credential paths");
        }
        let gateway =
            Arc::new(Self { runtime: HttpForward::with_limit(origin, 4096), staff_file, admin_file, permission, tests: Arc::new(Semaphore::new(1)) });
        gateway.read_key().ok_or("Assistant admin gateway requires its own protected credential")?;
        Ok(gateway)
    }

    fn read_key(&self) -> Option<Secret> {
        let staff = credential(&self.staff_file)?;
        let admin = credential(&self.admin_file)?;
        (staff.expose() != admin.expose()).then_some(admin)
    }

    fn forward(&self, firm: &str, staff: &str, action: Action) -> Result<Vec<u8>, StatusCode> {
        let key = self.read_key().ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
        let body = serde_json::to_vec(&Request { firm, staff, action }).map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        let reply = self
            .runtime
            .forward(Upstream {
                method: Method::Post,
                path: "/v1/admin".to_owned(),
                content_type: "application/json",
                bearer: key.expose().to_owned(),
                headers: vec![],
                body: body.into(),
            })
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        match reply.status {
            200 => Ok(reply.body),
            403 => Err(StatusCode::FORBIDDEN),
            409 | 429 => Err(StatusCode::CONFLICT),
            _ => Err(StatusCode::SERVICE_UNAVAILABLE),
        }
    }
}

#[derive(Clone, Copy, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Action {
    Summary,
    LocalTest,
}

#[derive(Serialize)]
struct Request<'a> {
    firm: &'a str,
    staff: &'a str,
    action: Action,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Summary {
    local_configured: bool,
    cloud: Option<Cloud>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Answered {
    answered: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Cloud {
    model: String,
    #[serde(rename = "policy_revision")]
    _policy_revision: String,
    price: Price,
    maximum_per_test_nusd: u64,
    exposure: u64,
    held: u64,
    settled: u64,
    count: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Price {
    #[serde(rename = "revision")]
    _revision: String,
    input_nusd: u64,
    output_nusd: u64,
    maximum_input_tokens: u64,
    maximum_output_tokens: u64,
    firm_limit_nusd: u64,
    staff_limit_nusd: u64,
}

impl Integration {
    pub(super) async fn content(&self, state: &AppState, headers: &HeaderMap, token: &str, staff: &str, run: bool) -> (StatusCode, String) {
        let Some(gateway) = &self.0 else {
            let code = if run { StatusCode::FORBIDDEN } else { StatusCode::OK };
            return (code, "<p>Assistant AI management is not configured.</p>".to_owned());
        };
        let action = if run { Action::LocalTest } else { Action::Summary };
        let result = request(gateway, state, headers, token, staff, action).await.and_then(|bytes| parse(action, &bytes));
        match result {
            Ok(body) => (StatusCode::OK, body),
            Err(code) => {
                let notice = match code {
                    StatusCode::CONFLICT => Message::warn("An AI test is already running. Try again later."),
                    StatusCode::FORBIDDEN => Message::bad("AI management access is required."),
                    _ => Message::bad("AI management is unavailable. Try again later."),
                };
                (code, notice.focused().to_string())
            }
        }
    }
}

async fn entitled(state: &AppState, token: &str) -> Result<(), StatusCode> {
    if !firm_id(&state.auth_installation_id) {
        return Err(StatusCode::FORBIDDEN);
    }
    match chat_grant(state, Secret::from_string(token.to_owned())).await {
        Some(true) => package_active(state, token).await,
        Some(false) => Err(StatusCode::FORBIDDEN),
        None => Err(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn current(state: &AppState, headers: &HeaderMap, token: &str, staff: &str) -> Result<(), StatusCode> {
    let (session, actor) = admin_gate(state, headers).await.map_err(|_| StatusCode::FORBIDDEN)?;
    if session != token || actor != staff {
        return Err(StatusCode::FORBIDDEN);
    }
    entitled(state, token).await
}

async fn request(
    gateway: &Arc<AssistantAdminGateway>,
    state: &AppState,
    headers: &HeaderMap,
    token: &str,
    staff: &str,
    action: Action,
) -> Result<Vec<u8>, StatusCode> {
    entitled(state, token).await?;
    let wire = Arc::clone(gateway);
    let session = Secret::from_string(token.to_owned());
    let actor = staff.to_owned();
    let subject = tokio::task::spawn_blocking(move || {
        let subject = wire.permission.delegate(session).ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
        if wire.permission.actor(&subject, Phase::Admission).as_ref() != Some(&actor) {
            return Err(StatusCode::FORBIDDEN);
        }
        Ok(Arc::new(subject))
    })
    .await
    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)??;

    let permit = if matches!(action, Action::LocalTest) {
        current(state, headers, token, staff).await?;
        Some(gateway.tests.clone().try_acquire_owned().map_err(|_| StatusCode::CONFLICT)?)
    } else {
        None
    };
    let wire = Arc::clone(gateway);
    let effect = Arc::clone(&subject);
    let firm = state.auth_installation_id.clone();
    let actor = staff.to_owned();
    let reply = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        if matches!(action, Action::LocalTest) && wire.permission.actor(&effect, Phase::Effect).as_ref() != Some(&actor) {
            return Err(StatusCode::FORBIDDEN);
        }
        wire.forward(&firm, &actor, action)
    })
    .await
    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    current(state, headers, token, staff).await?;
    let wire = Arc::clone(gateway);
    let actor = staff.to_owned();
    if !tokio::task::spawn_blocking(move || wire.permission.actor(&subject, Phase::Disclosure).as_ref() == Some(&actor)).await.unwrap_or(false) {
        return Err(StatusCode::FORBIDDEN);
    }
    reply
}

fn test_form() -> String {
    let test = Button::main("Test local model").submit();
    format!(r#"<form method="post" action="{TEST_PATH}">{test}</form><p>The test sends fixed text to the local model.</p>"#)
}

fn parse(action: Action, bytes: &[u8]) -> Result<String, StatusCode> {
    let bad = |_| StatusCode::BAD_GATEWAY;
    match action {
        Action::Summary => {
            let summary: Summary = serde_json::from_slice(bytes).map_err(bad)?;
            let mut body = "<h2>Local model</h2>".to_owned();
            if summary.local_configured {
                body.push_str("<p>Local model configured.</p>");
                body.push_str(&test_form());
            } else {
                body.push_str("<p>No local model is configured.</p>");
            }
            if let Some(cloud) = summary.cloud {
                body.push_str(&cloud.details().ok_or(StatusCode::BAD_GATEWAY)?);
            }
            Ok(body)
        }
        Action::LocalTest => {
            let answer: Answered = serde_json::from_slice(bytes).map_err(bad)?;
            if !answer.answered {
                return Err(StatusCode::BAD_GATEWAY);
            }
            let notice = Message::good("The local model answered.").focused();
            Ok(format!("{notice}<h2>Local model</h2>{}", test_form()))
        }
    }
}

impl Cloud {
    fn details(&self) -> Option<String> {
        let price = &self.price;
        let computed_max =
            price.maximum_input_tokens.checked_mul(price.input_nusd)?.checked_add(price.maximum_output_tokens.checked_mul(price.output_nusd)?)?;
        if self.model != "gpt-4o-mini-2024-07-18"
            || self.held.checked_add(self.settled)? != self.exposure
            || computed_max != self.maximum_per_test_nusd
            || computed_max == 0
            || computed_max > price.staff_limit_nusd
            || price.staff_limit_nusd > price.firm_limit_nusd
        {
            return None;
        }
        let dollars = |amount| format!("USD {}.{:09}", amount / 1_000_000_000, amount % 1_000_000_000);
        Some(format!(
            "<h2>Cloud test budget</h2><p>OpenAI GPT-4o mini</p><dl>\
             <dt>Per input token</dt><dd>{}</dd><dt>Per output token</dt><dd>{}</dd><dt>Maximum per test</dt><dd>{}</dd>\
             <dt>Firm cap</dt><dd>{}</dd><dt>Staff cap</dt><dd>{}</dd><dt>Total committed</dt><dd>{}</dd>\
             <dt>Settled</dt><dd>{}</dd><dt>Held</dt><dd>{}</dd><dt>Requests</dt><dd>{}</dd></dl>",
            dollars(price.input_nusd),
            dollars(price.output_nusd),
            dollars(self.maximum_per_test_nusd),
            dollars(price.firm_limit_nusd),
            dollars(price.staff_limit_nusd),
            dollars(self.exposure),
            dollars(self.settled),
            dollars(self.held),
            self.count,
        ))
    }
}
