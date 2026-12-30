//! Admin gateway for the signed Assistant runtime. Browser requests cannot carry model input.
pub(super) mod tasks;
use super::{
    AppState, HeaderMap, StatusCode, admin_gate,
    ai::dollars,
    assistant_plugin::{credential, firm_id, package_active},
    icons::{Icon, Tone, state_html},
    ui::{Button, Column, Message, table},
};
use crate::{
    assistant::TestAccess,
    router::html_escape,
    share::{HttpForward, Method, ShareForward, Upstream, is_loopback_origin},
};
use linchpin_auth_client::{
    Secret,
    admission::{AiOperation, Phase},
};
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

#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum Action {
    SetTaskPolicy {
        current: String,
        rules: tasks::Rules,
    },
    SelectModel {
        current: String,
        model: String,
    },
    Connect {
        control: String,
        firm: i64,
        staff: i64,
    },
    Disconnect {
        control: String,
    },
    Summary {
        // A review reads the same summary. Only the final confirmation can disconnect.
        #[serde(skip)]
        review_disconnect: bool,
    },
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
    tasks: Option<tasks::Policy>,
    local: Option<Local>,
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
    control: Option<String>,
    connected: Option<bool>,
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

fn alias(value: &str) -> bool {
    !value.is_empty() && value.len() <= 64 && value.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}
