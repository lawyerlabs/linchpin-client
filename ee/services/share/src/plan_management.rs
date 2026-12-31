//! Staff-only Share plan routes. Mount on the private management listener;
//! the public recipient and sender router deliberately contains no plan routes.
use crate::store::Store;
use crate::{ApiError, http::json};
use axum::Router;
use axum::body::to_bytes;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use linchpin_auth_client::{
    Server, Trust,
    admission::{AdmissionError, Phase, PlanAdmission, PlanGrant, PlanProduct},
};
use linchpin_share_workflow::wire::ErrorCode;
use std::io::Read;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;
use zeroize::Zeroizing;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ManagementConfig {
    listen: SocketAddr,
    auth_origin: String,
    auth_installation_id: String,
    product_installation_id: String,
    service_credential_file: PathBuf,
}

/// Prepare the separate loopback management socket. Operators expose it only
/// through their private TLS edge. The public Share edge must never route to it.
pub async fn listener(store: Store, path: &Path) -> Result<(tokio::net::TcpListener, Router), &'static str> {
    let data = bounded_file(path, 8192, false)?;
    let config: ManagementConfig = serde_json::from_slice(&data).map_err(|_| "invalid plan management configuration")?;
    if !config.listen.ip().is_loopback() {
        return Err("plan management must listen on a literal loopback address");
    }
    let credential_bytes = bounded_file(&config.service_credential_file, 256, true)?;
    let credential = std::str::from_utf8(&credential_bytes).map_err(|_| "invalid plan management credential")?.trim();
    let credential = serde_json::from_value(serde_json::Value::String(credential.to_owned())).map_err(|_| "invalid plan management credential")?;
    let server = Server::parse(&config.auth_origin).map_err(|_| "invalid private Auth origin")?;
    let authority =
        PlanAdmission::new(server, &Trust::Platform, credential, config.auth_installation_id, config.product_installation_id, PlanProduct::Share)
            .map_err(|_| "invalid plan management binding")?;
    let socket = tokio::net::TcpListener::bind(config.listen).await.map_err(|_| "cannot bind private plan management listener")?;
    Ok((socket, routes(store, authority)))
}

fn bounded_file(path: &Path, limit: u64, private: bool) -> Result<Zeroizing<Vec<u8>>, &'static str> {
    let file = std::fs::File::open(path).map_err(|_| "cannot read plan management configuration")?;
    let info = file.metadata().map_err(|_| "cannot read plan management configuration")?;
    if !info.is_file() || private && !private_permissions(&info) {
        return Err("plan management credentials require a private regular file");
    }
    let mut bytes = Zeroizing::new(Vec::new());
    file.take(limit + 1).read_to_end(&mut bytes).map_err(|_| "cannot read plan management configuration")?;
    if bytes.len() as u64 > limit {
        return Err("plan management configuration exceeds its input limit");
    }
    Ok(bytes)
}

#[cfg(unix)]
fn private_permissions(info: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    info.permissions().mode() & 0o077 == 0
}

#[cfg(not(unix))]
fn private_permissions(_: &std::fs::Metadata) -> bool {
    false
}

#[derive(Clone)]
struct Management {
    store: Store,
    auth: Arc<PlanAdmission>,
}

/// Separate from `http::router_with`, so public ingress cannot acquire staff routes.
pub fn routes(store: Store, auth: PlanAdmission) -> Router {
    Router::new()
        .route("/manage/v1/plan", get(read))
        .route("/manage/v1/plan/activation", post(activate))
        .with_state(Management { store, auth: Arc::new(auth) })
}

#[derive(Clone, Copy)]
struct Failure(StatusCode, &'static str);
const UNAUTHENTICATED: Failure = Failure(StatusCode::UNAUTHORIZED, "not_authenticated");
const INVALID: Failure = Failure(StatusCode::BAD_REQUEST, "invalid_request");
const UNAVAILABLE: Failure = Failure(StatusCode::SERVICE_UNAVAILABLE, "admission_unavailable");

fn subject(headers: &HeaderMap) -> Result<Zeroizing<String>, Failure> {
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    let token = values.next().and_then(|value| value.to_str().ok()).and_then(|value| value.strip_prefix("Bearer ")).ok_or(UNAUTHENTICATED)?;
    if values.next().is_some() || token.len() != 64 || !token.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(UNAUTHENTICATED);
    }
    Ok(Zeroizing::new(token.to_owned()))
}

