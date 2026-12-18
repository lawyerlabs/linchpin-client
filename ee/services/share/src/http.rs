//! The sender API (spec §6.3) and the public surface (spec §6.4) over axum. Handlers parse
//! strictly, call one store operation and answer with the share-v1 bodies. Routes come from
//! `linchpin_share_workflow::wire::route`.

use crate::ApiError;
use crate::net::{IpNet, RateLimiter, client_ip};
use crate::store::{ClaimOutcome, CreateOutcome, ObjectRead, Store};
use crate::viewer::ViewerFiles;
use axum::Router;
use axum::body::{Body, Bytes, HttpBody};
use axum::extract::rejection::PathRejection;
use axum::extract::{ConnectInfo, Extension, FromRef, FromRequest, FromRequestParts, MatchedPath, Path, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use http_body_util::BodyExt;
use linchpin_share_workflow::keys::{Proof, ShareId};
use linchpin_share_workflow::strict_json;
use linchpin_share_workflow::wire::{
    ClaimRequest, ClaimResponse, CommitRequest, CommitResponse, CreateShareRequest, CreateShareResponse, EnrolRequest, EnrolResponse, ErrorBody,
    ErrorCode, InfoRequest, InfoResponse, RefreshRequest, RefreshResponse, Scheme, ShareState, Timestamp, Token, parse_authorization, route,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::collections::VecDeque;
use std::io::SeekFrom;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

/// Largest JSON request body. The biggest real one is a create request with a 21-object header.
const MAX_JSON: usize = 64 * 1024;
/// A request body that sends nothing for this long is dropped.
const IDLE: Duration = Duration::from_secs(30);

/// The content security policy of every response (spec §6.9).
pub const CSP: &str = "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; connect-src 'self'; style-src 'self'; img-src 'self'; \
                       frame-ancestors 'none'; base-uri 'none'; form-action 'none'";

/// How often the sweeper runs (spec §6.6).
pub const SWEEP_EVERY: Duration = Duration::from_secs(60);

/// The viewer's static files (spec §6.4 `GET /assets/…`, §10.2); the module comes from `--viewer-dir`.
pub const VIEWER_BOOT_JS: &str = "/assets/boot.js";
pub const VIEWER_STYLE_CSS: &str = "/assets/style.css";
pub const VIEWER_MODULE_JS: &str = "/assets/viewer.js";
pub const VIEWER_MODULE_WASM: &str = "/assets/viewer_bg.wasm";

/// Read size when streaming ciphertext.
const READ_CHUNK: usize = 64 * 1024;

/// How the service sees the network: which proxies it trusts for the client address, and the
/// viewer module files, present only when the public surface is installed (spec §10.2).
#[derive(Debug, Clone, Default)]
pub struct Network {
    pub trusted_proxies: Vec<IpNet>,
    pub viewer: Option<Arc<ViewerFiles>>,
}

#[derive(Clone)]
struct AppState {
    store: Store,
    proxies: Arc<[IpNet]>,
    limiter: Arc<RateLimiter>,
    viewer: Option<Arc<ViewerFiles>>,
}

impl FromRef<AppState> for Store {
    fn from_ref(state: &AppState) -> Store {
        state.store.clone()
    }
}

impl FromRef<AppState> for Option<Arc<ViewerFiles>> {
    fn from_ref(state: &AppState) -> Self {
        state.viewer.clone()
    }
}

/// The client address of a public request, as [`client_ip`] found it.
#[derive(Debug, Clone, Copy)]
struct ClientIp(IpAddr);

/// The service with no trusted proxy.
pub fn router(store: Store) -> Router {
    router_with(store, Network::default())
}

pub fn router_with(store: Store, network: Network) -> Router {
    combined_router(app_state(store, network))
}

fn combined_router(state: AppState) -> Router {
    let routes = Router::new()
        .route(route::ENROL, post(enrol))
        .route(route::REFRESH, post(refresh))
        .route(route::SHARES, post(create_share).get(list_shares))
        .route(route::SHARE, delete(delete_share))
        .route(route::PART, put(put_part))
        .route(route::COMMIT, post(commit_share))
        .merge(recipient_routes(&state));
    finish_router(routes, state)
}

/// The recipient surface only, for a separately configured listener.
/// This constructor does not itself bind or isolate a network socket.
pub fn recipient_router_with(store: Store, network: Network) -> Router {
    let state = app_state(store, network);
    finish_router(recipient_routes(&state), state)
}

fn app_state(store: Store, network: Network) -> AppState {
    AppState { store, proxies: network.trusted_proxies.into(), limiter: Arc::new(RateLimiter::new()), viewer: network.viewer }
}

fn recipient_routes(state: &AppState) -> Router<AppState> {
    Router::new()
        .route(route::VIEWER, get(viewer))
        .route(VIEWER_BOOT_JS, get(boot_js))
        .route(VIEWER_STYLE_CSS, get(style_css))
        .route(VIEWER_MODULE_JS, get(viewer_module_js))
        .route(VIEWER_MODULE_WASM, get(viewer_module_wasm))
        .route(route::INFO, post(info))
        .route(route::CLAIM, post(claim))
        .route(route::OBJECT, get(object))
        .route(route::COMPLETE, post(complete))
        .route_layer(middleware::from_fn_with_state(state.clone(), public_guard))
}

fn finish_router(routes: Router<AppState>, state: AppState) -> Router {
    routes
        .fallback(not_found)
        .method_not_allowed_fallback(not_found)
        .layer(middleware::from_fn(fixed_headers))
        .layer(middleware::from_fn(access_log))
        .with_state(state)
}

/// Bind all configured HTTP sockets before any server can accept connections.
pub async fn bind_listeners(
    native: SocketAddr,
    recipient: Option<SocketAddr>,
) -> std::io::Result<(tokio::net::TcpListener, Option<tokio::net::TcpListener>)> {
    let native = tokio::net::TcpListener::bind(native).await?;
    let recipient = match recipient {
        Some(addr) => Some(tokio::net::TcpListener::bind(addr).await?),
        None => None,
    };
    Ok((native, recipient))
}

/// Serves until the process is told to stop. The sweeper runs beside it.
pub async fn serve(store: Store, network: Network, listener: tokio::net::TcpListener) -> std::io::Result<()> {
    serve_with_recipient(store, network, listener, None).await
}

/// Serve both pre-bound sockets with one shared rate limiter and sweep lifecycle.
pub async fn serve_with_recipient(
    store: Store,
    network: Network,
    listener: tokio::net::TcpListener,
    recipient: Option<tokio::net::TcpListener>,
) -> std::io::Result<()> {
    let state = app_state(store.clone(), network);
    let mut native_state = state.clone();
    // In split mode proxy trust belongs only to recipient ingress. The native
    // loopback listener sees its own peer and never trusts forwarded headers.
    if recipient.is_some() {
        native_state.proxies = Vec::new().into();
    }
    let combined = combined_router(native_state).into_make_service_with_connect_info::<SocketAddr>();
    let servers = async move {
        let combined = axum::serve(listener, combined).with_graceful_shutdown(shutdown());
        if let Some(recipient) = recipient {
            let app = finish_router(recipient_routes(&state), state).into_make_service_with_connect_info::<SocketAddr>();
            let public = axum::serve(recipient, app).with_graceful_shutdown(shutdown());
            tokio::select! {
                result = combined => result,
                result = public => result,
            }
        } else {
            combined.await
        }
    };
    tokio::select! {
        result = servers => result,
        _ = sweep_forever(store) => Err(std::io::Error::other("sweeper stopped")),
    }
}

async fn sweep_forever(store: Store) {
    let mut ticks = tokio::time::interval(SWEEP_EVERY);
    loop {
        ticks.tick().await;
        let store = store.clone();
        match tokio::task::spawn_blocking(move || store.sweep()).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => log::error!("sweep failed: {:?}", e.0),
            Err(_) => log::error!("sweep task failed"),
        }
    }
}

pub async fn shutdown() {
    #[cfg(unix)]
    if let Ok(mut term) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
        return;
    }
    let _ = tokio::signal::ctrl_c().await;
}

