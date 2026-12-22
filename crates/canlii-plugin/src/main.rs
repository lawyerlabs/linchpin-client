use axum::{
    Json, Router,
    body::to_bytes,
    extract::{Request, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use linchpin_canlii_plugin::{Admission, AdmissionGate, CanliiService, DEFAULT_BASE_URL, MAX_MESSAGE_BYTES, read_secret_file, wire_error};
use std::{env, net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};
use subtle::ConstantTimeEq as _;

struct HostAuthorized;

impl AdmissionGate for HostAuthorized {
    fn check(&self, _agent: &str, _staff: &str) -> Admission {
        Admission::Allowed
    }
}

struct Backend {
    service: CanliiService<HostAuthorized>,
    token: String,
}

fn response((status, body): (u16, serde_json::Value)) -> Response {
    (StatusCode::from_u16(status).unwrap_or(StatusCode::SERVICE_UNAVAILABLE), Json(body)).into_response()
}

fn authorized(headers: &HeaderMap, expected: &str) -> bool {
    let mut auth = headers.get_all(header::AUTHORIZATION).iter();
    let token = auth.next().and_then(|value| value.to_str().ok()).and_then(|value| value.strip_prefix("Bearer "));
    auth.next().is_none() && token.is_some_and(|token| bool::from(token.as_bytes().ct_eq(expected.as_bytes())))
}

async fn health(State(backend): State<Arc<Backend>>, headers: HeaderMap) -> StatusCode {
    if authorized(&headers, &backend.token) { StatusCode::NO_CONTENT } else { StatusCode::UNAUTHORIZED }
}

async fn dispatch(State(backend): State<Arc<Backend>>, request: Request) -> Response {
    let headers = request.headers();
    if !authorized(headers, &backend.token) {
        return response(wire_error(401, "not_authorized"));
    }
    if headers.get(header::CONTENT_TYPE).and_then(|value| value.to_str().ok()) != Some("application/json") {
        return response(wire_error(400, "invalid_input"));
    }

    let Ok(body) = to_bytes(request.into_body(), MAX_MESSAGE_BYTES).await else {
        return response(wire_error(400, "invalid_input"));
    };
    // The host enforces staff/agent admission before it uses this dedicated credential.
    match tokio::task::spawn_blocking(move || backend.service.handle(&body, "", "")).await {
        Ok(result) => response(result),
        Err(_) => response(wire_error(503, "unavailable")),
    }
}

#[tokio::main]
async fn main() -> Result<(), &'static str> {
    let address: SocketAddr = env::var("CANLII_LISTEN").unwrap_or_else(|_| "127.0.0.1:8443".into()).parse().map_err(|_| "invalid listen address")?;
    let token_path = PathBuf::from(env::var_os("CANLII_BACKEND_TOKEN_FILE").ok_or("missing backend credential file setting")?);
    let key_path = PathBuf::from(env::var_os("CANLII_API_KEY_FILE").ok_or("missing CanLII key file setting")?);
    if !key_path.is_absolute() || key_path == token_path {
        return Err("invalid CanLII key file setting");
    }
    let token = read_secret_file(&token_path).filter(|token| token.len() >= 32).ok_or("invalid backend credential file")?;
    let service = CanliiService::with_secret_file(HostAuthorized, DEFAULT_BASE_URL.into(), key_path, Duration::from_secs(10));
    let app = Router::new().route("/healthz", get(health)).route("/v2/action", post(dispatch)).with_state(Arc::new(Backend { service, token }));
    let listener = tokio::net::TcpListener::bind(address).await.map_err(|_| "could not bind backend")?;
    axum::serve(listener, app).await.map_err(|_| "backend stopped")
}