fn amount(value: &str) -> Option<i64> {
    let (whole, frac) = value.split_once('.').unwrap_or((value, ""));
    if whole.is_empty() || frac.len() > 9 || !whole.bytes().chain(frac.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    format!("{whole}{frac:0<9}").parse().ok().filter(|n| *n > 0)
}
fn revision(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(super) fn change(body: &[u8]) -> Option<Action> {
    let mut fields = url::form_urlencoded::parse(body);
    let mut next = |name: &str| fields.next().filter(|(key, _)| key == name).map(|(_, v)| v.into_owned());
    let action = match next("kind")?.as_str() {
        "set_task_policy" => {
            let current = next("current")?;
            if !revision(&current) {
                return None;
            }
            return tasks::parse(fields).map(|rules| Action::SetTaskPolicy { current, rules });
        }
        _ if body.len() > 512 => return None,
        "review_disconnect" => Action::Summary { review_disconnect: true },
        "select_model" => {
            let current = next("current")?;
            let model = next("model")?;
            if !alias(&current) || !alias(&model) {
                return None;
            }
            Action::SelectModel { current, model }
        }
        kind @ ("connect" | "disconnect") => {
            let control = next("control")?;
            if !revision(&control) {
                return None;
            }
            if kind == "disconnect" {
                if next("confirm")? != "yes" {
                    return None;
                }
                Action::Disconnect { control }
            } else {
                let firm = amount(&next("firm")?)?;
                let staff = amount(&next("staff")?)?;
                if staff > firm {
                    return None;
                }
                Action::Connect { control, firm, staff }
            }
        }
        _ => return None,
    };
    fields.next().is_none().then_some(action)
}

fn form(kind: &str, fields: &str, button: Button) -> String {
    let button = button.submit();
    format!(
        r#"<form class="list-filter" method="post" action="/app/admin/ai/configure"><input type="hidden" name="kind" value="{kind}">{fields}{button}</form>"#
    )
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Local {
    models: Vec<String>,
    selected: String,
}
impl Local {
    fn selected_alias(&self) -> Option<&str> {
        (self.models.contains(&self.selected) && self.models.iter().all(|s| alias(s))).then_some(self.selected.as_str())
    }
    fn selector(&self) -> Option<String> {
        let selected = self.selected_alias()?;
        let options =
            self.models.iter().map(|s| format!("<option{}>{s}</option>", if s.as_str() == selected { " selected" } else { "" })).collect::<String>();
        let model = format!(
            r#"<div><label for="local-model">Local model</label><select data-combobox id="local-model" name="model">{options}</select></div>"#
        );
        Some(form("select_model", &format!(r#"<input type="hidden" name="current" value="{selected}">{model}"#), Button::soft("Save model")))
    }
}

impl Integration {
    pub(super) async fn content(&self, state: &AppState, headers: &HeaderMap, token: &str, staff: &str, action: Action) -> (StatusCode, String) {
        let Some(gateway) = &self.0 else {
            let code = if !matches!(action, Action::Summary { .. }) { StatusCode::FORBIDDEN } else { StatusCode::OK };
            return (code, "<p>Assistant AI management is not configured.</p>".to_owned());
        };

        let result = async {
            let submitted = match &action {
                Action::SetTaskPolicy { current, rules } => Some((current, rules)),
                _ => None,
            };
            let invalid = submitted.is_some_and(|(_, rules)| rules.invalid());
            let response = if invalid { Err(StatusCode::BAD_REQUEST) } else { request(gateway, state, headers, token, staff, action.clone()).await };
            if let Some((current, rules)) = submitted
                && (invalid || matches!(response, Err(StatusCode::CONFLICT)))
            {
                // Read through the normal admission checks. Never retry a write on a new revision.
                let bytes = request(gateway, state, headers, token, staff, Action::Summary { review_disconnect: false }).await?;
                let mut summary: Summary = serde_json::from_slice(&bytes).map_err(|_| StatusCode::BAD_GATEWAY)?;
                let policy = summary.tasks.as_mut().ok_or(StatusCode::CONFLICT)?;
                if &policy.revision != current {
                    return Ok((StatusCode::CONFLICT, policy.compare(rules)?));
                }
                if invalid {
                    policy.rules = rules.clone();
                    return Ok((StatusCode::BAD_REQUEST, summary.render()?));
                }
            }
            let bytes = response?;
            Ok((StatusCode::OK, parse(action, &bytes)?))
        }
        .await;
        match result {
            Ok(response) => response,
            Err(code) => {
                let notice = match code {
                    StatusCode::CONFLICT => Message::warn("AI settings changed or a test is running. Reload Firm AI and try again."),
                    StatusCode::FORBIDDEN => Message::bad("AI management access is required."),
                    _ => Message::bad("AI management is unavailable. Try again later."),
                };
                (code, format!(r#"{}<a href="/app/admin/ai">Reload Firm AI</a>"#, notice.focused()))
            }
        }
    }
}

async fn entitled(state: &AppState, token: &str) -> Result<(), StatusCode> {
    if !firm_id(&state.auth_installation_id) {
        return Err(StatusCode::FORBIDDEN);
    }
    package_active(state, token).await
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
    let op = match action {
        Action::Summary { .. } => AiOperation::ReadProvider,
        Action::LocalTest => AiOperation::TestModel,
        Action::Connect { .. } => AiOperation::ConnectProvider,
        Action::Disconnect { .. } => AiOperation::DisconnectProvider,
        Action::SetTaskPolicy { .. } | Action::SelectModel { .. } => AiOperation::UpdateModel,
    };
    let session = Secret::from_string(token.to_owned());
    let actor = staff.to_owned();
    let subject = tokio::task::spawn_blocking(move || {
        let subject = wire.permission.delegate(session).ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
        if wire.permission.management_actor(&subject, Phase::Admission, op).as_ref() != Some(&actor) {
            return Err(StatusCode::FORBIDDEN);
        }
        Ok(Arc::new(subject))
    })
    .await
    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)??;

    let permit = if !matches!(action, Action::Summary { .. }) {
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
        if !matches!(action, Action::Summary { .. }) && wire.permission.management_actor(&effect, Phase::Effect, op).as_ref() != Some(&actor) {
            return Err(StatusCode::FORBIDDEN);
        }
        wire.forward(&firm, &actor, action)
    })
    .await
    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    current(state, headers, token, staff).await?;
    let wire = Arc::clone(gateway);
    let actor = staff.to_owned();
    if !tokio::task::spawn_blocking(move || wire.permission.management_actor(&subject, Phase::Disclosure, op).as_ref() == Some(&actor))
        .await
        .unwrap_or(false)
    {
        return Err(StatusCode::FORBIDDEN);
    }
    reply
}

fn test_form(primary: bool) -> String {
    let test = if primary { Button::main("Test local model") } else { Button::soft("Test local model") }.submit();
    format!(r#"<form method="post" action="{TEST_PATH}">{test}</form>"#)
}

fn parse(action: Action, bytes: &[u8]) -> Result<String, StatusCode> {
    let bad = |_| StatusCode::BAD_GATEWAY;
    match action {
        Action::Summary { review_disconnect } => {
            let summary: Summary = serde_json::from_slice(bytes).map_err(bad)?;
            if review_disconnect {
                return summary.cloud.and_then(|cloud| cloud.confirm_disconnect()).ok_or(StatusCode::CONFLICT);
            }
            summary.render()
        }
        Action::SetTaskPolicy { .. } | Action::SelectModel { .. } | Action::Connect { .. } | Action::Disconnect { .. } => {
            if serde_json::from_slice::<serde_json::Value>(bytes).map_err(bad)? != serde_json::json!({"updated":true}) {
                return Err(StatusCode::BAD_GATEWAY);
            }
            Ok(format!(r#"{}<a href="/app/admin/ai">Return to Firm AI</a>"#, Message::good("AI settings updated.").focused()))
        }
        Action::LocalTest => {
            let answer: Answered = serde_json::from_slice(bytes).map_err(bad)?;
            if !answer.answered {
                return Err(StatusCode::BAD_GATEWAY);
            }
            let notice = Message::good("The local model answered.").focused();
            Ok(format!(r#"{notice}<a href="/app/admin/ai">Return to Firm AI</a>"#))
        }
    }
}

impl Summary {
    fn render(&self) -> Result<String, StatusCode> {
        let mut body = match &self.tasks {
            Some(tasks) => tasks.render()?,
            None => String::new(),
        };
        body.push_str("<h2>Local model</h2>");
        if self.local_configured {
            let selector = match &self.local {
                Some(local) if self.tasks.is_some() => {
                    let selected = local.selected_alias().ok_or(StatusCode::BAD_GATEWAY)?;
                    format!(r#"<span>Fixed test model: {}</span>"#, html_escape(selected))
                }
                Some(local) => local.selector().ok_or(StatusCode::BAD_GATEWAY)?,
                None => String::new(),
            };
            let status = state_html("Local model configured.", Icon::Check, Tone::Good);
            let help = if self.tasks.is_some() {
                "The test sends fixed text to the model shown above. It does not change task settings."
            } else {
                "The test sends fixed text to the saved model. Changing models ends active conversations."
            };
            body.push_str(&format!(r#"<div class="property-row">{status}{selector}{}</div><p>{help}</p>"#, test_form(self.tasks.is_none())));
        } else {
            body.push_str(&state_html("No local model is configured", Icon::Info, Tone::Plain));
        }
        if let Some(cloud) = &self.cloud {
            body.push_str(&cloud.details().ok_or(StatusCode::BAD_GATEWAY)?);
        }
        Ok(body)
    }
}

impl Cloud {
    fn confirm_disconnect(&self) -> Option<String> {
        self.valid_budget()?;
        let control = self.control.as_deref().filter(|s| revision(s) && self.connected == Some(true))?;
        let fields = format!(r#"<input type="hidden" name="control" value="{control}"><input type="hidden" name="confirm" value="yes">"#);
        let confirm = form("disconnect", &fields, Button::danger("Disconnect provider"));
        Some(format!(
            r#"<h2>Disconnect OpenAI?</h2><p>The firm will no longer be able to run cloud tests with this provider.</p><div class="product-actions"><a href="/app/admin/ai">Cancel</a>{confirm}</div>"#
        ))
    }

    fn valid_budget(&self) -> Option<()> {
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
        Some(())
    }

    fn details(&self) -> Option<String> {
        self.valid_budget()?;
        let price = &self.price;
        let usd = |amount| format!("USD {}", dollars(amount));
        let rows = [("Total committed", self.exposure), ("Settled", self.settled), ("Held", self.held)];
        let budget =
            table("cloud-budget", &[Column::Name("Spending"), Column::Fact("Amount")], rows.map(|(metric, amount)| vec![metric.into(), usd(amount)]));
        let mut body = format!(
            r#"<h2 id="cloud-budget">Cloud test budget</h2><p>Firm usage for fixed tests only. Personal usage is separate.</p><p>OpenAI GPT-4o mini · Requests {}</p>{budget}<p>Maximum per test {} · Per input token {} · Per output token {}</p>"#,
            self.count,
            usd(self.maximum_per_test_nusd),
            usd(price.input_nusd),
            usd(price.output_nusd)
        );
        if let (Some(control), Some(connected)) = (&self.control, self.connected) {
            if !revision(control) {
                return None;
            }
            let status = if connected {
                state_html("Connected for fixed tests", Icon::Check, Tone::Good)
            } else {
                state_html("Disconnected", Icon::Info, Tone::Plain)
            };
            let cap = |id, label, name, value| {
                format!(
                    r#"<div><label for="{id}">{label}</label><input id="{id}" required name="{name}" size="12" inputmode="decimal" value="{}"></div>"#,
                    dollars(value)
                )
            };
            let firm = cap("firm-cap", "Firm cap (USD)", "firm", price.firm_limit_nusd);
            let staff = cap("staff-cap", "Staff cap (USD)", "staff", price.staff_limit_nusd);
            let fields = format!(r#"<input type="hidden" name="control" value="{control}">{firm}{staff}"#);
            let save = form("connect", &fields, Button::soft(if connected { "Save caps" } else { "Connect provider" }));
            let remove = if connected { form("review_disconnect", "", Button::danger("Disconnect provider")) } else { String::new() };
            body.push_str(&format!(r#"{status}<p>Caps cover cumulative spending. Reconnect after the server credential changes.</p><div class="list-filter">{save}{remove}</div>"#));
        } else {
            body.push_str(&format!("<p>Firm cap {} · Staff cap {}</p>", usd(price.firm_limit_nusd), usd(price.staff_limit_nusd)));
        }
        Some(body)
    }
}

#[cfg(any(test, feature = "catalog"))]
pub(super) fn catalogue_example() -> String {
    let summary = Summary {
        tasks: Some(tasks::example()),
        local_configured: true,
        local: Some(Local { models: vec!["sample".into(), "alternate".into()], selected: "sample".into() }),
        cloud: Some(Cloud {
            control: Some("a".repeat(64)),
            connected: Some(true),
            model: "gpt-4o-mini-2024-07-18".into(),
            _policy_revision: String::new(),
            price: Price {
                _revision: String::new(),
                input_nusd: 150,
                output_nusd: 600,
                maximum_input_tokens: 2000,
                maximum_output_tokens: 500,
                firm_limit_nusd: 20_000_000_000,
                staff_limit_nusd: 5_000_000_000,
            },
            maximum_per_test_nusd: 600_000,
            exposure: 1_210_000_000,
            held: 10_000_000,
            settled: 1_200_000_000,
            count: 42,
        }),
    };
    format!("<h1>Firm AI</h1>{}", summary.render().unwrap_or_default())
}