// ---- middleware -------------------------------------------------------------------------

/// Answers every request with the fixed headers of spec §6.9: no caching, no referrer, no
/// sniffing, no framing and the content security policy. No CORS header is ever sent.
async fn fixed_headers(req: Request, next: Next) -> Response {
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    h.insert("cross-origin-opener-policy", HeaderValue::from_static("same-origin"));
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(CSP));
    res
}

/// Finds the client address of a public request and applies the rate limit. The address goes
/// to the claim and completion handlers, never to a log.
async fn public_guard(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
    let Some(ConnectInfo(peer)) = req.extensions().get::<ConnectInfo<SocketAddr>>().copied() else {
        log::error!("public request without a peer address");
        return ApiError(ErrorCode::ServiceUnavailable).into_response();
    };
    let ip = client_ip(peer.ip(), req.headers(), &state.proxies);
    if !state.limiter.allow(ip, state.store.now(), state.store.limits().public_requests_per_minute) {
        return ApiError(ErrorCode::RateLimited).into_response();
    }
    req.extensions_mut().insert(ClientIp(ip));
    next.run(req).await
}

/// One log line per request: method, route template, status, duration, size. Never the path,
/// the query, a header or a body: those hold share IDs and tokens.
async fn access_log(req: Request, next: Next) -> Response {
    let method = req.method().clone();
    let route = req.extensions().get::<MatchedPath>().map_or_else(|| "(unmatched)".to_owned(), |m| m.as_str().to_owned());
    let start = Instant::now();
    let res = next.run(req).await;
    let size = res.body().size_hint().exact().map_or_else(|| "-".to_owned(), |n| n.to_string());
    log::info!("{method} {route} {} {}ms {size}B", res.status().as_u16(), start.elapsed().as_millis());
    res
}

