//! Personal AI connections. The runtime owns keys, PKCE and policy; this gateway owns the staff session.
use super::{AppState, AssistantGateway, Staff, admit_current as admit, confirm_access, exact_origin, forward_json, host_ok, html_escape, opaque_id};
use crate::router::{
    Shell,
    icons::{Icon, Tone, state_html},
    identity, page, session_tag,
    ui::{Button, Column, Editor, edit_table, table},
};
use axum::{
    Extension, Form, Router,
    extract::{RawQuery, State, rejection::FormRejection},
    http::{HeaderMap, HeaderValue, StatusCode as Code, header},
    response::{IntoResponse, Response},
    routing::get,
};
use serde::{Deserialize, Serialize};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const PAGE: &str = "/app/settings/ai";
const CALLBACK: &str = "/app/settings/ai/openrouter/callback";
const LANDING: &str = "/app/settings/ai/openrouter/finish";
const GO: &str = "/app/settings/ai/openrouter/go";
const COOKIE: &str = "__Host-ai-pending";
const SERVICE: &str = "/v1/personal-ai";
const TIMEOUT: Duration = Duration::from_secs(300);

pub(super) struct Pending {
    until: Instant,
    session: String,
    pub(super) actor: String,
    handle: String,
    code: Option<Zeroizing<String>>,
    authorize: Zeroizing<String>,
    redirected: bool,
}

