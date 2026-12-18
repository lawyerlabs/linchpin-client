//! Staff sender and device routes on the private management listener (share-admin-proposed
//! §Operation matrix): sender list and add, sender disable, enrolment-code issue, device list and
//! device revoke. Mount on this listener only; the public router has no staff routes. Each request
//! runs the checks in §Commit and disclosure boundary before it answers. Readiness is not served.
use crate::admission::{AdmissionClient, AdmissionConfig, Decision, Identity};
use crate::store::{Gated, SenderInfo, SenderPage, Store};
use crate::{ApiError, http::json};
use axum::Router;
use axum::extract::{Path as Id, RawQuery, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use linchpin_share_workflow::wire::ErrorCode;
use serde_json::{Value, json as j};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// The contract's bound from a `effect` or `disclosure` check to the next gate or write.
pub(crate) const GATE: Duration = Duration::from_millis(2000);

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ManagementConfig {
    listen: SocketAddr,
    auth_origin: String,
    auth_installation_id: String,
    product_installation_id: String,
    binding_firm_id: String,
    service_credential_file: PathBuf,
}

/// Prepare the separate loopback management socket. Operators expose it only through their
/// private TLS edge. The public Share edge must never route to it.
pub async fn listener(
    store: Store,
    path: &Path,
    verification: Option<crate::verification::Context>,
) -> Result<(tokio::net::TcpListener, Router), &'static str> {
    let data = std::fs::read(path).map_err(|_| "cannot read sender management configuration")?;
    let config: ManagementConfig = serde_json::from_slice(&data).map_err(|_| "invalid sender management configuration")?;
    if !config.listen.ip().is_loopback() {
        return Err("sender management must listen on a literal loopback address");
    }
    let admission = AdmissionConfig::new(
        config.auth_installation_id,
        &config.auth_origin,
        None,
        config.service_credential_file,
        config.product_installation_id,
        config.binding_firm_id,
    )
    .map_err(|_| "invalid sender management binding")?;
    // Fail closed: the database must hold this exact binding before any staff route mounts.
    let bound = store
        .installation_matches(admission.product_installation_id(), admission.auth_installation_id(), admission.binding_firm_id())
        .map_err(|_| "cannot read the Share installation binding")?;
    if !bound {
        return Err("the Share installation binding does not match sender management configuration");
    }
    let client = AdmissionClient::new(&admission).map_err(|_| "cannot build sender management admission")?;
    let socket = tokio::net::TcpListener::bind(config.listen).await.map_err(|_| "cannot bind private sender management listener")?;
    Ok((socket, routes_configured(store, client, verification)))
}

#[derive(Clone)]
struct Management {
    store: Store,
    auth: Arc<AdmissionClient>,
    verification: Option<crate::verification::Context>,
}

pub fn routes(store: Store, auth: AdmissionClient) -> Router {
    routes_configured(store, auth, None)
}

fn routes_configured(store: Store, auth: AdmissionClient, verification: Option<crate::verification::Context>) -> Router {
    Router::new()
        .route("/manage/v1/senders", get(list).post(add))
        .route("/manage/v1/senders/{sender_id}/disable", axum::routing::post(disable))
        .route("/manage/v1/senders/{sender_id}/enable", axum::routing::post(enable))
        .route("/manage/v1/senders/{sender_id}/enrolment-code", axum::routing::post(issue))
        .route("/manage/v1/devices", get(devices))
        .route("/manage/v1/devices/{device_id}/revoke", axum::routing::post(revoke))
        .route("/manage/v2/installations/{installation}/senders", get(scoped_list).post(scoped_add))
        .route("/manage/v2/installations/{installation}/senders/{sender_id}/disable", axum::routing::post(scoped_disable))
        .route("/manage/v2/installations/{installation}/senders/{sender_id}/enable", axum::routing::post(scoped_enable))
        .route("/manage/v2/installations/{installation}/senders/{sender_id}/enrolment-code", axum::routing::post(scoped_issue))
        .route("/manage/v2/installations/{installation}/devices", get(scoped_devices))
        .route("/manage/v2/installations/{installation}/devices/{device_id}/revoke", axum::routing::post(scoped_revoke))
        .route("/manage/v2/installations/{installation}/verification/synthetic", axum::routing::post(scoped_verification))
        .route("/manage/v2/installations/{installation}/verification/context", get(scoped_verification_context))
        .layer(middleware::from_fn(no_store))
        .with_state(Management { store, auth: Arc::new(auth), verification })
}

async fn scoped_verification_context(State(management): State<Management>, Id(installation): Id<String>, headers: HeaderMap) -> Response {
    let result = async {
        const OPERATION: &str = "share.verification.synthetic";
        let token = subject(&headers)?;
        let target = j!({ "type": "share_installation", "id": management.auth.product_installation_id() });
        let (first, _) = check(&management.auth, OPERATION, "admission", &target, &token).await?;
        if installation != management.auth.product_installation_id() {
            return Err(early_error(&management.auth, OPERATION, &first, &token, "not_available").await);
        }
        let body = match &management.verification {
            Some(context) => json(
                StatusCode::OK,
                &j!({
                    "share_installation_id": management.auth.product_installation_id(),
                    "auth_installation_id": management.auth.auth_installation_id(),
                    "recipient_origin": context.origin,
                    "bundle_id": context.bundle_id,
                }),
            ),
            None => json(StatusCode::SERVICE_UNAVAILABLE, &j!({"error": "verification_unavailable"})),
        }
        .map_err(store_failure)?;
        disclose(&management.auth, OPERATION, &target, &token, &first, body).await
    }
    .await;
    response(result)
}

async fn scoped_verification(State(management): State<Management>, Id(installation): Id<String>, headers: HeaderMap) -> Response {
    let result = async {
        const OPERATION: &str = "share.verification.synthetic";
        let token = subject(&headers)?;
        let target = j!({ "type": "share_installation", "id": management.auth.product_installation_id() });
        let (first, _) = check(&management.auth, OPERATION, "admission", &target, &token).await?;
        if installation != management.auth.product_installation_id() {
            return Err(early_error(&management.auth, OPERATION, &first, &token, "not_available").await);
        }
        let Some(context) = management.verification.clone() else {
            let body = json(StatusCode::SERVICE_UNAVAILABLE, &j!({ "error": "verification_unavailable" })).map_err(store_failure)?;
            return disclose(&management.auth, OPERATION, &target, &token, &first, body).await;
        };
        let (effect, sent) = check(&management.auth, OPERATION, "effect", &target, &token).await?;
        if effect != first {
            return Err(UNAVAILABLE);
        }
        let store = management.store.clone();
        let origin = context.origin.clone();
        let outcome = tokio::task::spawn_blocking(move || crate::verification::run(&store, &origin, sent)).await;
        let outcome = match outcome {
            Ok(crate::verification::Outcome::NotStarted(Gated::Failed(ApiError(ErrorCode::Conflict)))) => {
                let body = json(StatusCode::CONFLICT, &j!({"error": "verification_in_progress"})).map_err(store_failure)?;
                return disclose(&management.auth, OPERATION, &target, &token, &first, body).await;
            }
            Ok(crate::verification::Outcome::NotStarted(_)) => {
                let body = json(StatusCode::SERVICE_UNAVAILABLE, &j!({"error": "verification_unavailable"})).map_err(store_failure)?;
                return disclose(&management.auth, OPERATION, &target, &token, &first, body).await;
            }
            Ok(crate::verification::Outcome::Finished { received, cleanup_complete }) => (received, cleanup_complete),
            Err(_) => return Err(Failure(StatusCode::SERVICE_UNAVAILABLE, "result_withheld")),
        };
        let body = json(
            StatusCode::OK,
            &j!({
                "share_installation_id": management.auth.product_installation_id(),
                "auth_installation_id": management.auth.auth_installation_id(),
                "recipient_origin": context.origin,
                "bundle_id": context.bundle_id,
                "observed_at": management.store.now(),
                "recipient_verified": outcome.0,
                "storage_status": if outcome.0 { "available" } else { "unverified" },
                "cleanup_complete": outcome.1,
            }),
        )
        .map_err(|_| Failure(StatusCode::SERVICE_UNAVAILABLE, "result_withheld"))?;
        match disclose(&management.auth, OPERATION, &target, &token, &first, body).await {
            Ok(response) => Ok(response),
            Err(_) => Err(Failure(StatusCode::SERVICE_UNAVAILABLE, "result_withheld")),
        }
    }
    .await;
    response(result)
}