// ---- extractors -------------------------------------------------------------------------

/// The token of exactly one `Authorization` header of exactly the form `<scheme> <token>`.
fn authorization(headers: &HeaderMap, scheme: Scheme) -> Result<Token, ApiError> {
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    match (values.next(), values.next()) {
        (Some(v), None) => v.to_str().ok().and_then(|s| parse_authorization(scheme, s).ok()).ok_or_else(|| ErrorCode::Unauthorized.into()),
        _ => Err(ErrorCode::Unauthorized.into()),
    }
}

/// `Authorization: Bearer <access token>`.
struct Bearer(Token);

impl<S: Send + Sync> FromRequestParts<S> for Bearer {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, ApiError> {
        authorization(&parts.headers, Scheme::Bearer).map(Bearer)
    }
}

/// `Authorization: Claim <claim token>`.
struct ClaimToken(Token);

impl<S: Send + Sync> FromRequestParts<S> for ClaimToken {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, ApiError> {
        authorization(&parts.headers, Scheme::Claim).map(ClaimToken)
    }
}

/// A JSON body, parsed strictly: right content type, a size limit, no duplicate keys, no unknown fields.
struct StrictJson<T>(T);

impl<S: Send + Sync, T: DeserializeOwned> FromRequest<S> for StrictJson<T> {
    type Rejection = ApiError;

    async fn from_request(req: Request, _: &S) -> Result<Self, ApiError> {
        if !has_media_type(req.headers(), "application/json") {
            return Err(ErrorCode::InvalidRequest.into());
        }
        let mut body = req.into_body();
        let mut bytes = Vec::new();
        while let Some(chunk) = next_chunk(&mut body).await? {
            if bytes.len() + chunk.len() > MAX_JSON {
                return Err(ErrorCode::TooLarge.into());
            }
            bytes.extend_from_slice(&chunk);
        }
        strict_json::from_slice(&bytes).map(StrictJson).map_err(|_| ErrorCode::InvalidRequest.into())
    }
}

pub(crate) fn has_media_type(headers: &HeaderMap, wanted: &str) -> bool {
    let mut values = headers.get_all(header::CONTENT_TYPE).iter();
    match (values.next(), values.next()) {
        (Some(v), None) => v.to_str().ok().and_then(|s| s.split(';').next()).is_some_and(|m| m.trim().eq_ignore_ascii_case(wanted)),
        _ => false,
    }
}

