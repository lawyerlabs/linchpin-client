//! Personal AI connections. The runtime owns keys, PKCE and policy; this gateway owns the staff session.
use super::{AppState, AssistantGateway, Staff, admit_current as admit, confirm_access, exact_origin, forward_json, host_ok, html_escape, opaque_id};
use crate::router::{Shell, identity, page, session_tag, ui::Button};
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
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Options {
    endpoints: Vec<Endpoint>,
    openrouter_models: Vec<String>,
    active: Option<Active>,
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
    endpoint_id: String,
    model: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Updated {
    updated: bool,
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
        && o.active.as_ref().is_none_or(|a| endpoint_id(&a.endpoint_id) && model_id(&a.model))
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
pub(super) async fn available(state: &AppState, gateway: &Arc<AssistantGateway>, headers: &HeaderMap, staff: &Staff) -> bool {
    call::<Options>(state, gateway, headers, staff, Action::Options)
        .await
        .is_ok_and(|o| options_valid(&o) && (!o.endpoints.is_empty() || !o.openrouter_models.is_empty() || o.active.is_some()))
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
fn form(fields: &str, action: &str, text: &str) -> String {
    format!(
        "<form method=\"post\" action=\"{PAGE}\"><input type=\"hidden\" name=\"action\" value=\"{action}\">{fields}{}</form>",
        Button::main(text).submit()
    )
}
fn choice(model: &str) -> String {
    format!("<option value=\"{}\">{}</option>", html_escape(model), html_escape(model))
}
fn content(o: &Options) -> String {
    let mut rows = String::new();
    let active = o.active.as_ref();
    if !o.openrouter_models.is_empty() {
        let models = o.openrouter_models.iter().map(|m| choice(m)).collect::<String>();
        let connected = active.is_some_and(|a| a.endpoint_id == "openrouter");
        let mut action =
            form(&format!("<label>Model <select name=\"model\">{models}</select></label>"), "openrouter_start", "Sign in with OpenRouter");
        if connected {
            action.push_str(&form("", "disconnect", "Disconnect"));
        }
        let status = active
            .filter(|a| a.endpoint_id == "openrouter")
            .map_or_else(|| "Not set up".to_owned(), |a| format!("Saved · {}", html_escape(&a.model)));
        rows.push_str(&format!("<tr><th scope=\"row\">OpenRouter</th><td class=\"cell-state\">{status}</td><td>{action}</td></tr>"));
    }
    for e in &o.endpoints {
        let models = e.models.iter().map(|m| choice(m)).collect::<String>();
        let key = if e.key_required {
            "<label>Personal key <input type=\"password\" name=\"key\" autocomplete=\"off\" maxlength=\"512\" required></label>"
        } else {
            ""
        };
        let fields = format!(
            "<input type=\"hidden\" name=\"endpoint_id\" value=\"{}\"><label>Model <select name=\"model\">{models}</select></label>{key}",
            html_escape(&e.id)
        );
        let connected = active.is_some_and(|a| a.endpoint_id == e.id);
        let disconnect = if connected { form("", "disconnect", "Disconnect") } else { String::new() };
        rows.push_str(&format!(
            "<tr><th scope=\"row\">Custom endpoint<br>{}</th><td class=\"cell-state\">{}</td><td><details><summary>Configure</summary>{}</details>{disconnect}</td></tr>",
            html_escape(&e.name),
            active.filter(|a| a.endpoint_id == e.id).map_or_else(|| "Not set up".to_owned(), |a| format!("Saved · {}", html_escape(&a.model))),
            form(&fields, "connect_custom", "Connect")
        ));
    }
    let table = if rows.is_empty() {
        "<p>Your administrator has not made any personal AI connections available.</p>".to_owned()
    } else {
        format!(
            "<div class=\"table-scroll personal-ai\"><table class=\"list-table\"><thead><tr><th>Provider</th><th>Status</th><th>Action</th></tr></thead><tbody>{rows}</tbody></table></div>"
        )
    };
    format!(
        "<h1>AI connections</h1><p>Connecting or switching replaces your existing personal connection. Your provider may charge you for use. Saved means your selection was stored; it does not mean a connection test succeeded.</p>{table}"
    )
}
async fn show(State(state): State<AppState>, Extension(gateway): Extension<Arc<AssistantGateway>>, headers: HeaderMap) -> Response {
    let result = async {
        let staff = admit(&state, &headers, &gateway).await?;
        let options: Options = call(&state, &gateway, &headers, &staff, Action::Options).await?;
        if !options_valid(&options) {
            return Err(Code::BAD_GATEWAY);
        }
        let (token, actor, _) = identity(&state, &headers).await.map_err(|r| r.status())?;
        if actor != staff.actor || session_tag(&token) != staff.shell_tag {
            return Err(Code::FORBIDDEN);
        }
        let shell = Shell::read(&state).await.signed_in(&token);
        Ok(safe_form(page(Code::OK, "Personal AI", "settings", &shell, &content(&options))))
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
                if !value.updated {
                    return Err(Code::BAD_GATEWAY);
                }
                gateway.invalidate_actor(&staff.actor)?;
                redirect(PAGE)
            }
            "disconnect" if input.endpoint_id.is_none() && input.model.is_none() && secret.is_empty() => {
                gateway.invalidate_actor(&staff.actor)?;
                let staff = admit(&state, &headers, &gateway).await?;
                let value: Updated = call(&state, &gateway, &headers, &staff, Action::Disconnect).await?;
                if !value.updated {
                    return Err(Code::BAD_GATEWAY);
                }
                gateway.invalidate_actor(&staff.actor)?;
                redirect(PAGE)
            }
            "openrouter_start" if input.endpoint_id.is_none() && input.model.as_deref().is_some_and(model_id) && secret.is_empty() => {
                let model = input.model.as_deref().ok_or(Code::BAD_REQUEST)?;
                let options: Options = call(&state, &gateway, &headers, &staff, Action::Options).await?;
                if !options_valid(&options) || !options.openrouter_models.iter().any(|m| m == model) {
                    return Err(Code::FORBIDDEN);
                }
                let value: Authorize = call(&state, &gateway, &headers, &staff, Action::OpenrouterStart { model }).await?;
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
        if !value.updated {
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