async fn check(management: &Management, subject: &Zeroizing<String>, activation: bool, phase: Phase, error: bool) -> Result<PlanGrant, Failure> {
    let auth = management.auth.clone();
    let subject = Zeroizing::new(subject.as_str().to_owned());
    tokio::task::spawn_blocking(move || auth.check(&subject, activation, phase, error)).await.map_err(|_| UNAVAILABLE)?.map_err(|error| match error {
        AdmissionError::Denied => Failure(StatusCode::FORBIDDEN, "access_denied"),
        AdmissionError::Unavailable => UNAVAILABLE,
    })
}

async fn read(State(management): State<Management>, headers: HeaderMap, uri: axum::http::Uri) -> Response {
    let result = async {
        let subject = subject(&headers)?;
        let shape = capabilities(&uri)?;
        let first = check(&management, &subject, false, Phase::Admission, false).await?;
        let store = management.store.clone();
        let status = tokio::task::spawn_blocking(move || shape.snapshot(&store).map_err(store_failure)).await.map_err(|_| UNAVAILABLE)?;
        disclose(&management, &subject, &first, false, status).await
    }
    .await;
    response(result)
}

enum Shape {
    Legacy,
    ModulesV1,
    ShareUsageV2,
}

impl Shape {
    fn snapshot(self, store: &Store) -> Result<serde_json::Value, ApiError> {
        match self {
            Self::Legacy => body(store.plan_usage().map(|usage| usage.legacy())),
            Self::ModulesV1 => body(store.plan_usage_modules().map(|usage| usage.legacy())),
            Self::ShareUsageV2 => body(store.plan_usage_modules()),
        }
    }
}