/// The next data chunk of a body. A client that stalls or drops the connection is `invalid_request`.
async fn next_chunk(body: &mut Body) -> Result<Option<axum::body::Bytes>, ApiError> {
    loop {
        let frame = tokio::time::timeout(IDLE, body.frame()).await.map_err(|_| ApiError(ErrorCode::InvalidRequest))?;
        match frame {
            None => return Ok(None),
            Some(Err(_)) => return Err(ErrorCode::InvalidRequest.into()),
            Some(Ok(frame)) => {
                if let Ok(data) = frame.into_data() {
                    return Ok(Some(data));
                }
            }
        }
    }
}

// ---- helpers ----------------------------------------------------------------------------

pub(crate) fn json<T: Serialize>(status: StatusCode, body: &T) -> Result<Response, ApiError> {
    let bytes = serde_json::to_vec(body).map_err(|_| ApiError(ErrorCode::ServiceUnavailable))?;
    Ok((status, [(header::CONTENT_TYPE, "application/json")], bytes).into_response())
}

fn share_id(text: &str) -> Result<ShareId, ApiError> {
    ShareId::parse(text).map_err(|_| ErrorCode::InvalidRequest.into())
}

fn at(secs: i64) -> Result<Timestamp, ApiError> {
    Timestamp::from_unix(secs).ok_or_else(|| ErrorCode::ServiceUnavailable.into())
}

/// Runs blocking store work off the async threads.
async fn blocking<T: Send + 'static>(store: &Store, f: impl FnOnce(&Store) -> Result<T, ApiError> + Send + 'static) -> Result<T, ApiError> {
    let store = store.clone();
    tokio::task::spawn_blocking(move || f(&store)).await.map_err(|_| ApiError(ErrorCode::ServiceUnavailable))?
}

// ---- handlers ---------------------------------------------------------------------------

async fn not_found() -> ApiError {
    ErrorCode::NotFound.into()
}

async fn enrol(State(store): State<Store>, StrictJson(req): StrictJson<EnrolRequest>) -> Result<Response, ApiError> {
    req.validate()?;
    let (device_id, pair) = blocking(&store, move |s| s.enrol(&req.code, &req.device_name)).await?;
    let body = EnrolResponse {
        device_id,
        access_token: pair.access.encode(),
        refresh_token: pair.refresh.encode(),
        access_expires_at: at(pair.access_expires_at)?,
    };
    json(StatusCode::CREATED, &body)
}

async fn refresh(State(store): State<Store>, StrictJson(req): StrictJson<RefreshRequest>) -> Result<Response, ApiError> {
    req.validate()?;
    let token = Token::parse(&req.refresh_token)?;
    let pair = blocking(&store, move |s| s.refresh(&token)).await?;
    let body =
        RefreshResponse { access_token: pair.access.encode(), refresh_token: pair.refresh.encode(), access_expires_at: at(pair.access_expires_at)? };
    json(StatusCode::OK, &body)
}

async fn create_share(
    State(store): State<Store>,
    Bearer(token): Bearer,
    StrictJson(req): StrictJson<CreateShareRequest>,
) -> Result<Response, ApiError> {
    let share_id = req.share_id.clone();
    let outcome = blocking(&store, move |s| s.create_share(&token, &req)).await?;
    match outcome {
        CreateOutcome::Created => json(StatusCode::CREATED, &CreateShareResponse { share_id, state: ShareState::Uploading }),
        CreateOutcome::Existing(state) => json(StatusCode::OK, &CreateShareResponse { share_id, state }),
    }
}