async fn scope(management: &Management, installation: &str, headers: &HeaderMap) -> Result<(), Failure> {
    let token = subject(headers)?;
    let target = j!({ "type": "share_installation", "id": management.auth.product_installation_id() });
    let (first, _) = check(&management.auth, "share.sender.list", "admission", &target, &token).await?;
    if installation != management.auth.product_installation_id() {
        return Err(early_error(&management.auth, "share.sender.list", &first, &token, "not_available").await);
    }
    Ok(())
}

async fn scoped_list(State(m): State<Management>, Id(installation): Id<String>, query: RawQuery, headers: HeaderMap) -> Response {
    if let Err(failure) = scope(&m, &installation, &headers).await {
        return response(Err(failure));
    }
    list(State(m), query, headers).await
}

async fn scoped_add(State(m): State<Management>, Id(installation): Id<String>, request: Request) -> Response {
    if let Err(failure) = scope(&m, &installation, request.headers()).await {
        return response(Err(failure));
    }
    add(State(m), request).await
}

async fn scoped_disable(State(m): State<Management>, Id((installation, sender)): Id<(String, String)>, headers: HeaderMap) -> Response {
    if let Err(failure) = scope(&m, &installation, &headers).await {
        return response(Err(failure));
    }
    disable(State(m), Id(sender), headers).await
}

async fn scoped_enable(State(m): State<Management>, Id((installation, sender)): Id<(String, String)>, headers: HeaderMap) -> Response {
    if let Err(failure) = scope(&m, &installation, &headers).await {
        return response(Err(failure));
    }
    enable(State(m), Id(sender), headers).await
}

async fn scoped_issue(State(m): State<Management>, Id((installation, sender)): Id<(String, String)>, headers: HeaderMap) -> Response {
    if let Err(failure) = scope(&m, &installation, &headers).await {
        return response(Err(failure));
    }
    issue(State(m), Id(sender), headers).await
}

async fn scoped_devices(State(m): State<Management>, Id(installation): Id<String>, query: RawQuery, headers: HeaderMap) -> Response {
    if let Err(failure) = scope(&m, &installation, &headers).await {
        return response(Err(failure));
    }
    devices_inner(m, query.0, headers, true).await
}

async fn scoped_revoke(State(m): State<Management>, Id((installation, device)): Id<(String, String)>, headers: HeaderMap) -> Response {
    if let Err(failure) = scope(&m, &installation, &headers).await {
        return response(Err(failure));
    }
    revoke(State(m), Id(device), headers).await
}

async fn no_store(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    response.headers_mut().insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
    response
}

#[derive(Clone, Copy)]
pub(crate) struct Failure(pub(crate) StatusCode, pub(crate) &'static str);
pub(crate) const UNAUTHENTICATED: Failure = Failure(StatusCode::UNAUTHORIZED, "staff_auth_required");
pub(crate) const INVALID: Failure = Failure(StatusCode::BAD_REQUEST, "invalid_request");
pub(crate) const UNAVAILABLE: Failure = Failure(StatusCode::SERVICE_UNAVAILABLE, "admission_unavailable");
pub(crate) const EXPIRED: Failure = Failure(StatusCode::SERVICE_UNAVAILABLE, "admission_expired");

/// The delegated token from `Authorization: Bearer`. Share never parses it as identity.
pub(crate) fn subject(headers: &HeaderMap) -> Result<Zeroizing<String>, Failure> {
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    let token = values.next().and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")).ok_or(UNAUTHENTICATED)?;
    if values.next().is_some() || token.len() != 64 || !token.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(UNAUTHENTICATED);
    }
    Ok(Zeroizing::new(token.to_owned()))
}

/// Maps an admission deny reason to the contract's HTTP status and code.
pub(crate) fn deny(reason: &'static str) -> Failure {
    match reason {
        "not_authenticated" | "expired" => UNAUTHENTICATED,
        "unknown_operation" => UNAVAILABLE,
        _ => Failure(StatusCode::FORBIDDEN, reason),
    }
}

/// One admission check on a blocking thread. `sent` is taken before the RPC starts, so the 2000 ms
/// gate runs from the send, not from the reply. A deny or failure ends the request with no write.
pub(crate) async fn check(
    auth: &Arc<AdmissionClient>,
    operation: &'static str,
    phase: &'static str,
    target: &Value,
    token: &Zeroizing<String>,
) -> Result<(Identity, Instant), Failure> {
    let auth = auth.clone();
    let target = target.clone();
    let token = token.clone();
    let sent = Instant::now();
    match tokio::task::spawn_blocking(move || auth.check(operation, phase, &target, &token)).await.map_err(|_| UNAVAILABLE)? {
        Decision::Allow(identity) => Ok((identity, sent)),
        Decision::Deny(reason) => Err(deny(reason)),
        Decision::Unavailable => Err(UNAVAILABLE),
    }
}

/// Sends `body` only after the disclosure check passes and within the gate from its send.
pub(crate) async fn disclose(
    auth: &Arc<AdmissionClient>,
    operation: &'static str,
    target: &Value,
    token: &Zeroizing<String>,
    first: &Identity,
    body: Response,
) -> Result<Response, Failure> {
    let (identity, sent) = check(auth, operation, "disclosure", target, token).await?;
    if identity != *first || sent.elapsed() > GATE {
        return Err(EXPIRED);
    }
    Ok(body)
}

