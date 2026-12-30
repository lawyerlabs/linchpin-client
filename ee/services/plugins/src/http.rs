use crate::{Failure, Outcome, Service, WIRE_LIMIT};
use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::{Path, Request, State},
    http::{HeaderMap, HeaderName, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post, put},
};
use linchpin_plugin_contract::{
    app::AppPlugin,
    wire::{ErrorCode, Response as WireResponse, WireResult},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

pub fn routes(service: Arc<Service>) -> Router {
    Router::new()
        .route("/management/v1/receipt", get(receipt_access).put(install_receipt))
        .route("/management/v1/apps/{app}/receipt", get(app_receipt_access).put(install_app_receipt))
        .route("/service/v1/apps/{app}/access", post(app_access))
        .route("/service/v1/apps/{app}/staff", post(app_staff))
        .route("/management/v1/packages", get(inventory).post(upload))
        .route("/management/v1/packages/{package}/{digest}", get(package_detail))
        .route("/management/v1/packages/{package}/access", get(access_list))
        .route("/management/v1/audit", get(audit_list))
        .route("/management/v1/packages/{package}/{digest}/approval", put(approve).delete(revoke))
        .route("/management/v1/packages/{package}/{digest}/enable", post(enable))
        .route("/management/v1/packages/{package}/disable", post(disable))
        .route("/management/v1/packages/{package}/uninstall", post(uninstall))
        .route("/management/v1/packages/{package}/access/{staff}", put(access))
        .route("/management/v1/packages/{package}/publishers/{staff}", put(publisher))
        .route("/management/v1/packages/{package}/keys", get(key_status))
        .route("/management/v1/packages/{package}/keys/{secret}", put(set_key).delete(delete_key))
        .route("/staff/v1/apps/assistant", get(assistant_access))
        .route("/staff/v1/plugins", get(list))
        .route("/staff/v1/plugins/{package}", get(view))
        .route("/staff/v1/plugins/{package}/actions/{action}/confirm", post(confirm))
        .route("/staff/v1/plugins/{package}/actions/{action}", post(run))
        .with_state(service)
}

fn single_header(headers: &HeaderMap, name: HeaderName) -> Option<&str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(value)
}

/// The revision that the caller showed. A missing, repeated or unreadable header matches no revision.
fn shown_revision(headers: &HeaderMap) -> &str {
    single_header(headers, HeaderName::from_static("linchpin-plugin-revision")).unwrap_or("")
}

fn bearer(headers: &HeaderMap) -> Outcome<String> {
    let token = single_header(headers, header::AUTHORIZATION)
        .and_then(|raw| raw.strip_prefix("Bearer "))
        .filter(|token| token.len() == 64 && token.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')))
        .ok_or(Failure::Denied)?;
    Ok(token.to_owned())
}

async fn body(headers: &HeaderMap, body: Body) -> Outcome<Vec<u8>> {
    if !single_header(headers, header::CONTENT_TYPE)
        .is_some_and(|value| value.split(';').next().is_some_and(|kind| kind.trim().eq_ignore_ascii_case("application/json")))
    {
        return Err(Failure::Invalid);
    }
    to_bytes(body, WIRE_LIMIT).await.map(|bytes| bytes.to_vec()).map_err(|_| Failure::Invalid)
}

async fn response(work: impl FnOnce() -> Outcome<Response> + Send + 'static) -> Response {
    match tokio::task::spawn_blocking(work).await {
        Ok(Ok(value)) => value,
        Ok(Err(error)) => failure(error),
        Err(_) => failure(Failure::Unavailable),
    }
}

fn failure(error: Failure) -> Response {
    let (status, code) = match error {
        Failure::Invalid => (400, "invalid_input"),
        Failure::Denied => (403, "not_authorized"),
        Failure::NotFound => (404, "not_found"),
        Failure::NotReady => (404, "operation_unavailable"),
        Failure::NotActivated => (503, "module_not_activated"),
        Failure::Inactive => (503, "module_inactive"),
        Failure::Rejected => (409, "rejected"),
        Failure::Changed => (409, "plugin_changed"),
        Failure::Unavailable => (503, "unavailable"),
        Failure::OutcomeUnknown => (503, "outcome_unknown"),
        Failure::SetupRequired => (503, "setup_required"),
        Failure::AppPluginNotAllowed => (400, "app_plugin_not_allowed"),
    };
    reply(status, json!({"version": 2, "error": {"code": code}}))
}

fn reply(status: u16, value: Value) -> Response {
    let mut response = (StatusCode::from_u16(status).unwrap_or(StatusCode::SERVICE_UNAVAILABLE), Json(value)).into_response();
    response.headers_mut().insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
    response
}

fn change() -> Response {
    (StatusCode::NO_CONTENT, [(header::CACHE_CONTROL, "no-store")]).into_response()
}

async fn receipt_access(State(service): State<Arc<Service>>, headers: HeaderMap) -> Response {
    response(move || service.receipt_access(&bearer(&headers)?).map(|()| change())).await
}

/// The app that an address names.
fn named(app: &str) -> Outcome<AppPlugin> {
    AppPlugin::ALL.into_iter().find(|known| known.name() == app).ok_or(Failure::NotFound)
}

async fn app_receipt_access(State(service): State<Arc<Service>>, Path(app): Path<String>, headers: HeaderMap) -> Response {
    response(move || service.app_receipt_access(&bearer(&headers)?, named(&app)?).map(|()| change())).await
}

async fn install_receipt(State(service): State<Arc<Service>>, req: Request) -> Response {
    let (parts, stream) = req.into_parts();
    let data = body(&parts.headers, stream).await;
    response(move || service.install_receipt(&bearer(&parts.headers)?, data).map(|()| change())).await
}

async fn install_app_receipt(State(service): State<Arc<Service>>, Path(app): Path<String>, req: Request) -> Response {
    let (parts, stream) = req.into_parts();
    let data = body(&parts.headers, stream).await;
    response(move || service.install_app_receipt(&bearer(&parts.headers)?, named(&app)?, data).map(|()| change())).await
}

/// The credential of an app's own service: 64 lower-hex characters.
fn app_credential(headers: &HeaderMap) -> Outcome<[u8; 32]> {
    let raw = bearer(headers)?;
    let mut credential = [0u8; 32];
    for (i, byte) in credential.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&raw[i * 2..i * 2 + 2], 16).map_err(|_| Failure::Denied)?;
    }
    Ok(credential)
}