async fn put_part(
    State(store): State<Store>,
    Bearer(token): Bearer,
    path: Result<Path<(String, u32, u32)>, PathRejection>,
    req: Request,
) -> Result<Response, ApiError> {
    let Path((id, object, part)) = path.map_err(|_| ApiError(ErrorCode::InvalidRequest))?;
    let id = share_id(&id)?;
    if !has_media_type(req.headers(), "application/octet-stream") {
        return Err(ErrorCode::InvalidRequest.into());
    }
    let declared = match req.headers().get(header::CONTENT_LENGTH) {
        None => None,
        Some(v) => Some(v.to_str().ok().and_then(|s| s.parse::<u64>().ok()).ok_or(ApiError(ErrorCode::InvalidRequest))?),
    };
    let token = Arc::new(token);

    // Check the request before reading a byte of the body.
    let plan = blocking(&store, {
        let token = Arc::clone(&token);
        move |s| s.plan_part(&token, &id, object, part, declared)
    })
    .await?;

    let temp = blocking(&store, move |s| Ok(s.blobs()?.temp_path(&id)?)).await?;
    let _cleanup = TempFile(temp.clone());
    let total = stream_part(req.into_body(), &temp, plan.span.len).await?;
    blocking(&store, {
        let temp = temp.clone();
        move |s| s.finish_part(&token, &id, object, part, total, &temp)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Streams a part body into `temp`, refusing more than `len` bytes, and syncs it. Returns the
/// byte count; the caller refuses a short body. Shared by the device and staff part routes.
pub(crate) async fn stream_part(body: Body, temp: &std::path::Path, len: u64) -> Result<u64, ApiError> {
    let mut file = tokio::fs::File::create(temp).await.map_err(ApiError::from)?;
    let mut body = body;
    let mut total = 0u64;
    while let Some(chunk) = next_chunk(&mut body).await? {
        total += chunk.len() as u64;
        if total > len {
            return Err(ErrorCode::TooLarge.into());
        }
        file.write_all(&chunk).await.map_err(ApiError::from)?;
    }
    file.sync_all().await.map_err(ApiError::from)?;
    drop(file);
    if total != len {
        return Err(ErrorCode::InvalidRequest.into());
    }
    Ok(total)
}

/// Removes the temporary file when the request ends, whether or not it succeeded. After a
/// successful rename there is nothing to remove.
pub(crate) struct TempFile(pub(crate) PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

async fn commit_share(
    State(store): State<Store>,
    Bearer(token): Bearer,
    path: Result<Path<String>, PathRejection>,
    StrictJson(req): StrictJson<CommitRequest>,
) -> Result<Response, ApiError> {
    let Path(id) = path.map_err(|_| ApiError(ErrorCode::InvalidRequest))?;
    let id = share_id(&id)?;
    req.validate()?;
    let (state, expires_at) = blocking(&store, move |s| s.commit_share(&token, &id, &req.idempotency_key)).await?;
    json(StatusCode::OK, &CommitResponse { share_id: id.encode(), state, expires_at: at(expires_at)? })
}

async fn list_shares(State(store): State<Store>, Bearer(token): Bearer) -> Result<Response, ApiError> {
    let list = blocking(&store, move |s| s.list_shares(&token)).await?;
    json(StatusCode::OK, &list)
}

async fn delete_share(State(store): State<Store>, Bearer(token): Bearer, path: Result<Path<String>, PathRejection>) -> Result<Response, ApiError> {
    let Path(id) = path.map_err(|_| ApiError(ErrorCode::InvalidRequest))?;
    let id = share_id(&id)?;
    blocking(&store, move |s| s.delete_share(&token, &id)).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

// ---- public surface ---------------------------------------------------------------------

/// The viewer page (spec §10.1). It reads nothing from storage and changes nothing, so a link
/// scanner that fetches it does no harm. The body element ids are the contract with the wasm
/// module of step 5b; there is no inline script, style or event handler, because the CSP of
/// spec §6.9 forbids them.
const VIEWER_PAGE: &str = "<!DOCTYPE html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">\n\
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>Secure message</title>\n\
<link rel=\"stylesheet\" href=\"/assets/style.css\">\n\
<script type=\"module\" src=\"/assets/boot.js\"></script></head>\n\
<body><main id=\"viewer\">\n\
<h1>Secure message</h1>\n\
<p id=\"needs-js\">This page needs JavaScript to decrypt the message in your browser.</p>\n\
<div id=\"start\" hidden>\n\
<p id=\"record-notice\">Opening this message records the time and your IP address for the sender.</p>\n\
<button type=\"button\" id=\"open\">Open message</button>\n\
</div>\n\
<div id=\"password-area\" hidden>\n\
<label for=\"password\">Password</label>\n\
<input type=\"password\" id=\"password\" autocomplete=\"off\" autocapitalize=\"off\" spellcheck=\"false\">\n\
<button type=\"button\" id=\"password-submit\">Open</button>\n\
</div>\n\
<p id=\"status\" role=\"status\" aria-live=\"polite\"></p>\n\
<section id=\"message\" hidden aria-labelledby=\"message-heading\">\n\
<h2 id=\"message-heading\">Message</h2>\n\
<div id=\"note\"></div>\n\
<h2 id=\"files-heading\">Files</h2>\n\
<ul id=\"files\" aria-labelledby=\"files-heading\"></ul>\n\
</section>\n\
</main></body></html>\n";

/// The viewer page when the module is not installed: a build without `--viewer-dir` serves this
/// instead of [`VIEWER_PAGE`] (spec §10.2). It also reads nothing from storage and changes
/// nothing, so a link scanner that fetches it does no harm. The viewer itself is not built yet,
/// and the page says so.
const VIEWER_NOT_INSTALLED: &str = "<!DOCTYPE html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">\
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>Secure message</title></head>\
<body><main><h1>Secure message</h1><p>This server cannot open messages yet: the message viewer is not installed. \
Nothing was opened, and the message is unchanged.</p></main></body></html>\n";

/// The only script text in the service. The CSP of spec §6.9 allows no inline script, so the
/// page loads this module file, which initialises the wasm-bindgen module exactly as the
/// Trunk-generated loader would (spec §10.2, G1).
const BOOT_JS: &str = "// Loader for the wasm-bindgen module, equivalent to the one Trunk generates (spec §10.2, G1).\n\
                       import init from \"/assets/viewer.js\";\n\
                       init({ module_or_path: \"/assets/viewer_bg.wasm\" });\n";

/// The stylesheet of the viewer page (spec §10.1): palettes as custom properties, light and
/// dark from `prefers-color-scheme`.
const VIEWER_CSS: &str = "/* Contrast (WCAG 2.1 AA): light - text #1a1a1a 17.4:1 and muted #444444 9.7:1 on \
background #ffffff, control borders #767676 4.6:1; dark - text #e8ecef 14.4:1 and muted #b8bfc7 9.1:1 on \
background #14181d, control borders #8b949e 5.6:1. Text needs 4.5:1, borders 3:1. */\n\
:root {\n\
  --bg: #ffffff;\n\
  --text: #1a1a1a;\n\
  --muted: #444444;\n\
  --border: #767676;\n\
}\n\
@media (prefers-color-scheme: dark) {\n\
  :root {\n\
    --bg: #14181d;\n\
    --text: #e8ecef;\n\
    --muted: #b8bfc7;\n\
    --border: #8b949e;\n\
  }\n\
}\n\
* { box-sizing: border-box; }\n\
body {\n\
  margin: 0;\n\
  padding: 1.5rem;\n\
  background: var(--bg);\n\
  color: var(--text);\n\
  font-family: system-ui, -apple-system, 'Segoe UI', Roboto, Helvetica, Arial, sans-serif;\n\
  font-size: 1.0625rem;\n\
  line-height: 1.5;\n\
}\n\
main { max-width: 40rem; margin: 0 auto; }\n\
#record-notice { color: var(--muted); }\n\
#note { white-space: pre-wrap; overflow-wrap: anywhere; }\n\
#files a { color: var(--text); overflow-wrap: anywhere; }\n\
input { max-width: 100%; }\n\
button, input {\n\
  font: inherit;\n\
  color: inherit;\n\
  background: var(--bg);\n\
  border: 1px solid var(--border);\n\
  border-radius: 0.25rem;\n\
  padding: 0.5rem 0.75rem;\n\
}\n\
button { cursor: pointer; }\n\
:focus-visible { outline: 2px solid var(--text); outline-offset: 2px; }\n\
[hidden] { display: none !important; }\n";

/// The viewer page: the real page when the module is installed, the "not installed" page
/// otherwise (spec §10.2).
async fn viewer(State(files): State<Option<Arc<ViewerFiles>>>) -> Response {
    let page = match files {
        Some(_) => VIEWER_PAGE,
        None => VIEWER_NOT_INSTALLED,
    };
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], page).into_response()
}

async fn boot_js() -> Response {
    ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8")], BOOT_JS).into_response()
}

async fn style_css() -> Response {
    ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], VIEWER_CSS).into_response()
}

/// The wasm-bindgen glue, or 404 when the viewer is not installed.
async fn viewer_module_js(State(files): State<Option<Arc<ViewerFiles>>>) -> Response {
    match files {
        Some(files) => ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8")], files.js.clone()).into_response(),
        None => not_found().await.into_response(),
    }
}

/// The compiled module, or 404 when the viewer is not installed.
async fn viewer_module_wasm(State(files): State<Option<Arc<ViewerFiles>>>) -> Response {
    match files {
        Some(files) => ([(header::CONTENT_TYPE, "application/wasm")], files.wasm.clone()).into_response(),
        None => not_found().await.into_response(),
    }
}

fn path_id(path: Result<Path<String>, PathRejection>) -> Result<ShareId, ApiError> {
    let Path(id) = path.map_err(|_| ApiError(ErrorCode::InvalidRequest))?;
    share_id(&id)
}

async fn info(
    State(store): State<Store>,
    path: Result<Path<String>, PathRejection>,
    StrictJson(req): StrictJson<InfoRequest>,
) -> Result<Response, ApiError> {
    let id = path_id(path)?;
    req.validate()?;
    let link = Proof::parse(&req.link_proof)?;
    let info = blocking(&store, move |s| s.share_info(&id, &link)).await?;
    let body = InfoResponse { header: info.header, expires_at: at(info.expires_at)?, read_once: info.read_once, has_password: info.has_password };
    json(StatusCode::OK, &body)
}

async fn claim(
    State(store): State<Store>,
    Extension(ClientIp(ip)): Extension<ClientIp>,
    path: Result<Path<String>, PathRejection>,
    StrictJson(req): StrictJson<ClaimRequest>,
) -> Result<Response, ApiError> {
    let id = path_id(path)?;
    req.validate()?;
    let (link, open) = (Proof::parse(&req.link_proof)?, Proof::parse(&req.open_proof)?);
    let outcome = blocking(&store, move |s| s.claim(&id, &link, &open, &ip.to_string())).await?;
    match outcome {
        ClaimOutcome::Claimed { token, expires_at } => {
            json(StatusCode::OK, &ClaimResponse { claim_token: token.encode(), claim_expires_at: at(expires_at)? })
        }
        ClaimOutcome::WrongProof { attempts_remaining } => {
            json(StatusCode::FORBIDDEN, &ErrorBody { error: ErrorCode::WrongProof, attempts_remaining: Some(attempts_remaining) })
        }
    }
}

async fn complete(
    State(store): State<Store>,
    Extension(ClientIp(ip)): Extension<ClientIp>,
    ClaimToken(token): ClaimToken,
    path: Result<Path<String>, PathRejection>,
) -> Result<Response, ApiError> {
    let id = path_id(path)?;
    blocking(&store, move |s| s.complete(&token, &id, &ip.to_string())).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// What a `Range` header asks for, against an object of a known size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByteRange {
    /// No usable range: send the whole object.
    Full,
    /// Bytes `start..=end`.
    Part { start: u64, end: u64 },
    /// A well-formed range that lies outside the object.
    Unsatisfiable,
}

/// Reads one `bytes=` range. Several ranges, several headers and malformed values are ignored,
/// as RFC 9110 allows: the whole object is sent.
pub fn byte_range(headers: &HeaderMap, size: u64) -> ByteRange {
    let mut values = headers.get_all(header::RANGE).iter();
    let (Some(value), None) = (values.next(), values.next()) else { return ByteRange::Full };
    let Some(spec) = value.to_str().ok().and_then(|v| v.strip_prefix("bytes=")) else { return ByteRange::Full };
    let Some((first, last)) = spec.trim().split_once('-') else { return ByteRange::Full };
    let number = |t: &str| if !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()) { t.parse::<u64>().ok() } else { None };
    match (first, last) {
        ("", suffix) => match number(suffix) {
            Some(0) => ByteRange::Unsatisfiable,
            Some(_) if size == 0 => ByteRange::Unsatisfiable,
            Some(n) => ByteRange::Part { start: size.saturating_sub(n), end: size - 1 },
            None => ByteRange::Full,
        },
        (start, "") => match number(start) {
            Some(s) if s >= size => ByteRange::Unsatisfiable,
            Some(s) => ByteRange::Part { start: s, end: size - 1 },
            None => ByteRange::Full,
        },
        (start, end) => match (number(start), number(end)) {
            (Some(s), Some(e)) if s > e => ByteRange::Full,
            (Some(s), Some(_)) if s >= size => ByteRange::Unsatisfiable,
            (Some(s), Some(e)) => ByteRange::Part { start: s, end: e.min(size - 1) },
            _ => ByteRange::Full,
        },
    }
}