// A separate opt-in lets older Share versions ignore it and respond to
// modules.v1 normally. Older staff clients never send it.
fn capabilities(uri: &axum::http::Uri) -> Result<Shape, Failure> {
    let mut modules = false;
    let mut share_v2 = false;
    for pair in uri.query().unwrap_or_default().split('&') {
        let Some((key, value)) = pair.split_once('=') else { continue };
        match key {
            "capabilities" if !modules && value == "modules.v1" => modules = true,
            "share_usage" if !share_v2 && value == "v2" => share_v2 = true,
            "capabilities" | "share_usage" => return Err(INVALID),
            _ => {}
        }
    }
    match (modules, share_v2) {
        (false, false) => Ok(Shape::Legacy),
        (true, false) => Ok(Shape::ModulesV1),
        (true, true) => Ok(Shape::ShareUsageV2),
        (false, true) => Err(INVALID),
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Activation {
    receipt: String,
}

async fn activate(State(management): State<Management>, request: Request) -> Response {
    let result = async {
        let subject = subject(request.headers())?;
        let first = check(&management, &subject, true, Phase::Admission, false).await?;
        if request.headers().get(header::CONTENT_TYPE).and_then(|value| value.to_str().ok()) != Some("application/json") {
            return Err(INVALID);
        }
        let shape = capabilities(request.uri())?;
        let bytes = to_bytes(request.into_body(), 8192).await.map_err(|_| INVALID)?;
        let activation: Activation = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
        let receipt = Zeroizing::new(activation.receipt);
        let effect = check(&management, &subject, true, Phase::Effect, false).await?;
        if !effect.same_actor(&first) {
            return Err(UNAVAILABLE);
        }
        let store = management.store.clone();
        let result = tokio::task::spawn_blocking(move || {
            store.activate_bound_plan_before(&receipt, effect.deadline).map_err(store_failure)?;
            shape.snapshot(&store).map_err(|_| Failure(StatusCode::SERVICE_UNAVAILABLE, "outcome_unknown"))
        })
        .await
        .unwrap_or(Err(Failure(StatusCode::SERVICE_UNAVAILABLE, "outcome_unknown")));
        disclose(&management, &subject, &first, true, result).await
    }
    .await;
    response(result)
}

async fn disclose(
    management: &Management,
    subject: &Zeroizing<String>,
    first: &PlanGrant,
    activation: bool,
    result: Result<serde_json::Value, Failure>,
) -> Result<Response, Failure> {
    // Prepare the sanitized body before the last check, then start disclosure
    // immediately after validating the actor and its monotonic deadline.
    let error = result.is_err();
    let prepared = response(result.and_then(|usage| json(StatusCode::OK, &usage).map_err(store_failure)));
    let disclosure = check(management, subject, activation, Phase::Disclosure, error).await?;
    if !disclosure.same_actor(first) || Instant::now() >= disclosure.deadline {
        return Err(UNAVAILABLE);
    }
    Ok(prepared)
}

/// Serialize a snapshot for disclosure, refusing a serialization failure
/// rather than emitting a partial body.
fn body<T: serde::Serialize>(snapshot: Result<T, ApiError>) -> Result<serde_json::Value, ApiError> {
    snapshot.and_then(|value| serde_json::to_value(value).map_err(|_| ApiError(ErrorCode::ServiceUnavailable)))
}

fn store_failure(error: ApiError) -> Failure {
    match error.0 {
        ErrorCode::InvalidRequest => Failure(StatusCode::BAD_REQUEST, "receipt_refused"),
        ErrorCode::Conflict => Failure(StatusCode::CONFLICT, "receipt_revision_conflict"),
        _ => Failure(StatusCode::SERVICE_UNAVAILABLE, "plan_unavailable"),
    }
}

fn response(result: Result<Response, Failure>) -> Response {
    let mut response = result.unwrap_or_else(|Failure(status, error)| {
        json(status, &serde_json::json!({ "error": error })).unwrap_or_else(|_| StatusCode::SERVICE_UNAVAILABLE.into_response())
    });
    response.headers_mut().insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::error::{Checked, Must};

    #[test]
    fn old_and_new_staff_negotiate_distinct_snapshots() -> Checked<()> {
        let dir = tempfile::tempdir().must()?;
        let deployment = "3f2504e0-4f89-41d3-9a0c-0305e82c3301";
        let database = dir.path().join("share.sqlite");
        let month_start = chrono::DateTime::parse_from_rfc3339("2027-01-01T00:00:00Z").must()?.timestamp();
        let store = Store::open(&database, &dir.path().join("blobs"), Arc::new(crate::clock::ManualClock::new(month_start)), Default::default())
            .must()?
            .with_plan_authority(deployment.to_owned(), Default::default())
            .must()?;
        store.provision_free_plan(deployment).must()?;
        let conn = rusqlite::Connection::open(&database).must()?;
        for id in 0..6 {
            conn.execute("INSERT INTO publication_usage (share_id, month_start) VALUES (?1, ?2)", rusqlite::params![id, month_start]).must()?;
        }
        let snapshot = |query: &str| -> Checked<serde_json::Value> { capabilities(&query.parse().must()?).ok().must()?.snapshot(&store).must() };
        let legacy = snapshot("/manage/v1/plan")?;
        assert_eq!(legacy["limit"], 5);
        assert_eq!(legacy["used"], 6);
        assert_eq!(legacy["remaining"], 0);
        assert!(legacy.get("modules").is_none());
        let v1 = snapshot("/manage/v1/plan?capabilities=modules.v1")?;
        assert_eq!(v1["used"], 6);
        let row = &v1["modules"][0];
        assert_eq!(row["state"], "allowance_used");
        assert_eq!(row["used"], row["limit"]);
        assert_eq!(row["remaining"], 0);
        let v2 = snapshot("/manage/v1/plan?capabilities=modules.v1&share_usage=v2")?;
        assert_eq!(v2["used"], 6);
        assert!(v2["limit"].is_null());
        assert_eq!(v2["modules"][0], serde_json::json!({ "module": "share", "state": "free" }));
        assert!(capabilities(&"/manage/v1/plan?share_usage=v2".parse().must()?).is_err());
        assert!(capabilities(&"/manage/v1/plan?capabilities=modules.v1&share_usage=v2&share_usage=v2".parse().must()?).is_err());
        Ok(())
    }
}