async fn app_access(State(service): State<Arc<Service>>, Path(app): Path<String>, req: Request) -> Response {
    let (parts, stream) = req.into_parts();
    // Check the form of the credential before the body is read.
    let credential = match app_credential(&parts.headers) {
        Ok(credential) => credential,
        Err(error) => return failure(error),
    };
    let data = body(&parts.headers, stream).await;
    response(move || {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Access {
            staff: String,
        }
        let access: Access = serde_json::from_slice(&data?).map_err(|_| Failure::Invalid)?;
        if access.staff.len() != 32 || !access.staff.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(Failure::Invalid);
        }
        service
            .app_access(
                named(&app)?,
                &credential,
                &access.staff,
                single_header(&parts.headers, HeaderName::from_static("x-linchpin-draft-templates")) == Some("1"),
            )
            .map(|result| reply(200, result))
    })
    .await
}

async fn app_staff(State(service): State<Arc<Service>>, Path(app): Path<String>, headers: HeaderMap) -> Response {
    response(move || service.app_staff(named(&app)?, &app_credential(&headers)?).map(|result| reply(200, result))).await
}

async fn inventory(State(service): State<Arc<Service>>, headers: HeaderMap) -> Response {
    response(move || service.inventory(&bearer(&headers)?).map(|result| reply(200, result))).await
}

async fn package_detail(State(service): State<Arc<Service>>, Path((package, digest)): Path<(String, String)>, headers: HeaderMap) -> Response {
    response(move || service.package_detail(&bearer(&headers)?, &package, &digest).map(|result| reply(200, result))).await
}

async fn access_list(State(service): State<Arc<Service>>, Path(package): Path<String>, headers: HeaderMap) -> Response {
    response(move || service.access_list(&bearer(&headers)?, &package).map(|result| reply(200, result))).await
}

async fn audit_list(State(service): State<Arc<Service>>, headers: HeaderMap) -> Response {
    response(move || service.audit_list(&bearer(&headers)?).map(|result| reply(200, result))).await
}

async fn upload(State(service): State<Arc<Service>>, req: Request) -> Response {
    let (parts, stream) = req.into_parts();
    let data = body(&parts.headers, stream).await;
    response(move || service.upload(&bearer(&parts.headers)?, &data?).map(|result| reply(201, result))).await
}

async fn approve(State(service): State<Arc<Service>>, Path((package, digest)): Path<(String, String)>, req: Request) -> Response {
    let (parts, stream) = req.into_parts();
    let data = body(&parts.headers, stream).await;
    response(move || service.approve(&bearer(&parts.headers)?, &package, &digest, &data?).map(|()| change())).await
}

async fn revoke(State(service): State<Arc<Service>>, Path((package, digest)): Path<(String, String)>, headers: HeaderMap) -> Response {
    response(move || service.revoke(&bearer(&headers)?, &package, &digest).map(|()| change())).await
}

async fn enable(State(service): State<Arc<Service>>, Path((package, digest)): Path<(String, String)>, headers: HeaderMap) -> Response {
    response(move || service.enable(&bearer(&headers)?, &package, &digest).map(|()| change())).await
}

async fn disable(State(service): State<Arc<Service>>, Path(package): Path<String>, headers: HeaderMap) -> Response {
    response(move || service.stop(&bearer(&headers)?, &package, false).map(|()| change())).await
}