async fn object(
    State(store): State<Store>,
    ClaimToken(token): ClaimToken,
    path: Result<Path<(String, u32)>, PathRejection>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let Path((id, index)) = path.map_err(|_| ApiError(ErrorCode::InvalidRequest))?;
    let id = share_id(&id)?;
    let read = blocking(&store, move |s| s.read_object(&token, &id, index)).await?;
    let size = read.size;
    let (status, start, end) = match byte_range(&headers, size) {
        ByteRange::Full => (StatusCode::OK, 0, size.saturating_sub(1)),
        ByteRange::Part { start, end } => (StatusCode::PARTIAL_CONTENT, start, end),
        ByteRange::Unsatisfiable => {
            let mut res = ApiError(ErrorCode::InvalidRequest).into_response();
            *res.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
            res.headers_mut().insert(header::CONTENT_RANGE, header_value(&format!("bytes */{size}"))?);
            return Ok(res);
        }
    };
    let len = if size == 0 { 0 } else { end - start + 1 };
    let body = open_span(read, start, len).await?;
    let mut res = Response::new(body);
    *res.status_mut() = status;
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/octet-stream"));
    h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    h.insert(header::CONTENT_LENGTH, header_value(&len.to_string())?);
    if status == StatusCode::PARTIAL_CONTENT {
        h.insert(header::CONTENT_RANGE, header_value(&format!("bytes {start}-{end}/{size}"))?);
    }
    Ok(res)
}