pub(super) fn routes() -> Router<AppState> {
    Router::new().route(PAGE, get(show).post(change)).route(GO, get(go)).route(CALLBACK, get(callback)).route(LANDING, get(landing).post(finish))
}
#[derive(Serialize)]
struct Request<'a> {
    firm: &'a str,
    staff: &'a str,
    session: &'a str,
    action: Action<'a>,
}
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Action<'a> {
    Options,
    ConnectCustom {
        endpoint_id: &'a str,
        model: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        key: Option<&'a str>,
    },
    OpenrouterStart {
        model: &'a str,
    },
    OpenrouterCallback {
        state: &'a str,
        code: &'a str,
    },
    OpenrouterCommit {
        pending: &'a str,
    },
    Disconnect,
    SelectProfile {
        profile_id: Option<&'a str>,
    },
    RemoveProfile {
        profile_id: &'a str,
    },
    DiscoverModels {
        endpoint_id: &'a str,
    },
    Usage,
    SetLimit {
        limit_nusd: Option<u64>,
    },
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Options {
    tasks: Option<super::tasks::Options>,
    endpoints: Vec<Endpoint>,
    openrouter_models: Vec<String>,
    active: Option<Active>,
    profiles: Vec<Profile>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Endpoint {
    id: String,
    name: String,
    models: Vec<String>,
    key_required: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Active {
    id: String,
    endpoint_id: String,
    model: String,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Profile {
    pub(super) id: String,
    endpoint_id: String,
    model: String,
    available: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Usage {
    settled_nusd: u64,
    held_nusd: u64,
    exposure_nusd: u64,
    run_count: u64,
    limit_nusd: Option<u64>,
    firm_limit_nusd: Option<u64>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Discovered {
    models: Vec<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Updated {
    updated: bool,
    #[serde(default)]
    profile_id: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PendingReceipt {
    pending: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Authorize {
    url: String,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum OpenRouterStart {
    Authorize(Authorize),
    Updated(Updated),
}

fn profile_id(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}
fn endpoint_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}
fn model_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/' | b':'))
        && !s.contains("://")
}
fn label(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b' ' | b'-' | b'_'))
}
fn options_valid(o: &Options) -> bool {
    if o.tasks.as_ref().is_some_and(|t| !t.valid()) {
        return false;
    }
    o.endpoints.len() <= 64
        && o.openrouter_models.len() <= 128
        && o.openrouter_models.iter().all(|m| model_id(m))
        && o.endpoints.iter().all(|e| {
            endpoint_id(&e.id)
                && e.id != "openrouter"
                && label(&e.name)
                && !e.models.is_empty()
                && e.models.len() <= 128
                && e.models.iter().all(|m| model_id(m))
        })
        && o.profiles.len() <= 128
        && o.profiles.iter().all(|p| profile_id(&p.id) && endpoint_id(&p.endpoint_id) && model_id(&p.model))
        && {
            let mut ids = std::collections::BTreeSet::new();
            o.profiles.iter().all(|p| ids.insert(&p.id))
        }
        && o.active
            .as_ref()
            .is_none_or(|a| o.profiles.iter().any(|p| p.id == a.id && p.endpoint_id == a.endpoint_id && p.model == a.model && p.available))
}
async fn call<T: serde::de::DeserializeOwned + Send + 'static>(
    state: &AppState,
    gateway: &Arc<AssistantGateway>,
    headers: &HeaderMap,
    staff: &Staff,
    action: Action<'_>,
) -> Result<T, Code> {
    let body = serde_json::to_vec(&Request { firm: &state.auth_installation_id, staff: &staff.actor, session: &staff.session, action })
        .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    let service = Arc::clone(gateway);
    let result = tokio::task::spawn_blocking(move || forward_json(&service, SERVICE, body)).await.map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    confirm_access(state, headers, gateway, staff).await?;
    result
}
impl Options {
    fn visible(&self) -> bool {
        !self.endpoints.is_empty() || !self.openrouter_models.is_empty() || !self.profiles.is_empty()
    }

    fn provider(&self, profile: &Profile) -> &str {
        if profile.endpoint_id == "openrouter" {
            "OpenRouter"
        } else {
            self.endpoints.iter().find(|e| e.id == profile.endpoint_id).map_or("Unavailable connection", |e| e.name.as_str())
        }
    }
}

pub(super) async fn available(state: &AppState, gateway: &Arc<AssistantGateway>, headers: &HeaderMap, staff: &Staff) -> Result<bool, Code> {
    let options: Options = call(state, gateway, headers, staff, Action::Options).await?;
    if !options_valid(&options) {
        return Err(Code::BAD_GATEWAY);
    }
    Ok(options.visible())
}
#[derive(Clone)]
pub(super) struct PanelProfile {
    pub(super) id: String,
    pub(super) label: String,
    pub(super) available: bool,
}
pub(super) async fn panel_options(
    state: &AppState,
    gateway: &Arc<AssistantGateway>,
    headers: &HeaderMap,
    staff: &Staff,
) -> Result<(Vec<PanelProfile>, Option<String>, bool, Option<super::tasks::Options>), Code> {
    let options: Options = call(state, gateway, headers, staff, Action::Options).await?;
    if !options_valid(&options) {
        return Err(Code::BAD_GATEWAY);
    }
    let choices = options
        .profiles
        .iter()
        .map(|p| {
            let provider = options.provider(p);
            PanelProfile { id: p.id.clone(), label: format!("{provider} · {}", p.model), available: p.available }
        })
        .collect();
    let visible = options.visible();
    Ok((choices, options.active.map(|a| a.id), visible, options.tasks))
}
fn secured(mut r: Response) -> Response {
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r.headers_mut().insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    if !r.headers().contains_key(header::CONTENT_SECURITY_POLICY) {
        r.headers_mut().insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("default-src 'self'; script-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'"),
        );
    }
    r
}
fn safe_form(r: Response) -> Response {
    let mut response = secured(r);
    response.headers_mut().insert(header::REFERRER_POLICY, HeaderValue::from_static("same-origin"));
    response
}
fn bad(code: Code) -> Response {
    secured((code, "Personal AI connection unavailable.").into_response())
}
fn redirect(location: &str) -> Result<Response, Code> {
    let value = HeaderValue::from_str(location).map_err(|_| Code::BAD_GATEWAY)?;
    let mut r = Code::SEE_OTHER.into_response();
    r.headers_mut().insert(header::LOCATION, value);
    Ok(secured(r))
}
fn form(fields: &str, action: &str, button: Button) -> String {
    format!(
        "<form class=\"list-filter\" method=\"post\" action=\"{PAGE}\"><input type=\"hidden\" name=\"action\" value=\"{action}\">{fields}{}</form>",
        button.submit()
    )
}
fn choice(model: &str) -> String {
    format!("<option value=\"{}\">{}</option>", html_escape(model), html_escape(model))
}
fn dollars(value: u64) -> String {
    format!("USD {}", super::super::ai::dollars(value))
}
fn parse_dollars(value: &str) -> Option<u64> {
    let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
    if whole.is_empty() || fraction.len() > 9 || !whole.bytes().chain(fraction.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    let whole: u64 = whole.parse().ok()?;
    let fraction: u64 = if fraction.is_empty() { 0 } else { format!("{fraction:0<9}").parse().ok()? };
    whole.checked_mul(1_000_000_000)?.checked_add(fraction)
}
fn profile_field(profile: &Profile) -> String {
    format!(r#"<input type="hidden" name="profile_id" value="{}">"#, html_escape(&profile.id))
}

fn saved_connections(o: &Options) -> String {
    if o.profiles.is_empty() {
        return "<p>No saved connections yet. Add a connection to use it in Assistant.</p>".into();
    }
    let rows = o.profiles.iter().map(|p| {
        let provider = o.provider(p);
        let label = format!("{provider} · {}", p.model);
        let selected = o.active.as_ref().is_some_and(|a| a.id == p.id);
        let status = if selected {
            state_html("Selected", Icon::Check, Tone::Good)
        } else if p.available {
            state_html("Saved", Icon::Info, Tone::Plain)
        } else {
            state_html("Unavailable", Icon::Warn, Tone::Warn)
        };
        let fields = profile_field(p);
        let mut actions = String::new();
        if !selected && p.available {
            actions += &form(&fields, "select_profile", Button::soft("Use").named(&format!("Use {label}")));
        }
        actions += &form(&fields, "review_remove_profile", Button::danger("Remove").named(&format!("Remove {label}")));
        let editor = if selected && p.endpoint_id == "openrouter" && o.openrouter_models.iter().any(|m| m != &p.model) {
            let alternatives: String = o.openrouter_models.iter().filter(|m| *m != &p.model).map(|m| choice(m)).collect();
            let controls = format!(r#"<div><label>New OpenRouter model <select data-combobox name="model" required><option value="" selected disabled>Choose a model</option>{alternatives}</select></label></div>"#);
            let fields = form(&controls, "openrouter_start", Button::soft("Change model"));
            Some(Editor {name: html_escape(&label), fields, open: false})
        } else { None };
        (vec![html_escape(provider), html_escape(&p.model), status, actions], editor)
    });
    edit_table("saved-connections", &[Column::Name("Provider"), Column::Detail("Model"), Column::State("Status"), Column::Actions("Actions")], rows)
}

fn review_removal(o: &Options, id: &str) -> Result<String, Code> {
    let profile = o.profiles.iter().find(|p| p.id == id).ok_or(Code::FORBIDDEN)?;
    let name = format!("{} · {}", html_escape(o.provider(profile)), html_escape(&profile.model));
    let remove = form(&profile_field(profile), "remove_profile", Button::danger("Remove connection"));
    Ok(format!(
        r#"<h1>Remove connection?</h1><p>This removes <strong>{name}</strong> from your saved connections and ends your current Assistant chat.</p>
        <div class="product-actions"><a href="{PAGE}">Cancel</a>{remove}</div>"#
    ))
}

fn connection_controls(models: &[String], endpoint: &str, provider: &str, key: &str, action: &str, submit: Button) -> String {
    let models: String = models.iter().map(|m| choice(m)).collect();
    let fields = format!(r#"<input type="hidden" name="endpoint_id" value="{}">"#, html_escape(endpoint));
    let refresh_id = format!("refresh-{endpoint}");
    let refresh = Button::quiet("Refresh models").named(&format!("Refresh models for {provider}")).submit().attr("form", &refresh_id);
    // The OpenRouter start request accepts only the model. Refresh never sends a personal key.
    let target = if endpoint == "openrouter" { "" } else { fields.as_str() };
    format!(
        r#"<form id="{refresh_id}" method="post" action="{PAGE}" hidden>{fields}<input type="hidden" name="action" value="discover_models"></form>
        <form class="list-filter" method="post" action="{PAGE}">{target}<input type="hidden" name="action" value="{action}">
        <div><label>Model <select data-combobox aria-label="Model for {}" name="model">{models}</select></label></div>{key}
        <div class="product-actions">{}{refresh}</div></form>"#,
        html_escape(provider),
        submit.submit()
    )
}

fn limit_form(value: &str) -> String {
    form(
        &format!(
            r#"<label>Personal spending limit (USD) <input name="limit" inputmode="decimal" maxlength="30" aria-describedby="limit-help" value="{}"></label>"#,
            html_escape(value)
        ),
        "set_limit",
        Button::soft("Save limit"),
    )
}

fn spending(u: &Usage) -> String {
    let rows = [
        ("Settled", dollars(u.settled_nusd)),
        ("Reserved", dollars(u.held_nusd)),
        ("Total exposure", dollars(u.exposure_nusd)),
        ("Runs", u.run_count.to_string()),
        ("Your limit", u.limit_nusd.map_or_else(|| "Firm default".into(), dollars)),
        ("Firm limit", u.firm_limit_nusd.map_or_else(|| "Not configured".into(), dollars)),
    ];
    let amounts = table("usage", &[Column::Name("Measure"), Column::Fact("Value")], rows.map(|(label, value)| vec![label.into(), value]));
    let save = limit_form(&u.limit_nusd.map(super::super::ai::dollars).unwrap_or_default());
    format!(
        r#"<div class="compact-facts">{amounts}<div><p id="limit-help">Enter zero to pause spending. Leave the limit blank to use the firm limit.</p>{save}
        <details class="reveal"><summary>How spending is calculated</summary>
        <p>Usage is cumulative across your connections. Settled amounts use provider-reported token counts and policy prices.
        Reserved amounts are maximums for requests without verified usage. Provider charges can differ.</p></details></div></div>"#
    )
}

fn content(o: &Options, usage: Option<&Usage>, discovered: Option<&[String]>) -> String {
    let profiles = saved_connections(o);
    let mut choices = String::new();
    if !o.openrouter_models.is_empty() && !o.profiles.iter().any(|p| p.endpoint_id == "openrouter" && p.available) {
        let controls =
            connection_controls(&o.openrouter_models, "openrouter", "OpenRouter", "", "openrouter_start", Button::main("Sign in with OpenRouter"));
        choices.push_str(&format!("<section><h3>OpenRouter</h3>{controls}</section>"));
    }
    for e in &o.endpoints {
        let key = if e.key_required {
            r#"<label>Personal key <input type="password" name="key" autocomplete="off" maxlength="512" required></label>"#
        } else {
            ""
        };
        let controls = connection_controls(&e.models, &e.id, &e.name, key, "connect_custom", Button::soft("Add connection").with_plus());
        choices.push_str(&format!(r#"<details class="reveal"><summary>Custom endpoint · {}</summary>{controls}</details>"#, html_escape(&e.name)));
    }
    if !choices.is_empty() {
        choices.insert_str(0, "<h2>Add a connection</h2>");
    } else if !o.profiles.iter().any(|p| p.available) {
        choices.push_str("<p>No providers are available. Contact your firm administrator to add a connection.</p>");
    }
    let discovered = discovered.map_or(String::new(), |models| {
        if models.is_empty() {
            "<p>No approved models are available.</p>".to_owned()
        } else {
            format!("<p>Approved models: {}</p>", models.iter().map(|m| html_escape(m)).collect::<Vec<_>>().join(", "))
        }
    });
    let usage = usage.map_or_else(|| "<p>Usage is unavailable.</p>".to_owned(), spending);
    format!(
        r#"<h1>My AI connections</h1><p>Choose a connection for Assistant. Adding or switching connections or models ends your temporary chats. Saved conversations stay with their original model. Your provider may charge you for use. Saving a connection does not test it.</p>
        <h2 id="saved-connections">Saved connections</h2>{profiles}
        {discovered}{choices}<h2 id="usage">Usage and spending</h2>{usage}"#
    )
}

#[cfg(any(test, feature = "catalog"))]
pub(crate) fn example() -> String {
    let active = Active { id: "1".repeat(32), endpoint_id: "openrouter".into(), model: "example/research".into() };
    let options = Options {
        tasks: None,
        endpoints: vec![Endpoint { id: "firm".into(), name: "Firm server".into(), models: vec!["example-local".into()], key_required: true }],
        openrouter_models: vec![active.model.clone(), "example/alternate".into()],
        profiles: vec![
            Profile { id: active.id.clone(), endpoint_id: active.endpoint_id.clone(), model: active.model.clone(), available: true },
            Profile { id: "2".repeat(32), endpoint_id: "firm".into(), model: "example-local".into(), available: true },
        ],
        active: Some(active),
    };
    let usage = Usage {
        settled_nusd: 1_200_000_000,
        held_nusd: 50_000_000,
        exposure_nusd: 1_250_000_000,
        run_count: 12,
        limit_nusd: Some(5_000_000_000),
        firm_limit_nusd: Some(20_000_000_000),
    };
    content(&options, Some(&usage), None)
}
async fn render_settings(state: &AppState, gateway: &AssistantGateway, headers: &HeaderMap, staff: &Staff, body: &str) -> Result<Response, Code> {
    let (token, actor, _) = identity(state, headers).await.map_err(|r| r.status())?;
    if actor != staff.actor || session_tag(&token) != staff.shell_tag {
        return Err(Code::FORBIDDEN);
    }
    let shell = Shell::read(state).await.signed_in(&token);
    confirm_access(state, headers, gateway, staff).await?;
    Ok(safe_form(page(Code::OK, "My AI connections", "settings", &shell, body)))
}
async fn show(State(state): State<AppState>, Extension(gateway): Extension<Arc<AssistantGateway>>, headers: HeaderMap) -> Response {
    let result = async {
        let staff = admit(&state, &headers, &gateway).await?;
        let options: Options = call(&state, &gateway, &headers, &staff, Action::Options).await?;
        if !options_valid(&options) {
            return Err(Code::BAD_GATEWAY);
        }
        let usage: Option<Usage> = match call(&state, &gateway, &headers, &staff, Action::Usage).await {
            Ok(value) => Some(value),
            Err(Code::FORBIDDEN) => return Err(Code::FORBIDDEN),
            Err(_) => None,
        };
        render_settings(&state, &gateway, &headers, &staff, &content(&options, usage.as_ref(), None)).await
    }
    .await;
    result.unwrap_or_else(bad)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FormInput {
    action: String,
    endpoint_id: Option<String>,
    model: Option<String>,
    key: Option<String>,
    profile_id: Option<String>,
    limit: Option<String>,
}
async fn change(
    State(state): State<AppState>,
    Extension(gateway): Extension<Arc<AssistantGateway>>,
    headers: HeaderMap,
    input: Result<Form<FormInput>, FormRejection>,
) -> Response {
    let result = async {
        if !exact_origin(&headers, &state.expected_hostname) {
            return Err(Code::FORBIDDEN);
        }
        let staff = admit(&state, &headers, &gateway).await?;
        let Form(input) = input.map_err(|_| Code::BAD_REQUEST)?;
        let secret = Zeroizing::new(input.key.unwrap_or_default());
        match input.action.as_str() {
            "connect_custom"
                if input.endpoint_id.as_deref().is_some_and(endpoint_id)
                    && input.model.as_deref().is_some_and(model_id)
                    && input.profile_id.is_none() && input.limit.is_none()
                    && secret.len() <= 512
                    && secret.bytes().all(|b| b.is_ascii_graphic()) =>
            {
                let endpoint_id = input.endpoint_id.as_deref().ok_or(Code::BAD_REQUEST)?;
                let model = input.model.as_deref().ok_or(Code::BAD_REQUEST)?;
                let options: Options = call(&state, &gateway, &headers, &staff, Action::Options).await?;
                if !options_valid(&options)
                    || !options
                        .endpoints
                        .iter()
                        .any(|e| e.id == endpoint_id && e.models.iter().any(|m| m == model) && (e.key_required == !secret.is_empty()))
                {
                    return Err(Code::FORBIDDEN);
                }
                gateway.invalidate_actor(&staff.actor)?;
                let staff = admit(&state, &headers, &gateway).await?;
                let value: Updated = call(
                    &state,
                    &gateway,
                    &headers,
                    &staff,
                    Action::ConnectCustom { endpoint_id, model, key: (!secret.is_empty()).then_some(secret.as_str()) },
                )
                .await?;
                if !value.updated || value.profile_id.as_deref().is_some_and(|id| !profile_id(id)) {
                    return Err(Code::BAD_GATEWAY);
                }
                gateway.invalidate_actor(&staff.actor)?;
                redirect(PAGE)
            }
            "disconnect" if input.endpoint_id.is_none() && input.model.is_none() && input.profile_id.is_none() && input.limit.is_none() && secret.is_empty() => {
                gateway.invalidate_actor(&staff.actor)?;
                let staff = admit(&state, &headers, &gateway).await?;
                let value: Updated = call(&state, &gateway, &headers, &staff, Action::Disconnect).await?;
                if !value.updated || value.profile_id.as_deref().is_some_and(|id| !profile_id(id)) {
                    return Err(Code::BAD_GATEWAY);
                }
                gateway.invalidate_actor(&staff.actor)?;
                redirect(PAGE)
            }
            "select_profile" | "review_remove_profile" if input.profile_id.as_deref().is_some_and(profile_id) && input.endpoint_id.is_none() && input.model.is_none() && input.limit.is_none() && secret.is_empty() => {
                let id = input.profile_id.as_deref().ok_or(Code::BAD_REQUEST)?;
                let options: Options = call(&state, &gateway, &headers, &staff, Action::Options).await?;
                if !options_valid(&options) { return Err(Code::FORBIDDEN); }
                if input.action == "review_remove_profile" {
                    return render_settings(&state, &gateway, &headers, &staff, &review_removal(&options, id)?).await;
                }
                if !options.profiles.iter().any(|p| p.id == id && p.available) { return Err(Code::FORBIDDEN); }
                gateway.invalidate_actor(&staff.actor)?;
                let staff = admit(&state, &headers, &gateway).await?;
                let value: Updated = call(&state, &gateway, &headers, &staff, Action::SelectProfile { profile_id: Some(id) }).await?;
                if !value.updated || value.profile_id.as_deref().is_some_and(|id| !profile_id(id)) { return Err(Code::BAD_GATEWAY); }
                gateway.invalidate_actor(&staff.actor)?;
                redirect(PAGE)
            }
            "remove_profile" if input.profile_id.as_deref().is_some_and(profile_id) && input.endpoint_id.is_none() && input.model.is_none() && input.limit.is_none() && secret.is_empty() => {
                let id = input.profile_id.as_deref().ok_or(Code::BAD_REQUEST)?;
                gateway.invalidate_actor(&staff.actor)?;
                let staff = admit(&state, &headers, &gateway).await?;
                let value: Updated = call(&state, &gateway, &headers, &staff, Action::RemoveProfile { profile_id: id }).await?;
                if !value.updated || value.profile_id.as_deref().is_some_and(|id| !profile_id(id)) { return Err(Code::BAD_GATEWAY); }
                gateway.invalidate_actor(&staff.actor)?;
                redirect(PAGE)
            }
            "set_limit" if input.endpoint_id.is_none() && input.model.is_none() && input.profile_id.is_none() && secret.is_empty() => {
                let raw = input.limit.as_deref().ok_or(Code::BAD_REQUEST)?.trim();
                let limit_nusd = if raw.is_empty() { None } else if let Some(limit) = parse_dollars(raw) { Some(limit) } else {
                    let correction = format!(r#"<h1>Personal spending limit</h1><p id="limit-help" role="alert">Enter a non-negative USD amount with up to nine decimal places, or leave blank for the firm limit.</p>{}<a href="{PAGE}">Cancel</a>"#, limit_form(raw));
                    let mut response = render_settings(&state, &gateway, &headers, &staff, &correction).await?;
                    *response.status_mut() = Code::BAD_REQUEST;
                    return Ok(response);
                };
                let value: Updated = call(&state, &gateway, &headers, &staff, Action::SetLimit { limit_nusd }).await?;
                if !value.updated || value.profile_id.as_deref().is_some_and(|id| !profile_id(id)) { return Err(Code::BAD_GATEWAY); }
                redirect(PAGE)
            }
            "discover_models" if input.endpoint_id.as_deref().is_some_and(endpoint_id) && input.model.is_none() && input.profile_id.is_none() && input.limit.is_none() && secret.is_empty() => {
                let id = input.endpoint_id.as_deref().ok_or(Code::BAD_REQUEST)?;
                let options: Options = call(&state, &gateway, &headers, &staff, Action::Options).await?;
                if !options_valid(&options) { return Err(Code::BAD_GATEWAY); }
                let allowed: &[String] = if id == "openrouter" { &options.openrouter_models } else { &options.endpoints.iter().find(|e| e.id == id).ok_or(Code::FORBIDDEN)?.models };
                let discovered: Discovered = call(&state, &gateway, &headers, &staff, Action::DiscoverModels { endpoint_id: id }).await?;
                if discovered.models.len() > 128 || discovered.models.iter().any(|m| !model_id(m) || !allowed.contains(m)) { return Err(Code::BAD_GATEWAY); }
                let usage: Option<Usage> = match call(&state, &gateway, &headers, &staff, Action::Usage).await { Ok(value) => Some(value), Err(Code::FORBIDDEN) => return Err(Code::FORBIDDEN), Err(_) => None };
                render_settings(&state, &gateway, &headers, &staff, &content(&options, usage.as_ref(), Some(&discovered.models))).await
            }
            "openrouter_start" if input.endpoint_id.is_none() && input.model.as_deref().is_some_and(model_id) && input.profile_id.is_none() && input.limit.is_none() && secret.is_empty() => {
                let model = input.model.as_deref().ok_or(Code::BAD_REQUEST)?;
                let options: Options = call(&state, &gateway, &headers, &staff, Action::Options).await?;
                if !options_valid(&options) || !options.openrouter_models.iter().any(|m| m == model) {
                    return Err(Code::FORBIDDEN);
                }
                let value: OpenRouterStart = call(&state, &gateway, &headers, &staff, Action::OpenrouterStart { model }).await?;
                let value = match value {
                    OpenRouterStart::Authorize(value) => value,
                    OpenRouterStart::Updated(value) => {
                        if !value.updated || !value.profile_id.as_deref().is_some_and(profile_id) {
                            return Err(Code::BAD_GATEWAY);
                        }
                        gateway.invalidate_actor(&staff.actor)?;
                        return redirect(PAGE);
                    }
                };
                let uri = url::Url::parse(&value.url).map_err(|_| Code::BAD_GATEWAY)?;
                if uri.scheme() != "https"
                    || uri.host_str() != Some("openrouter.ai")
                    || uri.port().is_some()
                    || !uri.username().is_empty()
                    || uri.password().is_some()
                    || uri.fragment().is_some()
                    || uri.path() != "/auth"
                    || value.url.len() > 4096
                {
                    return Err(Code::BAD_GATEWAY);
                }
                let mut fields = std::collections::BTreeMap::new();
                for (key, value) in uri.query_pairs() {
                    if !matches!(key.as_ref(), "state" | "code_challenge" | "code_challenge_method" | "callback_url") || fields.insert(key.into_owned(), value.into_owned()).is_some() { return Err(Code::BAD_GATEWAY); }
                }
                let provider_state = fields.get("state").filter(|v| valid_state(v)).ok_or(Code::BAD_GATEWAY)?;
                if fields.len() != 4 || fields.get("code_challenge").is_none_or(|v| !valid_state(v))
                    || fields.get("code_challenge_method").is_none_or(|v| v != "S256")
                    || fields.get("callback_url").is_none_or(|v| v != &format!("https://{}{CALLBACK}", state.expected_hostname))
                { return Err(Code::BAD_GATEWAY); }
                let handle = opaque_id()?;
                let mut all = gateway.personal_pending.lock().map_err(|_| Code::SERVICE_UNAVAILABLE)?;
                let now = Instant::now();
                all.retain(|_, p| p.until > now && !(p.actor == staff.actor && p.session == staff.session));
                if all.len() >= 128 || all.contains_key(provider_state) {
                    return Err(Code::SERVICE_UNAVAILABLE);
                }
                all.insert(
                    provider_state.clone(),
                    Pending { until: now + TIMEOUT, actor: staff.actor.clone(), session: staff.session.clone(), handle: handle.clone(), code: None, authorize: Zeroizing::new(value.url), redirected: false },
                );
                let expiry = now + TIMEOUT;
                let key = provider_state.clone();
                let weak = Arc::downgrade(&gateway);
                tokio::spawn(async move {
                    tokio::time::sleep_until(expiry.into()).await;
                    if let Some(gateway) = weak.upgrade()
                        && let Ok(mut pending) = gateway.personal_pending.lock()
                        && pending.get(&key).is_some_and(|item| item.until == expiry)
                    {
                        pending.remove(&key);
                    }
                });
                let body = format!("<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Continue sign in</title><link rel=\"stylesheet\" href=\"/app/shell.css\"></head><body><main><h1>Continue sign in</h1><p><a href=\"{GO}\">Continue to OpenRouter</a></p></main></body></html>");
                let mut response = secured(([(header::CONTENT_TYPE, "text/html; charset=utf-8")], body).into_response());
                let cookie = format!("{COOKIE}={handle}; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age=300");
                response.headers_mut().insert(header::SET_COOKIE, HeaderValue::from_str(&cookie).map_err(|_| Code::SERVICE_UNAVAILABLE)?);
                Ok(response)
            }
            _ => Err(Code::BAD_REQUEST),
        }
    }
    .await;
    result.unwrap_or_else(bad)
}

async fn go(State(state): State<AppState>, Extension(gateway): Extension<Arc<AssistantGateway>>, headers: HeaderMap) -> Response {
    let result = async {
        let staff = admit(&state, &headers, &gateway).await?;
        let handle = pending_cookie(&headers).ok_or(Code::FORBIDDEN)?;
        let mut all = gateway.personal_pending.lock().map_err(|_| Code::SERVICE_UNAVAILABLE)?;
        let now = Instant::now();
        all.retain(|_, p| p.until > now);
        let item = all
            .values_mut()
            .find(|p| p.handle == handle && p.actor == staff.actor && p.session == staff.session && !p.redirected)
            .ok_or(Code::FORBIDDEN)?;
        item.redirected = true;
        redirect(&item.authorize)
    }
    .await;
    result.unwrap_or_else(bad)
}

/// External GET cannot rely on Auth's SameSite=Strict cookie. Keep the provider
/// values in memory and redirect to a clean, same-origin page before the user acts.
async fn callback(
    State(state): State<AppState>,
    Extension(gateway): Extension<Arc<AssistantGateway>>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    let result = (|| {
        if !host_ok(&headers, &state.expected_hostname) {
            return Err(Code::MISDIRECTED_REQUEST);
        }
        let query = query.filter(|q| q.len() <= 4096).ok_or(Code::BAD_REQUEST)?;
        let mut values = url::form_urlencoded::parse(query.as_bytes());
        let mut state_value = None;
        let mut code = None;
        for (name, value) in values.by_ref() {
            match name.as_ref() {
                "state"
                    if state_value.is_none()
                        && !value.is_empty()
                        && value.len() == 43
                        && value.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')) =>
                {
                    state_value = Some(Zeroizing::new(value.into_owned()))
                }
                "code" if code.is_none() && !value.is_empty() && value.len() <= 2048 && value.bytes().all(|b| b.is_ascii_graphic()) => {
                    code = Some(Zeroizing::new(value.into_owned()))
                }
                _ => return Err(Code::BAD_REQUEST),
            }
        }
        let state_value = state_value.ok_or(Code::BAD_REQUEST)?;
        let code = code.ok_or(Code::BAD_REQUEST)?;
        let mut all = gateway.personal_pending.lock().map_err(|_| Code::SERVICE_UNAVAILABLE)?;
        let now = Instant::now();
        all.retain(|_, item| item.until > now);
        let pending = all.get_mut(state_value.as_str()).filter(|p| p.redirected && p.code.is_none()).ok_or(Code::FORBIDDEN)?;
        pending.code = Some(code);
        let handle = pending.handle.clone();
        let mut response = redirect(LANDING)?;
        let cookie = format!("{COOKIE}={handle}; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age=300");
        response.headers_mut().insert(header::SET_COOKIE, HeaderValue::from_str(&cookie).map_err(|_| Code::SERVICE_UNAVAILABLE)?);
        Ok(response)
    })();
    result.unwrap_or_else(bad)
}
async fn landing(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !host_ok(&headers, &state.expected_hostname) {
        return bad(Code::MISDIRECTED_REQUEST);
    }
    let body = format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>Complete sign in</title><link rel=\"stylesheet\" href=\"/app/shell.css\"></head><body><main><h1>Complete sign in</h1><p>Continue to finish connecting your personal AI account.</p><form method=\"post\" action=\"{LANDING}\">{}</form></main></body></html>",
        Button::main("Continue").submit()
    );
    safe_form(([(header::CONTENT_TYPE, "text/html; charset=utf-8")], body).into_response())
}
fn valid_state(value: &str) -> bool {
    value.len() == 43 && value.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn pending_cookie(headers: &HeaderMap) -> Option<String> {
    let mut found = None;
    for line in headers.get_all(header::COOKIE) {
        for entry in line.to_str().ok()?.split(';') {
            if let Some((name, value)) = entry.trim().split_once('=')
                && name == COOKIE
            {
                if found.is_some() || value.len() != 32 || !value.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')) {
                    return None;
                }
                found = Some(value.to_owned());
            }
        }
    }
    found
}
async fn finish(State(state): State<AppState>, Extension(gateway): Extension<Arc<AssistantGateway>>, headers: HeaderMap) -> Response {
    let result = async {
        if !exact_origin(&headers, &state.expected_hostname) {
            return Err(Code::FORBIDDEN);
        }
        let staff = admit(&state, &headers, &gateway).await?;
        let handle = pending_cookie(&headers).ok_or(Code::FORBIDDEN)?;
        let (provider_state, pending) = {
            let mut all = gateway.personal_pending.lock().map_err(|_| Code::SERVICE_UNAVAILABLE)?;
            let now = Instant::now();
            all.retain(|_, item| item.until > now);
            let key = all
                .iter()
                .find(|(_, p)| p.handle == handle && p.actor == staff.actor && p.session == staff.session && p.code.is_some())
                .map(|(key, _)| key.clone())
                .ok_or(Code::FORBIDDEN)?;
            let pending = all.remove(&key).ok_or(Code::FORBIDDEN)?;
            (Zeroizing::new(key), pending)
        };
        let code = pending.code.ok_or(Code::FORBIDDEN)?;
        let receipt: PendingReceipt =
            call(&state, &gateway, &headers, &staff, Action::OpenrouterCallback { state: &provider_state, code: &code }).await?;
        if receipt.pending.len() != 64 || !receipt.pending.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')) {
            return Err(Code::BAD_GATEWAY);
        }
        gateway.invalidate_actor(&staff.actor)?;
        let staff = admit(&state, &headers, &gateway).await?;
        let value: Updated = call(&state, &gateway, &headers, &staff, Action::OpenrouterCommit { pending: &receipt.pending }).await?;
        if !value.updated || value.profile_id.as_deref().is_some_and(|id| !profile_id(id)) {
            return Err(Code::BAD_GATEWAY);
        }
        gateway.invalidate_actor(&staff.actor)?;
        let mut response = redirect(PAGE)?;
        response
            .headers_mut()
            .insert(header::SET_COOKIE, HeaderValue::from_static("__Host-ai-pending=; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age=0"));
        Ok(response)
    }
    .await;
    result.unwrap_or_else(bad)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connection_list_uses_shared_tables_and_keeps_removal_on_a_separate_page() {
        let html = example();
        assert_eq!(html.matches(r#"class="list-table""#).count(), 2);
        assert!(html.contains(r#"aria-labelledby="saved-connections""#) && html.contains(r#"aria-labelledby="usage""#));
        assert!(html.contains(r#"class="cell-state""#) && html.contains(r#"class="cell-actions""#));
        assert!(!html.contains("Sign in with OpenRouter"));
        assert!(html.contains("Change model") && html.contains("example/alternate"));
        assert!(!html.contains(r#"<option value="example/research""#));
        assert_eq!(html.matches(r#"value="select_profile""#).count(), 1);
        assert_eq!(html.matches(r#"value="review_remove_profile""#).count(), 2);
        assert!(!html.contains(r#"value="remove_profile""#));
        assert!(html.contains("USD 1.20"));
        assert!(html.contains(r#"form="refresh-firm""#) && html.contains(r#"id="refresh-firm""#));
        for form in html.split("<form ").skip(1) {
            let (fields, _) = form.split_once("</form>").unwrap();
            if fields.contains(r#"value="discover_models""#) {
                assert!(!fields.contains(r#"name="key""#) && !fields.contains(r#"name="model""#));
            }
        }
    }

    #[test]
    fn unavailable_profiles_remain_visible_for_removal_but_cannot_be_selected() {
        let mut o = Options { tasks: None, endpoints: vec![], openrouter_models: vec![], active: None, profiles: vec![] };
        assert!(!o.visible());
        o.endpoints.push(Endpoint { id: "local".into(), name: "Local".into(), models: vec!["example".into()], key_required: false });
        assert!(o.visible());
        o.endpoints.clear();
        let id = "a".repeat(32);
        o.profiles.push(Profile { id: id.clone(), endpoint_id: "old".into(), model: "example-model".into(), available: false });
        assert!(o.visible() && options_valid(&o));
        let list = saved_connections(&o);
        assert!(list.contains("Unavailable") && list.contains("review_remove_profile") && !list.contains("select_profile"));
        assert_eq!(review_removal(&o, &"b".repeat(32)), Err(Code::FORBIDDEN));
        let confirm = review_removal(&o, &id).unwrap();
        assert!(confirm.contains("example-model") && confirm.contains("Cancel") && confirm.contains(&id));
        assert!(confirm.contains(r#"value="remove_profile""#) && confirm.contains(r#"class="danger-button""#));
    }
}