async fn uninstall(State(service): State<Arc<Service>>, Path(package): Path<String>, headers: HeaderMap) -> Response {
    response(move || service.stop(&bearer(&headers)?, &package, true).map(|()| change())).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Access {
    allow: bool,
}

async fn access(State(service): State<Arc<Service>>, Path((package, staff)): Path<(String, String)>, req: Request) -> Response {
    let (parts, stream) = req.into_parts();
    let data = body(&parts.headers, stream).await;
    response(move || {
        let actor = bearer(&parts.headers)?;
        let access: Access = serde_json::from_slice(&data?).map_err(|_| Failure::Invalid)?;
        service.grant(&actor, &package, &staff, access.allow).map(|()| change())
    })
    .await
}

async fn publisher(State(service): State<Arc<Service>>, Path((package, staff)): Path<(String, String)>, req: Request) -> Response {
    let (parts, stream) = req.into_parts();
    let data = body(&parts.headers, stream).await;
    response(move || {
        let actor = bearer(&parts.headers)?;
        let access: Access = serde_json::from_slice(&data?).map_err(|_| Failure::Invalid)?;
        service.publisher(&actor, &package, &staff, access.allow).map(|()| change())
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyValue {
    value: String,
}

async fn key_status(State(service): State<Arc<Service>>, Path(package): Path<String>, headers: HeaderMap) -> Response {
    response(move || service.key_status(&bearer(&headers)?, &package).map(|result| reply(200, result))).await
}

async fn set_key(State(service): State<Arc<Service>>, Path((package, secret)): Path<(String, String)>, req: Request) -> Response {
    let (parts, stream) = req.into_parts();
    let data = body(&parts.headers, stream).await;
    response(move || {
        let actor = bearer(&parts.headers)?;
        let key: KeyValue = serde_json::from_slice(&data?).map_err(|_| Failure::Invalid)?;
        service.set_key(&actor, &package, &secret, &key.value).map(|()| change())
    })
    .await
}

async fn delete_key(State(service): State<Arc<Service>>, Path((package, secret)): Path<(String, String)>, headers: HeaderMap) -> Response {
    response(move || service.delete_key(&bearer(&headers)?, &package, &secret).map(|()| change())).await
}

async fn assistant_access(State(service): State<Arc<Service>>, headers: HeaderMap) -> Response {
    response(move || service.assistant_access(&bearer(&headers)?).map(|()| change())).await
}

async fn list(State(service): State<Arc<Service>>, headers: HeaderMap) -> Response {
    response(move || service.list(&bearer(&headers)?).map(|packages| reply(200, json!({"packages": packages})))).await
}

async fn view(State(service): State<Arc<Service>>, Path(package): Path<String>, headers: HeaderMap) -> Response {
    response(move || service.view(&bearer(&headers)?, &package).map(|details| reply(200, details))).await
}

async fn confirm(State(service): State<Arc<Service>>, Path((package, action)): Path<(String, String)>, req: Request) -> Response {
    let (parts, stream) = req.into_parts();
    let data = body(&parts.headers, stream).await;
    response(move || {
        service
            .confirm(&bearer(&parts.headers)?, &package, &action, data, shown_revision(&parts.headers))
            .map(|confirmation| reply(200, json!({"confirmation": confirmation})))
    })
    .await
}

async fn run(State(service): State<Arc<Service>>, Path((package, action)): Path<(String, String)>, req: Request) -> Response {
    let (parts, stream) = req.into_parts();
    let data = body(&parts.headers, stream).await;
    response(move || {
        let confirmation = single_header(&parts.headers, HeaderName::from_static("linchpin-plugin-confirmation"));
        let (status, result) = service.run(&bearer(&parts.headers)?, &package, &action, data, confirmation, shown_revision(&parts.headers))?;
        Ok(reply(status, wire_result(result)))
    })
    .await
}

fn wire_result(result: WireResponse) -> Value {
    match result {
        WireResponse::Failure(error) => {
            let code = match error {
                ErrorCode::InvalidInput => "invalid_input",
                ErrorCode::NotAuthorized => "not_authorized",
                ErrorCode::OperationUnavailable => "operation_unavailable",
                ErrorCode::NotFound => "not_found",
                ErrorCode::Rejected => "rejected",
                ErrorCode::Unavailable => "unavailable",
                ErrorCode::SetupRequired => "setup_required",
            };
            json!({"version": 2, "error": {"code": code}})
        }
        WireResponse::Success(WireResult::Status { .. }) => json!({"version": 2, "result": {"type": "status/v1", "status": "accepted"}}),
        WireResponse::Success(WireResult::Card { title, fields, sections, source }) => json!({
            "version": 2,
            "result": {
                "type": "card/v1",
                "title": title,
                "fields": fields.into_iter().map(|field| json!({"label": field.label, "value": field.value})).collect::<Vec<_>>(),
                "sections": sections.into_iter().map(|section| json!({
                    "label": section.label, "truncated": section.truncated,
                    "items": section.items.into_iter().map(|item| match item.url {
                        Some(url) => json!({"text": item.text, "url": url}),
                        None => json!({"text": item.text}),
                    }).collect::<Vec<_>>(),
                })).collect::<Vec<_>>(),
                "source": {"name": source.name, "operation": source.operation, "fetched_at": source.fetched_at},
            }
        }),
    }
}