fn header_value(text: &str) -> Result<HeaderValue, ApiError> {
    HeaderValue::from_str(text).map_err(|_| ApiError(ErrorCode::ServiceUnavailable))
}

/// Opens every part file the span `start..start + len` touches before the reply starts, so a
/// purged share is `not_available` and not a cut-off stream. On Unix an open file stays readable
/// even if the sweeper or `complete` removes it while it streams.
async fn open_span(read: ObjectRead, start: u64, len: u64) -> Result<Body, ApiError> {
    let mut files = VecDeque::new();
    let (mut offset, end) = (0u64, start + len);
    for (path, part_len) in read.parts {
        let (part_start, part_end) = (offset, offset + part_len);
        offset = part_end;
        if part_end <= start || part_start >= end || len == 0 {
            continue;
        }
        let from = start.max(part_start) - part_start;
        let take = end.min(part_end) - part_start - from;
        let mut file = match tokio::fs::File::open(&path).await {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(ErrorCode::NotAvailable.into()),
            Err(e) => return Err(e.into()),
        };
        file.seek(SeekFrom::Start(from)).await.map_err(ApiError::from)?;
        files.push_back((file, take));
    }
    let stream = futures_util::stream::try_unfold(files, |mut files| async move {
        while let Some((file, remaining)) = files.front_mut() {
            if *remaining == 0 {
                files.pop_front();
                continue;
            }
            let mut buf = vec![0u8; READ_CHUNK.min(usize::try_from(*remaining).unwrap_or(READ_CHUNK))];
            let n = file.read(&mut buf).await?;
            if n == 0 {
                return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof));
            }
            buf.truncate(n);
            *remaining -= n as u64;
            return Ok(Some((Bytes::from(buf), files)));
        }
        Ok(None)
    });
    Ok(Body::from_stream(stream))
}