/// An early target-dependent outcome. Share sends only the fixed `code`, after an error disclosure
/// allow on the `operation_error` target, with no write and no other body field.
/// `not_available` is 404; `sender_unlinked` is 409 and only for a truly unlinked sender.
pub(crate) async fn early_error(
    auth: &Arc<AdmissionClient>,
    operation: &'static str,
    first: &Identity,
    token: &Zeroizing<String>,
    code: &'static str,
) -> Failure {
    let target = j!({ "type": "operation_error", "id": auth.product_installation_id() });
    let status = if code == "sender_unlinked" { StatusCode::CONFLICT } else { StatusCode::NOT_FOUND };
    match check(auth, operation, "disclosure", &target, token).await {
        Ok((identity, sent)) if identity == *first && sent.elapsed() <= GATE => Failure(status, code),
        Ok(_) => EXPIRED,
        Err(failure) => failure,
    }
}

fn sender_json(s: &SenderInfo) -> Value {
    j!({ "sender_id": s.sender_id, "display_name": s.display_name, "linked": s.linked, "auth_user_id": s.auth_user_id, "disabled_at": s.disabled_at })
}

pub(crate) fn response(result: Result<Response, Failure>) -> Response {
    let mut response = result.unwrap_or_else(|Failure(status, error)| {
        json(status, &j!({ "error": error })).unwrap_or_else(|_| StatusCode::SERVICE_UNAVAILABLE.into_response())
    });
    response.headers_mut().insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
    response
}

/// The `after` cursor from the query string. Other parameters are ignored.
fn after_cursor(query: Option<&str>) -> Option<String> {
    url::form_urlencoded::parse(query?.as_bytes()).find(|(k, _)| k == "after").map(|(_, v)| v.into_owned())
}

async fn list(State(management): State<Management>, RawQuery(query): RawQuery, headers: HeaderMap) -> Response {
    let result = async {
        let token = subject(&headers)?;
        let target = j!({ "type": "share_installation", "id": management.auth.product_installation_id() });
        let (first, _) = check(&management.auth, "share.sender.list", "admission", &target, &token).await?;
        let store = management.store.clone();
        let after = after_cursor(query.as_deref());
        let page: SenderPage =
            tokio::task::spawn_blocking(move || store.senders(after.as_deref())).await.map_err(|_| UNAVAILABLE)?.map_err(store_failure)?;
        let body = json(StatusCode::OK, &j!({ "senders": page.senders.iter().map(sender_json).collect::<Vec<_>>(), "next_after": page.next_after }))
            .map_err(store_failure)?;
        disclose(&management.auth, "share.sender.list", &target, &token, &first, body).await
    }
    .await;
    response(result)
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct AddSender {
    auth_user_id: String,
    display_name: String,
}

async fn add(State(management): State<Management>, request: Request) -> Response {
    let result = async {
        let token = subject(request.headers())?;
        let body = read_json::<AddSender>(request).await?;
        let auth_user_id = body.auth_user_id.clone();
        // The admission target carries no auth_user_id; effect and disclosure carry it.
        let admission_target = j!({ "type": "auth_user", "id": auth_user_id });
        let target = j!({ "type": "auth_user", "id": auth_user_id, "auth_user_id": auth_user_id });
        let (first, _) = check(&management.auth, "share.sender.add", "admission", &admission_target, &token).await?;
        let auth_installation = management.auth.auth_installation_id().to_owned();
        let (effect, effect_sent) = check(&management.auth, "share.sender.add", "effect", &target, &token).await?;
        if effect != first {
            return Err(UNAVAILABLE);
        }
        // Prepare and write under one transaction. The write must start within the gate.
        let store = management.store.clone();
        let display_name = body.display_name.clone();
        let user_for_write = auth_user_id.clone();
        let write = tokio::task::spawn_blocking(move || {
            store.add_linked_sender_gated(effect_sent, &auth_installation, &user_for_write, &display_name).map_err(|g| {
                gated(g, |e| match e.0 {
                    ErrorCode::Conflict => Failure(StatusCode::CONFLICT, "already_linked"),
                    _ => store_failure(e),
                })
            })
        })
        .await
        .map_err(|_| UNAVAILABLE)?;
        use crate::store::AddLinkedOutcome;
        let (_sender_id, body_json) = match write {
            Ok(AddLinkedOutcome::Created(id)) => {
                let b = json(StatusCode::CREATED, &j!({ "sender_id": id.clone() })).map_err(store_failure)?;
                (id, b)
            }
            // Disabled sender: return existing ID so the client calls enable.
            Ok(AddLinkedOutcome::ExistingDisabled(id)) => {
                let b = json(StatusCode::CONFLICT, &j!({ "error": "already_linked", "sender_id": id.clone(), "disabled": true }))
                    .map_err(store_failure)?;
                (id, b)
            }
            Err(Failure(StatusCode::CONFLICT, "already_linked")) => {
                // Early outcome: disclose the existing enabled sender ID under a canonical check.
                let existing = management.store.sender_for_user(management.auth.auth_installation_id(), &auth_user_id).map_err(store_failure)?;
                let id = existing.ok_or(UNAVAILABLE)?;
                let body = json(StatusCode::CONFLICT, &j!({ "error": "already_linked", "sender_id": id })).map_err(store_failure)?;
                return disclose(&management.auth, "share.sender.add", &target, &token, &first, body).await;
            }
            Err(failure) => return Err(failure),
        };
        // Committed (or found disabled). A failed disclosure withholds the result.
        match check(&management.auth, "share.sender.add", "disclosure", &target, &token).await {
            Ok((identity, sent)) if identity == first && sent.elapsed() <= GATE => Ok(body_json),
            Ok(_) => Ok(withheld(EXPIRED)),
            Err(failure) => Ok(withheld(failure)),
        }
    }
    .await;
    response(result)
}

async fn disable(State(management): State<Management>, Id(sender_id): Id<String>, headers: HeaderMap) -> Response {
    let result = async {
        let token = subject(&headers)?;
        let target = j!({ "type": "share_sender", "id": sender_id });
        let (first, _) = check(&management.auth, "share.sender.disable", "admission", &target, &token).await?;
        // Prepare: an unknown sender gets an error disclosure and no effect check.
        let store = management.store.clone();
        let id = sender_id.clone();
        let link = tokio::task::spawn_blocking(move || store.sender_link(&id)).await.map_err(|_| UNAVAILABLE)?.map_err(store_failure)?;
        let Some(link) = link else {
            return Err(early_error(&management.auth, "share.sender.disable", &first, &token, "not_available").await);
        };
        // Canonical target only. The stored link stays local and is never sent to Auth.
        let (effect, effect_sent) = check(&management.auth, "share.sender.disable", "effect", &target, &token).await?;
        if effect != first {
            return Err(UNAVAILABLE);
        }
        let store = management.store.clone();
        let id = sender_id.clone();
        let written = tokio::task::spawn_blocking(move || {
            // Atomic: the link must still match the prepared read. Already disabled is success.
            store.disable_sender_checked_gated(effect_sent, &id, &link).map_err(|g| gated(g, store_failure))
        })
        .await
        .map_err(|_| UNAVAILABLE)?;
        match written {
            Ok(()) => {}
            Err(Failure(StatusCode::NOT_FOUND, "not_available")) => {
                return Err(early_error(&management.auth, "share.sender.disable", &first, &token, "not_available").await);
            }
            Err(failure) => return Err(failure),
        }
        let body = json(StatusCode::OK, &j!({ "sender_id": sender_id })).map_err(store_failure)?;
        match check(&management.auth, "share.sender.disable", "disclosure", &target, &token).await {
            Ok((identity, sent)) if identity == first && sent.elapsed() <= GATE => Ok(body),
            Ok(_) => Ok(withheld(EXPIRED)),
            Err(failure) => Ok(withheld(failure)),
        }
    }
    .await;
    response(result)
}

async fn enable(State(management): State<Management>, Id(sender_id): Id<String>, headers: HeaderMap) -> Response {
    let result = async {
        let token = subject(&headers)?;
        let target = j!({ "type": "share_sender", "id": sender_id });
        let (first, _) = check(&management.auth, "share.sender.enable", "admission", &target, &token).await?;
        // Prepare: an unknown sender gets an error disclosure and no effect check.
        let store = management.store.clone();
        let id = sender_id.clone();
        let link = tokio::task::spawn_blocking(move || store.sender_link(&id)).await.map_err(|_| UNAVAILABLE)?.map_err(store_failure)?;
        let Some(_link) = link else {
            return Err(early_error(&management.auth, "share.sender.enable", &first, &token, "not_available").await);
        };
        let (effect, effect_sent) = check(&management.auth, "share.sender.enable", "effect", &target, &token).await?;
        if effect != first {
            return Err(UNAVAILABLE);
        }
        let store = management.store.clone();
        let id = sender_id.clone();
        let written = tokio::task::spawn_blocking(move || store.enable_sender_gated(effect_sent, &id).map_err(|g| gated(g, store_failure)))
            .await
            .map_err(|_| UNAVAILABLE)?;
        match written {
            Ok(()) => {}
            Err(Failure(StatusCode::NOT_FOUND, "not_available")) => {
                return Err(early_error(&management.auth, "share.sender.enable", &first, &token, "not_available").await);
            }
            Err(failure) => return Err(failure),
        }
        let body = json(StatusCode::OK, &j!({ "sender_id": sender_id })).map_err(store_failure)?;
        match check(&management.auth, "share.sender.enable", "disclosure", &target, &token).await {
            Ok((identity, sent)) if identity == first && sent.elapsed() <= GATE => Ok(body),
            Ok(_) => Ok(withheld(EXPIRED)),
            Err(failure) => Ok(withheld(failure)),
        }
    }
    .await;
    response(result)
}

async fn issue(State(management): State<Management>, Id(sender_id): Id<String>, headers: HeaderMap) -> Response {
    let result = async {
        let token = subject(&headers)?;
        let target = j!({ "type": "share_sender", "id": sender_id });
        let (first, _) = check(&management.auth, "share.enrolment_code.issue", "admission", &target, &token).await?;
        // Prepare: the stored link decides which Auth user the effect check names.
        let store = management.store.clone();
        let id = sender_id.clone();
        let link = tokio::task::spawn_blocking(move || store.sender_link(&id)).await.map_err(|_| UNAVAILABLE)?.map_err(store_failure)?;
        let Some(link) = link.filter(|l| !l.disabled) else {
            return Err(early_error(&management.auth, "share.enrolment_code.issue", &first, &token, "not_available").await);
        };
        let (Some(installation), Some(auth_user_id)) = (link.auth_installation_id.clone(), link.auth_user_id.clone()) else {
            return Err(early_error(&management.auth, "share.enrolment_code.issue", &first, &token, "sender_unlinked").await);
        };
        if installation != management.auth.auth_installation_id() {
            return Err(early_error(&management.auth, "share.enrolment_code.issue", &first, &token, "not_available").await);
        }
        let effect_target = j!({ "type": "share_sender", "id": sender_id, "auth_user_id": auth_user_id });
        let (effect, effect_sent) = check(&management.auth, "share.enrolment_code.issue", "effect", &effect_target, &token).await?;
        if effect != first {
            return Err(UNAVAILABLE);
        }
        let store = management.store.clone();
        let id = sender_id.clone();
        let user = auth_user_id.clone();
        let installation_for_write = installation.clone();
        let code = tokio::task::spawn_blocking(move || {
            store.issue_linked_code_gated(effect_sent, &id, &installation_for_write, &user).map_err(|g| {
                gated(g, |e| match e.0 {
                    // A link that moved during the write is a target change, not a prepare-time unlink.
                    ErrorCode::Conflict => Failure(StatusCode::NOT_FOUND, "not_available"),
                    ErrorCode::NotAvailable => Failure(StatusCode::NOT_FOUND, "not_available"),
                    _ => store_failure(e),
                })
            })
        })
        .await
        .map_err(|_| UNAVAILABLE)?;
        let code = match code {
            Ok(code) => code,
            // Nothing committed: early disclosure with the fixed code, no code body.
            Err(Failure(_, "sender_unlinked")) => {
                return Err(early_error(&management.auth, "share.enrolment_code.issue", &first, &token, "sender_unlinked").await);
            }
            Err(Failure(_, "not_available")) => {
                return Err(early_error(&management.auth, "share.enrolment_code.issue", &first, &token, "not_available").await);
            }
            Err(failure) => return Err(failure),
        };
        // Committed. The code is released only after the disclosure allow and a recheck that the
        // sender is enabled and this exact code is still pending. Otherwise it is withheld.
        let body = json(StatusCode::CREATED, &j!({ "code": code.code, "expires_at": code.expires_at })).map_err(store_failure)?;
        let disclosed = match check(&management.auth, "share.enrolment_code.issue", "disclosure", &effect_target, &token).await {
            Ok((identity, sent)) if identity == first && sent.elapsed() <= GATE => sent,
            Ok(_) => return Ok(withheld(EXPIRED)),
            Err(failure) => return Ok(withheld(failure)),
        };
        let store = management.store.clone();
        let id = sender_id.clone();
        let hash = code.hash.clone();
        let still_pending = tokio::task::spawn_blocking(move || store.code_still_pending(&id, &hash)).await.map_err(|_| UNAVAILABLE)?;
        // Re-gate from the disclosure send, immediately before the plaintext leaves.
        match still_pending {
            Ok(true) if disclosed.elapsed() <= GATE => Ok(body),
            Ok(true) => Ok(withheld(EXPIRED)),
            Ok(false) => Ok(withheld(Failure(StatusCode::NOT_FOUND, "not_available"))),
            Err(e) => Ok(withheld(store_failure(e))),
        }
    }
    .await;
    response(result)
}

async fn devices(State(management): State<Management>, RawQuery(query): RawQuery, headers: HeaderMap) -> Response {
    devices_inner(management, query, headers, false).await
}

async fn devices_inner(management: Management, query: Option<String>, headers: HeaderMap, include_name: bool) -> Response {
    let result = async {
        let token = subject(&headers)?;
        let sender = query_param(query.as_deref(), "sender");
        let (operation, target) = match &sender {
            Some(id) => ("share.device.list", j!({ "type": "share_sender", "id": id })),
            None => ("share.device.list", j!({ "type": "share_installation", "id": management.auth.product_installation_id() })),
        };
        let (first, _) = check(&management.auth, operation, "admission", &target, &token).await?;
        let store = management.store.clone();
        let filter = sender.clone();
        // A sender filter reads the sender and its devices in one snapshot; a missing sender is
        // an error disclosure, never an empty list.
        let rows = tokio::task::spawn_blocking(move || match filter {
            Some(id) => store.sender_devices(&id),
            None => store.devices(None).map(Some),
        })
        .await
        .map_err(|_| UNAVAILABLE)?
        .map_err(store_failure)?;
        let Some(rows) = rows else {
            return Err(early_error(&management.auth, operation, &first, &token, "not_available").await);
        };
        let devices: Vec<_> = rows.iter().map(|device| {
            if include_name {
                j!({ "device_id": device.id, "sender_id": device.sender_id, "name": device.name, "created_at": device.created_at, "revoked_at": device.revoked_at })
            } else {
                device_json(device)
            }
        }).collect();
        let body = json(StatusCode::OK, &j!({ "devices": devices })).map_err(store_failure)?;
        disclose(&management.auth, operation, &target, &token, &first, body).await
    }
    .await;
    response(result)
}

async fn revoke(State(management): State<Management>, Id(device_id): Id<String>, headers: HeaderMap) -> Response {
    let result = async {
        let token = subject(&headers)?;
        let target = j!({ "type": "share_device", "id": device_id });
        let (first, _) = check(&management.auth, "share.device.revoke", "admission", &target, &token).await?;
        let store = management.store.clone();
        let id = device_id.clone();
        // Prepare: the device must exist before an effect check.
        let owner = tokio::task::spawn_blocking({
            let store = store.clone();
            let id = id.clone();
            move || store.device_sender(&id)
        })
        .await
        .map_err(|_| UNAVAILABLE)?
        .map_err(store_failure)?;
        if owner.is_none() {
            return Err(early_error(&management.auth, "share.device.revoke", &first, &token, "not_available").await);
        }
        let (effect, effect_sent) = check(&management.auth, "share.device.revoke", "effect", &target, &token).await?;
        if effect != first {
            return Err(UNAVAILABLE);
        }
        let written = tokio::task::spawn_blocking(move || {
            store.revoke_device_gated(effect_sent, &id).map_err(|g| {
                gated(g, |e| match e.0 {
                    ErrorCode::NotAvailable => Failure(StatusCode::NOT_FOUND, "not_available"),
                    _ => store_failure(e),
                })
            })
        })
        .await
        .map_err(|_| UNAVAILABLE)?;
        match written {
            Ok(()) => {}
            Err(Failure(StatusCode::NOT_FOUND, "not_available")) => {
                return Err(early_error(&management.auth, "share.device.revoke", &first, &token, "not_available").await);
            }
            Err(failure) => return Err(failure),
        }
        let body = json(StatusCode::OK, &j!({ "device_id": device_id })).map_err(store_failure)?;
        match check(&management.auth, "share.device.revoke", "disclosure", &target, &token).await {
            Ok((identity, sent)) if identity == first && sent.elapsed() <= GATE => Ok(body),
            Ok(_) => Ok(withheld(EXPIRED)),
            Err(failure) => Ok(withheld(failure)),
        }
    }
    .await;
    response(result)
}

fn query_param(query: Option<&str>, key: &str) -> Option<String> {
    url::form_urlencoded::parse(query?.as_bytes()).find(|(k, _)| k == key).map(|(_, v)| v.into_owned())
}

fn device_json(d: &crate::store::DeviceInfo) -> Value {
    j!({ "device_id": d.id, "sender_id": d.sender_id, "revoked_at": d.revoked_at })
}

pub(crate) async fn read_json<T: serde::de::DeserializeOwned>(request: Request) -> Result<T, Failure> {
    let content_type = request.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok());
    if content_type.and_then(|v| v.split(';').next()).map(str::trim) != Some("application/json") {
        return Err(INVALID);
    }
    let bytes = axum::body::to_bytes(request.into_body(), 4096).await.map_err(|_| INVALID)?;
    linchpin_share_workflow::strict_json::from_slice(&bytes).map_err(|_| INVALID)
}

/// A failed post-commit check. The body is `result_withheld` with the underlying reason in the
/// `reason` field; the result and any code are never sent.
fn withheld(failure: Failure) -> Response {
    let body = j!({ "error": "result_withheld", "reason": failure.1 });
    let mut response = json(failure.0, &body).unwrap_or_else(|_| StatusCode::SERVICE_UNAVAILABLE.into_response());
    response.headers_mut().insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
    response
}

/// A gated write's failure. An expired gate is `admission_expired`; a store error goes to `map`.
pub(crate) fn gated(failure: Gated, map: impl FnOnce(ApiError) -> Failure) -> Failure {
    match failure {
        Gated::Expired => EXPIRED,
        Gated::Failed(e) => map(e),
    }
}

pub(crate) fn store_failure(error: ApiError) -> Failure {
    match error.0 {
        ErrorCode::InvalidRequest => INVALID,
        ErrorCode::Conflict => Failure(StatusCode::CONFLICT, "already_linked"),
        // Target-missing errors are handled at the route layer with an error disclosure. Reaching
        // here means the write hit a target that vanished, so it is not an admission failure.
        ErrorCode::NotAvailable => Failure(StatusCode::NOT_FOUND, "not_available"),
        _ => Failure(StatusCode::SERVICE_UNAVAILABLE, "admission_unavailable"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::admission::{Decision, Identity};
    use crate::clock::ManualClock;
    use crate::config::Limits;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    type Test = Result<(), ApiError>;

    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const INSTALL: &str = "lpa_00000000000000000000000000000001";

    fn allow() -> Decision {
        Decision::Allow(Identity { firm_id: "firm-test".into(), user_id: "usr_one".into(), device_id: "dev_staff".into() })
    }

    fn store() -> Result<(tempfile::TempDir, Store), ApiError> {
        let dir = tempfile::tempdir().map_err(ApiError::from)?;
        let store = Store::open_in_memory(dir.path(), Arc::new(ManualClock::new(1_800_000_000)), Limits::default())?;
        Ok((dir, store))
    }

    async fn send(app: &Router, method: &str, path: &str, body: Body) -> Result<(StatusCode, Value), ApiError> {
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header("authorization", format!("Bearer {TOKEN}"))
            .header("content-type", "application/json")
            .body(body)
            .map_err(|_| ErrorCode::NotAvailable)?;
        let res = app.clone().oneshot(req).await.map_err(|_| ErrorCode::NotAvailable)?;
        let status = res.status();
        let bytes = res.into_body().collect().await.map_err(|_| ErrorCode::NotAvailable)?.to_bytes();
        Ok((status, serde_json::from_slice(&bytes).unwrap_or(Value::Null)))
    }

    fn app(store: &Store, decisions: Vec<Decision>) -> (Router, Arc<std::sync::Mutex<crate::admission::Scripted>>) {
        let (client, state) = AdmissionClient::scripted(decisions);
        (routes(store.clone(), client), state)
    }

    fn ops(state: &Arc<std::sync::Mutex<crate::admission::Scripted>>) -> Result<Vec<(String, String)>, ApiError> {
        Ok(state.lock().map_err(|_| ErrorCode::NotAvailable)?.calls.iter().map(|(o, p, _)| (o.clone(), p.clone())).collect())
    }

    #[tokio::test]
    async fn sender_lists_disclose_linked_auth_user_only_after_admission() -> Test {
        let (_dir, store) = store()?;
        let linked_id = store.add_linked_sender(INSTALL, "usr_one", "Linked")?;
        let legacy_id = store.add_sender("Legacy", "legacy@example.test")?;
        let (app, state) = app(&store, vec![allow(), allow(), allow(), allow(), allow()]);

        let (status, v1) = send(&app, "GET", "/manage/v1/senders", Body::empty()).await?;
        assert_eq!(status, StatusCode::OK);
        let linked = v1["senders"]
            .as_array()
            .and_then(|senders| senders.iter().find(|sender| sender["sender_id"] == linked_id))
            .ok_or(ErrorCode::NotAvailable)?;
        assert_eq!(linked["auth_user_id"], "usr_one");
        let legacy = v1["senders"]
            .as_array()
            .and_then(|senders| senders.iter().find(|sender| sender["sender_id"] == legacy_id))
            .ok_or(ErrorCode::NotAvailable)?;
        assert_eq!(legacy["auth_user_id"], Value::Null);
        assert_eq!(legacy["linked"], false);

        let path = format!("/manage/v2/installations/lps_00000000000000000000000000000001/senders?after={}", linked_id.min(legacy_id));
        let (status, v2) = send(&app, "GET", &path, Body::empty()).await?;
        assert_eq!(status, StatusCode::OK);
        let v2_senders = v2["senders"].as_array().ok_or(ErrorCode::NotAvailable)?;
        assert_eq!(v2_senders.len(), 1, "the scoped list must retain its cursor behavior");
        if v2_senders[0]["linked"] == true {
            assert_eq!(v2_senders[0]["auth_user_id"], "usr_one");
        } else {
            assert_eq!(v2_senders[0]["auth_user_id"], Value::Null);
        }
        assert_eq!(
            ops(&state)?,
            [
                ("share.sender.list".into(), "admission".into()),
                ("share.sender.list".into(), "disclosure".into()),
                ("share.sender.list".into(), "admission".into()),
                ("share.sender.list".into(), "admission".into()),
                ("share.sender.list".into(), "disclosure".into()),
            ]
        );
        Ok(())
    }

    #[tokio::test]
    async fn verification_is_authorized_and_explicitly_unavailable_without_effects() -> Test {
        let (_dir, store) = store()?;
        let (app, state) = app(&store, vec![allow(), allow()]);
        let path = "/manage/v2/installations/lps_00000000000000000000000000000001/verification/synthetic";
        let (status, body) = send(&app, "POST", path, Body::empty()).await?;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body, j!({"error": "verification_unavailable"}));
        assert_eq!(
            ops(&state)?,
            [("share.verification.synthetic".into(), "admission".into()), ("share.verification.synthetic".into(), "disclosure".into())]
        );
        Ok(())
    }

    #[tokio::test]
    async fn verification_refuses_wrong_installation_before_effect() -> Test {
        let (_dir, store) = store()?;
        let (app, state) = app(&store, vec![allow(), allow()]);
        let path = "/manage/v2/installations/lps_00000000000000000000000000000002/verification/synthetic";
        let (status, body) = send(&app, "POST", path, Body::empty()).await?;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body, j!({"error": "not_available"}));
        assert_eq!(
            ops(&state)?,
            [("share.verification.synthetic".into(), "admission".into()), ("share.verification.synthetic".into(), "disclosure".into())]
        );
        Ok(())
    }

    #[tokio::test]
    async fn verification_denied_at_effect_creates_nothing() -> Test {
        let dir = tempfile::tempdir().map_err(ApiError::from)?;
        let db = dir.path().join("share.sqlite");
        let store = Store::open(&db, &dir.path().join("blobs"), Arc::new(ManualClock::new(1_800_000_000)), Limits::default())?
            .with_plan_authority("3f2504e0-4f89-41d3-9a0c-0305e82c3301".into(), std::collections::BTreeMap::new())?;
        store.provision_free_plan("3f2504e0-4f89-41d3-9a0c-0305e82c3301")?;
        let (client, checks) = AdmissionClient::scripted(vec![allow(), Decision::Deny("not_permitted")]);
        let context = crate::verification::Context { origin: "http://127.0.0.1:1".into(), bundle_id: "synthetic-bundle".into() };
        let app = routes_configured(store.clone(), client, Some(context));
        let path = "/manage/v2/installations/lps_00000000000000000000000000000001/verification/synthetic";
        let (status, _) = send(&app, "POST", path, Body::empty()).await?;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(store.senders(None)?.senders.is_empty());
        let conn = rusqlite::Connection::open(db).map_err(ApiError::from)?;
        let runs: i64 = conn.query_row("SELECT COUNT(*) FROM verification_runs", [], |row| row.get(0)).map_err(ApiError::from)?;
        assert_eq!(runs, 0);
        assert_eq!(ops(&checks)?.len(), 2);
        Ok(())
    }

    #[tokio::test]
    async fn verification_does_not_disclose_when_authorization_is_lost() -> Test {
        let (_dir, store) = store()?;
        let (app, state) = app(&store, vec![allow(), Decision::Deny("not_permitted")]);
        let path = "/manage/v2/installations/lps_00000000000000000000000000000001/verification/synthetic";
        let (status, body) = send(&app, "POST", path, Body::empty()).await?;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(body, j!({"error": "not_permitted"}));
        assert_eq!(ops(&state)?.len(), 2);
        Ok(())
    }

    #[tokio::test]
    async fn verification_opens_fixed_share_without_using_a_full_free_allowance() -> Test {
        use chrono::Datelike;
        use std::collections::BTreeMap;
        let dir = tempfile::tempdir().map_err(ApiError::from)?;
        let clock = Arc::new(ManualClock::new(1_800_000_000));
        let db = dir.path().join("share.sqlite");
        let deployment = "3f2504e0-4f89-41d3-9a0c-0305e82c3301";
        let store =
            Store::open(&db, &dir.path().join("blobs"), clock, Limits::default())?.with_plan_authority(deployment.to_owned(), BTreeMap::new())?;
        store.provision_free_plan(deployment)?;
        let now = chrono::DateTime::from_timestamp(store.now(), 0).ok_or(ApiError(ErrorCode::ServiceUnavailable))?;
        let month =
            now.date_naive().with_day(1).and_then(|d| d.and_hms_opt(0, 0, 0)).ok_or(ApiError(ErrorCode::ServiceUnavailable))?.and_utc().timestamp();
        let db_conn = rusqlite::Connection::open(&db).map_err(ApiError::from)?;
        for n in 0..5 {
            db_conn
                .execute("INSERT INTO publication_usage (share_id, month_start) VALUES (?1, ?2)", rusqlite::params![format!("prior-{n}"), month])
                .map_err(ApiError::from)?;
        }
        drop(db_conn);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.map_err(ApiError::from)?;
        let origin = format!("http://{}", listener.local_addr().map_err(ApiError::from)?);
        let server = tokio::spawn(crate::http::serve(store.clone(), crate::http::Network::default(), listener));
        let (client, checks) = AdmissionClient::scripted(vec![allow(), allow(), allow()]);
        let context = crate::verification::Context { origin: origin.clone(), bundle_id: "synthetic-bundle".into() };
        let app = routes_configured(store.clone(), client, Some(context));
        let path = "/manage/v2/installations/lps_00000000000000000000000000000001/verification/synthetic";
        let (status, body) = send(&app, "POST", path, Body::empty()).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["recipient_verified"], true);
        assert_eq!(body["storage_status"], "available");
        assert_eq!(body["cleanup_complete"], true);
        assert_eq!(body["recipient_origin"], origin);
        assert!(!body.to_string().contains("verification.txt"));
        assert!(!body.to_string().contains("Linchpin Share verification."));
        assert_eq!(store.plan_usage()?.used, 5);
        assert!(store.senders(None)?.senders.is_empty());
        let (context_client, context_checks) = AdmissionClient::scripted(vec![allow(), allow()]);
        let context = crate::verification::Context { origin: origin.clone(), bundle_id: "synthetic-bundle".into() };
        let context_app = routes_configured(store.clone(), context_client, Some(context));
        let context_path = "/manage/v2/installations/lps_00000000000000000000000000000001/verification/context";
        let (context_status, context_body) = send(&context_app, "GET", context_path, Body::empty()).await?;
        assert_eq!(context_status, StatusCode::OK);
        assert_eq!(context_body["bundle_id"], body["bundle_id"]);
        assert_eq!(context_body["recipient_origin"], body["recipient_origin"]);
        assert_eq!(ops(&context_checks)?.len(), 2);
        assert_eq!(
            ops(&checks)?,
            [
                ("share.verification.synthetic".into(), "admission".into()),
                ("share.verification.synthetic".into(), "effect".into()),
                ("share.verification.synthetic".into(), "disclosure".into()),
            ]
        );
        let (client, checks) = AdmissionClient::scripted(vec![allow(), allow(), Decision::Deny("not_permitted")]);
        let context = crate::verification::Context { origin, bundle_id: "synthetic-bundle".into() };
        let app = routes_configured(store.clone(), client, Some(context));
        let (status, body) = send(&app, "POST", path, Body::empty()).await?;
        server.abort();
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body, j!({"error": "result_withheld"}));
        assert_eq!(ops(&checks)?.len(), 3);
        assert_eq!(store.plan_usage()?.used, 5);
        assert!(store.senders(None)?.senders.is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn scoped_write_refuses_another_installation_before_effect() -> Test {
        let (_dir, store) = store()?;
        let sender = store.add_linked_sender(INSTALL, "usr_one", "Synthetic")?;
        let (app, state) = app(&store, vec![allow(), allow()]);
        let path = format!("/manage/v2/installations/lps_00000000000000000000000000000002/senders/{sender}/disable");
        let (status, body) = send(&app, "POST", &path, Body::empty()).await?;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body, j!({"error":"not_available"}));
        assert!(store.senders(None)?.senders.iter().any(|row| row.sender_id == sender && row.disabled_at.is_none()));
        assert_eq!(ops(&state)?, [("share.sender.list".into(), "admission".into()), ("share.sender.list".into(), "disclosure".into())]);
        Ok(())
    }

    #[tokio::test]
    async fn scoped_wrong_installation_denial_discloses_no_target_result() -> Test {
        let (_dir, store) = store()?;
        let (app, state) = app(&store, vec![Decision::Deny("not_permitted")]);
        let path = "/manage/v2/installations/lps_00000000000000000000000000000002/senders/snd_missing/disable";
        let (status, body) = send(&app, "POST", path, Body::empty()).await?;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(body, j!({"error":"not_permitted"}));
        assert_eq!(ops(&state)?, [("share.sender.list".into(), "admission".into())]);
        Ok(())
    }

    #[tokio::test]
    async fn disable_unknown_sender_discloses_then_not_available() -> Test {
        let (_d, store) = store()?;
        let (app, state) = app(&store, vec![allow(), allow()]);
        let (status, body) = send(&app, "POST", "/manage/v1/senders/snd_missing/disable", Body::empty()).await?;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body, j!({"error": "not_available"}));
        assert_eq!(ops(&state)?, [("share.sender.disable".into(), "admission".into()), ("share.sender.disable".into(), "disclosure".into())]);
        Ok(())
    }

    #[tokio::test]
    async fn disable_linked_sender_uses_canonical_target_only() -> Test {
        let (_d, store) = store()?;
        let id = store.add_linked_sender(INSTALL, "usr_one", "Linked")?;
        let (app, state) = app(&store, vec![allow(), allow(), allow()]);
        let (status, _) = send(&app, "POST", &format!("/manage/v1/senders/{id}/disable"), Body::empty()).await?;
        assert_eq!(status, StatusCode::OK);
        let calls = state.lock().map_err(|_| ErrorCode::NotAvailable)?.calls.clone();
        for (_, _, target) in &calls {
            assert!(target.get("auth_user_id").is_none(), "stored Auth user must not reach Auth: {target}");
        }
        assert!(store.senders(None)?.senders.iter().any(|s| s.sender_id == id && s.disabled_at.is_some()));
        Ok(())
    }

    #[tokio::test]
    async fn disable_is_idempotent_for_an_already_disabled_sender() -> Test {
        let (_d, store) = store()?;
        let id = store.add_linked_sender(INSTALL, "usr_one", "Linked")?;
        store.disable_sender(&id)?;
        let (app, _) = app(&store, vec![allow(), allow(), allow()]);
        let (status, _) = send(&app, "POST", &format!("/manage/v1/senders/{id}/disable"), Body::empty()).await?;
        assert_eq!(status, StatusCode::OK);
        Ok(())
    }

    #[tokio::test]
    async fn issue_for_unlinked_sender_discloses_sender_unlinked_without_code() -> Test {
        let (_d, store) = store()?;
        let id = store.add_sender("Legacy", "legacy@example.test")?;
        let (app, state) = app(&store, vec![allow(), allow()]);
        let (status, body) = send(&app, "POST", &format!("/manage/v1/senders/{id}/enrolment-code"), Body::empty()).await?;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body, j!({"error": "sender_unlinked"}));
        assert_eq!(ops(&state)?.len(), 2, "admission and error disclosure only, no effect check");
        Ok(())
    }

    #[tokio::test]
    async fn issue_success_releases_the_code_after_disclosure_and_recheck() -> Test {
        let (_d, store) = store()?;
        let id = store.add_linked_sender(INSTALL, "usr_one", "Linked")?;
        let (app, state) = app(&store, vec![allow(), allow(), allow(), allow()]);
        let (status, body) = send(&app, "POST", &format!("/manage/v1/senders/{id}/enrolment-code"), Body::empty()).await?;
        assert_eq!(status, StatusCode::CREATED);
        assert!(body["code"].as_str().is_some_and(|c| !c.is_empty()));
        assert_eq!(ops(&state)?.len(), 3, "admission, effect, disclosure");
        Ok(())
    }

    #[tokio::test]
    async fn issue_with_failed_disclosure_withholds_the_code() -> Test {
        let (_d, store) = store()?;
        let id = store.add_linked_sender(INSTALL, "usr_one", "Linked")?;
        let (app, _) = app(&store, vec![allow(), allow(), Decision::Unavailable]);
        let (status, body) = send(&app, "POST", &format!("/manage/v1/senders/{id}/enrolment-code"), Body::empty()).await?;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body, j!({"error": "result_withheld", "reason": "admission_unavailable"}));
        assert!(body.get("code").is_none());
        Ok(())
    }

    #[tokio::test]
    async fn devices_for_missing_sender_discloses_not_available() -> Test {
        let (_d, store) = store()?;
        let (app, _) = app(&store, vec![allow(), allow()]);
        let (status, body) = send(&app, "GET", "/manage/v1/devices?sender=snd_missing", Body::empty()).await?;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body, j!({"error": "not_available"}));
        Ok(())
    }

    #[tokio::test]
    async fn revoke_missing_device_discloses_not_available() -> Test {
        let (_d, store) = store()?;
        let (app, _) = app(&store, vec![allow(), allow()]);
        let (status, body) = send(&app, "POST", "/manage/v1/devices/dev_missing/revoke", Body::empty()).await?;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body, j!({"error": "not_available"}));
        Ok(())
    }

    // ── enable tests ──────────────────────────────────────────────────────────

    #[tokio::test]
    async fn enable_unknown_sender_discloses_not_available() -> Test {
        let (_d, store) = store()?;
        let (app, state) = app(&store, vec![allow(), allow()]);
        let (status, body) = send(&app, "POST", "/manage/v1/senders/snd_missing/enable", Body::empty()).await?;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body, j!({"error": "not_available"}));
        assert_eq!(ops(&state)?, [("share.sender.enable".into(), "admission".into()), ("share.sender.enable".into(), "disclosure".into())]);
        Ok(())
    }

    #[tokio::test]
    async fn enable_is_idempotent_for_an_already_enabled_sender() -> Test {
        let (_d, store) = store()?;
        let id = store.add_linked_sender(INSTALL, "usr_one", "Linked")?;
        let (app, state) = app(&store, vec![allow(), allow(), allow()]);
        let (status, body) = send(&app, "POST", &format!("/manage/v1/senders/{id}/enable"), Body::empty()).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["sender_id"], id.as_str());
        // Admission, effect, disclosure — same shape as disable.
        assert_eq!(
            ops(&state)?,
            [
                ("share.sender.enable".into(), "admission".into()),
                ("share.sender.enable".into(), "effect".into()),
                ("share.sender.enable".into(), "disclosure".into()),
            ]
        );
        Ok(())
    }

    #[tokio::test]
    async fn disable_then_enable_restores_same_sender_id_and_keeps_devices_revoked() -> Test {
        let (_d, store) = store()?;
        let id = store.add_linked_sender(INSTALL, "usr_one", "Linked")?;
        // Create a device via enrolment then revoke it.
        let code = store.create_enrol_code(&id)?;
        let (device_id, _) = store.enrol(&code.code, "Test laptop")?;
        // Issue a second code (for the "old code unusable" check).
        let old_code = store.issue_linked_code(&id, INSTALL, "usr_one")?;
        store.disable_sender(&id)?;
        // After disable: old code is not pending.
        assert!(!store.code_still_pending(&id, &old_code.hash)?, "old code must not be pending after disable");
        // Now re-enable via the route.
        let (app, _) = app(&store, vec![allow(), allow(), allow()]);
        let (status, body) = send(&app, "POST", &format!("/manage/v1/senders/{id}/enable"), Body::empty()).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["sender_id"], id.as_str(), "same sender ID after re-enable");

        // Sender is active again.
        let row = store.senders(None)?.senders.into_iter().find(|s| s.sender_id == id).ok_or(ErrorCode::NotAvailable)?;
        assert!(row.disabled_at.is_none(), "sender must be active after enable");

        // Enable retires devices enrolled before the disable.
        let devices = store.sender_devices(&id)?.ok_or(ErrorCode::NotAvailable)?;
        let dev = devices.iter().find(|d| d.id == device_id).ok_or(ErrorCode::NotAvailable)?;
        assert!(dev.revoked_at.is_some(), "device from before the disable must be revoked by re-enable");

        // Old enrolment code remains unusable.
        assert!(!store.code_still_pending(&id, &old_code.hash)?, "old enrolment code must remain unusable after re-enable");
        assert!(store.enrol(&old_code.code, "Other laptop").is_err(), "old enrolment code must not enrol after re-enable");
        Ok(())
    }

    #[tokio::test]
    async fn add_for_member_with_disabled_sender_returns_same_id_no_duplicate() -> Test {
        let (_d, store) = store()?;
        let id = store.add_linked_sender(INSTALL, "usr_one", "Linked")?;
        store.disable_sender(&id)?;
        let before = store.senders(None)?.senders.len();
        // 3 decisions: admission, effect, disclosure.
        let (app, _) = app(&store, vec![allow(), allow(), allow()]);
        let body_in = r#"{"auth_user_id":"usr_one","display_name":"New name"}"#;
        let (status, body) = send(&app, "POST", "/manage/v1/senders", Body::from(body_in)).await?;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"], "already_linked");
        assert_eq!(body["sender_id"], id.as_str(), "must return the existing disabled sender ID");
        assert_eq!(body["disabled"], true, "must signal the sender is disabled");
        assert_eq!(store.senders(None)?.senders.len(), before, "no second row must be created");
        Ok(())
    }

    #[tokio::test]
    async fn add_for_member_with_enabled_sender_returns_already_linked_without_disabled_flag() -> Test {
        let (_d, store) = store()?;
        let id = store.add_linked_sender(INSTALL, "usr_one", "Linked")?;
        let (app, _) = app(&store, vec![allow(), allow(), allow()]);
        let body_in = r#"{"auth_user_id":"usr_one","display_name":"New name"}"#;
        let (status, body) = send(&app, "POST", "/manage/v1/senders", Body::from(body_in)).await?;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"], "already_linked");
        assert_eq!(body["sender_id"], id.as_str());
        assert!(body.get("disabled").is_none() || body["disabled"].is_null(), "enabled-conflict must not set disabled flag");
        Ok(())
    }

    #[tokio::test]
    async fn non_admin_cannot_enable_sender() -> Test {
        let (_d, store) = store()?;
        let id = store.add_linked_sender(INSTALL, "usr_one", "Linked")?;
        store.disable_sender(&id)?;
        // Admission denied — scripted with a deny decision.
        let (app, state) = app(&store, vec![Decision::Deny("not_permitted")]);
        let (status, body) = send(&app, "POST", &format!("/manage/v1/senders/{id}/enable"), Body::empty()).await?;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(body["error"], "not_permitted");
        // Still disabled.
        let row = store.senders(None)?.senders.into_iter().find(|s| s.sender_id == id).ok_or(ErrorCode::NotAvailable)?;
        assert!(row.disabled_at.is_some(), "denied enable must not change the sender");
        assert_eq!(ops(&state)?, [("share.sender.enable".into(), "admission".into())]);
        Ok(())
    }
}
