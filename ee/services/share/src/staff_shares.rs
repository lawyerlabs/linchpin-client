//! Staff share routes on the private staff listener (linchpin/contracts/firm-apps/staff-operations.md
//! §`linchpin:share:staff`). A delegated Auth token acts as the firm user's linked sender. Each
//! request runs admission, then the `effect` check before a write, then the `disclosure` check
//! before a result. The public router has no staff routes. Mount on this listener only.
use crate::ApiError;
use crate::admission::{AdmissionClient, AdmissionConfig, Identity, STAFF_AUDIENCE};
use crate::http::{TempFile, has_media_type, json, stream_part};
use crate::sender_management::{Failure, INVALID, UNAVAILABLE, check, disclose, early_error, gated, response, subject};
use crate::store::{CreateOutcome, Staff, Store, prepare_create};
use axum::Router;
use axum::body::Body;
use axum::extract::{Path as Id, Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::{delete, post, put};
use linchpin_share_workflow::keys::ShareId;
use linchpin_share_workflow::wire::{CommitRequest, CommitResponse, CreateShareRequest, CreateShareResponse, ErrorCode, ShareState, Timestamp};
use serde_json::{Value, json as j};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;
use zeroize::Zeroizing;

/// A JSON body limit for the staff routes. The create body carries a manifest, so it may be the
/// full public limit; the commit body is small.
const MAX_CREATE_JSON: usize = 64 * 1024;
const MAX_SMALL_JSON: usize = 4096;

const OP_PUBLISH: &str = "share.own.publish";
const OP_LIST: &str = "share.own.list";
const OP_DELETE: &str = "share.own.delete";

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct StaffConfig {
    listen: SocketAddr,
    auth_origin: String,
    auth_installation_id: String,
    product_installation_id: String,
    binding_firm_id: String,
    staff_service_credential_file: PathBuf,
}

/// Prepare the private staff listener. Fails closed on a binding that does not match the database.
pub async fn listener(store: Store, path: &Path) -> Result<(tokio::net::TcpListener, Router), &'static str> {
    let data = std::fs::read(path).map_err(|_| "cannot read staff share configuration")?;
    let config: StaffConfig = serde_json::from_slice(&data).map_err(|_| "invalid staff share configuration")?;
    if !config.listen.ip().is_loopback() {
        return Err("staff shares must listen on a literal loopback address");
    }
    let admission = AdmissionConfig::with_audience(
        STAFF_AUDIENCE,
        config.auth_installation_id,
        &config.auth_origin,
        None,
        config.staff_service_credential_file,
        config.product_installation_id,
        config.binding_firm_id,
    )
    .map_err(|_| "invalid staff share binding")?;
    let bound = store
        .installation_matches(admission.product_installation_id(), admission.auth_installation_id(), admission.binding_firm_id())
        .map_err(|_| "cannot read the Share installation binding")?;
    if !bound {
        return Err("the Share installation binding does not match staff share configuration");
    }
    let client = AdmissionClient::new(&admission).map_err(|_| "cannot build staff share admission")?;
    let socket = tokio::net::TcpListener::bind(config.listen).await.map_err(|_| "cannot bind private staff share listener")?;
    Ok((socket, routes(store, client)))
}

#[derive(Clone)]
struct StaffState {
    store: Store,
    auth: Arc<AdmissionClient>,
}

pub fn routes(store: Store, auth: AdmissionClient) -> Router {
    Router::new()
        .route("/staff/v1/shares", post(create).get(list))
        .route("/staff/v1/shares/{id}", delete(remove))
        .route("/staff/v1/shares/{id}/objects/{object}/parts/{part}", put(part))
        .route("/staff/v1/shares/{id}/commit", post(commit))
        .layer(middleware::from_fn(no_store))
        .with_state(StaffState { store, auth: Arc::new(auth) })
}

async fn no_store(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    response.headers_mut().insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
    response
}

fn share_target(id: &str) -> Value {
    j!({ "type": "share", "id": id })
}

fn installation_target(auth: &AdmissionClient) -> Value {
    j!({ "type": "share_installation", "id": auth.product_installation_id() })
}

/// Parses the share ID from the path, or the request is `invalid_request` before any check.
fn share_id(text: &str) -> Result<ShareId, Failure> {
    ShareId::parse(text).map_err(|_| INVALID)
}

/// A store error, as the device API reports it: the wire code and its status.
fn store_fail(error: ApiError) -> Failure {
    let code = error.0;
    Failure(StatusCode::from_u16(code.status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE), code_name(code))
}

/// The wire name of an error code, as `ErrorCode` serialises it.
fn code_name(code: ErrorCode) -> &'static str {
    match code {
        ErrorCode::InvalidRequest => "invalid_request",
        ErrorCode::Unauthorized => "unauthorized",
        ErrorCode::DeviceRevoked => "device_revoked",
        ErrorCode::Forbidden => "forbidden",
        ErrorCode::WrongProof => "wrong_proof",
        ErrorCode::NotFound => "not_found",
        ErrorCode::NotAvailable => "not_available",
        ErrorCode::Conflict => "conflict",
        ErrorCode::TooLarge => "too_large",
        ErrorCode::TooManyUploads => "too_many_uploads",
        ErrorCode::AllowanceExceeded => "allowance_exceeded",
        ErrorCode::RateLimited => "rate_limited",
        ErrorCode::ServiceUnavailable => "service_unavailable",
    }
}

/// The staff write path for one mutation: `admission`, then `effect` with the same identity.
/// Returns the identity, the admission identity, and the send instant of the `effect` check.
async fn admit_and_effect(
    auth: &Arc<AdmissionClient>,
    operation: &'static str,
    target: &Value,
    token: &Zeroizing<String>,
) -> Result<(Identity, Identity, Instant), Failure> {
    let (first, _) = check(auth, operation, "admission", target, token).await?;
    let (effect, sent) = check(auth, operation, "effect", target, token).await?;
    if effect != first {
        return Err(UNAVAILABLE);
    }
    Ok((first, effect, sent))
}

/// Checks the staff sender's identity matches the admission. Sends the write only inside the gate.
fn staff_for<'a>(auth: &'a AdmissionClient, who: &'a Identity) -> Staff<'a> {
    Staff { auth_installation: auth.auth_installation_id(), identity: who }
}

async fn create(State(staff): State<StaffState>, request: Request) -> Response {
    let result = async move {
        let token = subject(request.headers())?;
        let body = read_json_limited::<CreateShareRequest>(request, MAX_CREATE_JSON).await?;
        let target = share_target(&body.share_id);
        let (first, effect, sent) = admit_and_effect(&staff.auth, OP_PUBLISH, &target, &token).await?;
        // Validate the body before the gate, so a bad body costs no write.
        let prepared = prepare_create(&staff.store, &body).map_err(store_fail)?;
        let store = staff.store.clone();
        let auth = staff.auth.clone();
        let share_id = body.share_id.clone();
        let written = tokio::task::spawn_blocking(move || {
            let who = staff_for(&auth, &effect);
            store.staff_create_gated(sent, &who, &body, &prepared).map_err(|g| gated(g, store_fail))
        })
        .await
        .map_err(|_| UNAVAILABLE)?;
        let body = match written? {
            CreateOutcome::Created => json(StatusCode::CREATED, &CreateShareResponse { share_id, state: ShareState::Uploading }),
            CreateOutcome::Existing(state) => json(StatusCode::OK, &CreateShareResponse { share_id, state }),
        }
        .map_err(store_fail)?;
        disclose(&staff.auth, OP_PUBLISH, &target, &token, &first, body).await
    }
    .await;
    response(result)
}

async fn list(State(staff): State<StaffState>, request: Request) -> Response {
    let result = async move {
        let token = subject(request.headers())?;
        let target = installation_target(&staff.auth);
        let (first, _) = check(&staff.auth, OP_LIST, "admission", &target, &token).await?;
        let identity = first.clone();
        let store = staff.store.clone();
        let auth = staff.auth.clone();
        let list = tokio::task::spawn_blocking(move || store.staff_list(&staff_for(&auth, &identity)))
            .await
            .map_err(|_| UNAVAILABLE)?
            .map_err(store_fail)?;
        let body = json(StatusCode::OK, &list).map_err(store_fail)?;
        disclose(&staff.auth, OP_LIST, &target, &token, &first, body).await
    }
    .await;
    response(result)
}

async fn remove(State(staff): State<StaffState>, Id(id): Id<String>, request: Request) -> Response {
    let result = async move {
        let token = subject(request.headers())?;
        let share = share_id(&id)?;
        let target = share_target(&id);
        let (first, effect, sent) = admit_and_effect(&staff.auth, OP_DELETE, &target, &token).await?;
        let store = staff.store.clone();
        let auth = staff.auth.clone();
        let written = tokio::task::spawn_blocking(move || {
            let who = staff_for(&auth, &effect);
            store.staff_delete_gated(sent, &who, &share).map_err(|g| gated(g, store_fail))
        })
        .await
        .map_err(|_| UNAVAILABLE)?;
        match written {
            Ok(()) => {}
            Err(Failure(_, "not_available")) => {
                return Err(early_error(&staff.auth, OP_DELETE, &first, &token, "not_available").await);
            }
            Err(failure) => return Err(failure),
        }
        let body = Response::builder().status(StatusCode::NO_CONTENT).body(Body::empty()).map_err(|_| UNAVAILABLE)?;
        disclose(&staff.auth, OP_DELETE, &target, &token, &first, body).await
    }
    .await;
    response(result)
}

async fn commit(State(staff): State<StaffState>, Id(id): Id<String>, request: Request) -> Response {
    let result = async move {
        let token = subject(request.headers())?;
        let share = share_id(&id)?;
        let share_id_text = share.encode();
        let body = read_json_limited::<CommitRequest>(request, MAX_SMALL_JSON).await?;
        body.validate().map_err(|e| store_fail(e.into()))?;
        let target = share_target(&id);
        let (first, effect, sent) = admit_and_effect(&staff.auth, OP_PUBLISH, &target, &token).await?;
        let store = staff.store.clone();
        let auth = staff.auth.clone();
        let key = body.idempotency_key;
        let written = tokio::task::spawn_blocking(move || {
            let who = staff_for(&auth, &effect);
            store.staff_commit_gated(sent, &who, &share, &key).map_err(|g| gated(g, store_fail))
        })
        .await
        .map_err(|_| UNAVAILABLE)?;
        let (state, expires_at) = written?;
        let expires_at = Timestamp::from_unix(expires_at).ok_or(UNAVAILABLE)?;
        let response = CommitResponse { share_id: share_id_text, state, expires_at };
        let body = json(StatusCode::OK, &response).map_err(store_fail)?;
        disclose(&staff.auth, OP_PUBLISH, &target, &token, &first, body).await
    }
    .await;
    response(result)
}

async fn part(State(staff): State<StaffState>, Id((id, object, part)): Id<(String, u32, u32)>, request: Request) -> Response {
    let result = async move {
        let token = subject(request.headers())?;
        let share = share_id(&id)?;
        if !has_media_type(request.headers(), "application/octet-stream") {
            return Err(INVALID);
        }
        let target = share_target(&id);
        let (first, _) = check(&staff.auth, OP_PUBLISH, "admission", &target, &token).await?;
        let declared = match request.headers().get(header::CONTENT_LENGTH) {
            None => None,
            Some(v) => Some(v.to_str().ok().and_then(|s| s.parse::<u64>().ok()).ok_or(INVALID)?),
        };
        // Plan before the body is read, so a bad request costs no disk.
        let identity = first.clone();
        let store = staff.store.clone();
        let auth = staff.auth.clone();
        let plan_share = share;
        let plan = tokio::task::spawn_blocking(move || store.staff_plan_part(&staff_for(&auth, &identity), &plan_share, object, part, declared))
            .await
            .map_err(|_| UNAVAILABLE)?
            .map_err(store_fail)?;
        let temp = {
            let store = staff.store.clone();
            let id = ShareId::parse(&id).map_err(|_| INVALID)?;
            tokio::task::spawn_blocking(move || store.blobs().and_then(|b| b.temp_path(&id).map_err(ApiError::from)))
                .await
                .map_err(|_| UNAVAILABLE)?
                .map_err(store_fail)?
        };
        let _cleanup = TempFile(temp.clone());
        let total = stream_part(request.into_body(), &temp, plan.span.len).await.map_err(store_fail)?;
        // Effect and gated write: the part is stored only after its own effect check.
        let (effect, sent) = check(&staff.auth, OP_PUBLISH, "effect", &target, &token).await?;
        if effect != first {
            return Err(UNAVAILABLE);
        }
        let store = staff.store.clone();
        let auth = staff.auth.clone();
        let share = ShareId::parse(&id).map_err(|_| INVALID)?;
        let temp_for_write = temp.clone();
        let written = tokio::task::spawn_blocking(move || {
            let who = staff_for(&auth, &effect);
            store.staff_finish_part_gated(sent, &who, &share, (object, part, total), &temp_for_write).map_err(|g| gated(g, store_fail))
        })
        .await
        .map_err(|_| UNAVAILABLE)?;
        written?;
        let body = Response::builder().status(StatusCode::NO_CONTENT).body(Body::empty()).map_err(|_| UNAVAILABLE)?;
        disclose(&staff.auth, OP_PUBLISH, &target, &token, &first, body).await
    }
    .await;
    response(result)
}

/// A JSON body with its own size limit. A body over the limit is `too_large`.
async fn read_json_limited<T: serde::de::DeserializeOwned>(request: Request, limit: usize) -> Result<T, Failure> {
    if !has_media_type(request.headers(), "application/json") {
        return Err(store_fail(ErrorCode::InvalidRequest.into()));
    }
    let bytes = axum::body::to_bytes(request.into_body(), limit).await.map_err(|_| store_fail(ErrorCode::TooLarge.into()))?;
    linchpin_share_workflow::strict_json::from_slice(&bytes).map_err(|_| INVALID)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::admission::{Decision, Identity};
    use crate::clock::ManualClock;
    use crate::config::Limits;
    use crate::error::{Checked, Must};
    use axum::body::to_bytes;
    use tower::ServiceExt;

    const AUTH_INSTALLATION: &str = "lpa_00000000000000000000000000000001";
    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn identity(user: &str, device: &str) -> Identity {
        Identity { firm_id: "firm-test".to_owned(), user_id: user.to_owned(), device_id: device.to_owned() }
    }

    fn store() -> Checked<(tempfile::TempDir, Store)> {
        let dir = tempfile::tempdir().must()?;
        let deployment = "3f2504e0-4f89-41d3-9a0c-0305e82c3301";
        let store = Store::open_in_memory(dir.path(), Arc::new(ManualClock::new(1_800_000_000)), Limits::default())
            .must()?
            .with_plan_authority(deployment.to_owned(), Default::default())
            .must()?;
        store.provision_free_plan(deployment).must()?;
        Ok((dir, store))
    }

    async fn send(app: Router, method: &str, uri: &str) -> Checked<(StatusCode, Vec<u8>)> {
        let request =
            Request::builder().method(method).uri(uri).header(header::AUTHORIZATION, format!("Bearer {TOKEN}")).body(Body::empty()).must()?;
        let res = app.oneshot(request).await.must()?;
        let status = res.status();
        Ok((status, to_bytes(res.into_body(), 1 << 20).await.must()?.to_vec()))
    }

    fn app(store: Store, decisions: Vec<Decision>) -> (Router, Arc<std::sync::Mutex<crate::admission::Scripted>>) {
        let (client, calls) = AdmissionClient::scripted(decisions);
        (routes(store, client), calls)
    }

    #[tokio::test]
    async fn list_allows_a_fresh_auth_device_without_creating_a_device() -> Checked<()> {
        let (_dir, store) = store()?;
        store.add_linked_sender(AUTH_INSTALLATION, "usr_one", "One").must()?;
        let before = store.device_rows().must()?;
        let who = identity("usr_one", "dvc_fresh");
        let (app, _) = app(store.clone(), vec![Decision::Allow(who.clone()), Decision::Allow(who)]);
        let (status, _) = send(app, "GET", "/staff/v1/shares").await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(store.device_rows().must()?, before, "a read must not create a device");
        Ok(())
    }

    #[tokio::test]
    async fn list_is_denied_when_identity_changes_at_disclosure() -> Checked<()> {
        let (_dir, store) = store()?;
        store.add_linked_sender(AUTH_INSTALLATION, "usr_one", "One").must()?;
        let first = identity("usr_one", "dvc_one");
        let other = identity("usr_two", "dvc_two");
        let (app, _) = app(store, vec![Decision::Allow(first), Decision::Allow(other)]);
        let (status, body) = send(app, "GET", "/staff/v1/shares").await?;
        assert_ne!(status, StatusCode::OK);
        assert!(!String::from_utf8_lossy(&body).contains("shares"), "no share data after an identity change");
        Ok(())
    }

    #[tokio::test]
    async fn list_is_denied_for_an_unlinked_user() -> Checked<()> {
        let (_dir, store) = store()?;
        let who = identity("usr_nobody", "dvc_one");
        let (app, _) = app(store, vec![Decision::Allow(who.clone()), Decision::Allow(who)]);
        let (status, _) = send(app, "GET", "/staff/v1/shares").await?;
        assert_eq!(status, StatusCode::NOT_FOUND);
        Ok(())
    }

    #[tokio::test]
    async fn remove_of_an_unknown_share_is_refused_without_a_write() -> Checked<()> {
        let (_dir, store) = store()?;
        store.add_linked_sender(AUTH_INSTALLATION, "usr_one", "One").must()?;
        let who = identity("usr_one", "dvc_one");
        let (app, calls) =
            app(store, vec![Decision::Allow(who.clone()), Decision::Allow(who.clone()), Decision::Allow(who.clone()), Decision::Allow(who)]);
        let (status, _) = send(app, "DELETE", "/staff/v1/shares/AAAAAAAAAAAAAAAAAAAAAA").await?;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let phases: Vec<String> = calls.lock().must()?.calls.iter().map(|c| c.1.clone()).collect();
        assert!(phases.contains(&"effect".to_owned()), "the gate ran before the write");
        Ok(())
    }

    #[tokio::test]
    async fn disclosure_is_denied_when_auth_denies_it() -> Checked<()> {
        let (_dir, store) = store()?;
        store.add_linked_sender(AUTH_INSTALLATION, "usr_one", "One").must()?;
        let who = identity("usr_one", "dvc_one");
        let (app, _) = app(store, vec![Decision::Allow(who), Decision::Deny("forbidden")]);
        let (status, body) = send(app, "GET", "/staff/v1/shares").await?;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(!String::from_utf8_lossy(&body).contains("shares"));
        Ok(())
    }

    /// A valid share request, as a client prepares it.
    struct Upload {
        create: CreateShareRequest,
        key: String,
        parts: Vec<Vec<Vec<u8>>>,
    }

    fn upload() -> Checked<Upload> {
        use linchpin_share_workflow::workflow::{Options, SourceFile, Workflow};
        let mut wf = Workflow::new();
        wf.set_options(Options { password: None, read_once: true, ..Options::default() }).must()?;
        wf.add_file(SourceFile { name: "f.bin".into(), media_type: "application/octet-stream".into(), bytes: vec![7; 10] }).must()?;
        wf.review(100 << 20).must()?;
        let plan = wf.prepare_upload(&mut linchpin_share_workflow::os_random).must()?;
        Ok(Upload {
            create: plan.create_request(),
            key: plan.idempotency_key_text(),
            parts: (0..plan.object_count()).map(|o| plan.parts(o).map(<[u8]>::to_vec).collect()).collect(),
        })
    }

    /// One request through a fresh router whose Auth answers `decisions` in order.
    async fn call(store: &Store, decisions: Vec<Decision>, method: &str, uri: &str, body: Option<(&str, Vec<u8>)>) -> Checked<(StatusCode, Vec<u8>)> {
        let (client, _) = AdmissionClient::scripted(decisions);
        let mut request = Request::builder().method(method).uri(uri).header(header::AUTHORIZATION, format!("Bearer {TOKEN}"));
        let body = match body {
            Some((media, bytes)) => {
                request = request.header(header::CONTENT_TYPE, media).header(header::CONTENT_LENGTH, bytes.len());
                Body::from(bytes)
            }
            None => Body::empty(),
        };
        send_to(store, client, request.body(body).must()?).await
    }

    async fn send_to(store: &Store, client: AdmissionClient, request: Request) -> Checked<(StatusCode, Vec<u8>)> {
        let res = routes(store.clone(), client).oneshot(request).await.must()?;
        let status = res.status();
        Ok((status, to_bytes(res.into_body(), 1 << 20).await.must()?.to_vec()))
    }

    /// Temporary part files left anywhere under `dir`.
    fn temp_files(dir: &std::path::Path) -> usize {
        std::fs::read_dir(dir)
            .map(|entries| {
                entries
                    .flatten()
                    .map(|e| {
                        let path = e.path();
                        if path.is_dir() { temp_files(&path) } else { usize::from(e.file_name().to_string_lossy().starts_with(".tmp-")) }
                    })
                    .sum()
            })
            .unwrap_or(0)
    }

    fn allow(who: &Identity) -> Vec<Decision> {
        vec![Decision::Allow(who.clone()); 3]
    }

    fn create_body(u: &Upload) -> Checked<Option<(&'static str, Vec<u8>)>> {
        Ok(Some(("application/json", serde_json::to_vec(&u.create).must()?)))
    }

    #[tokio::test]
    async fn an_allowed_staff_member_publishes_lists_and_deletes_a_share() -> Checked<()> {
        let (_dir, store) = store()?;
        store.add_linked_sender(AUTH_INSTALLATION, "usr_one", "One").must()?;
        let who = identity("usr_one", "dvc_one");
        let u = upload()?;
        let id = &u.create.share_id;
        let (status, _) = call(&store, allow(&who), "POST", "/staff/v1/shares", create_body(&u)?).await?;
        assert_eq!(status, StatusCode::CREATED);
        let (status, _) = call(&store, allow(&who), "POST", "/staff/v1/shares", create_body(&u)?).await?;
        assert_eq!(status, StatusCode::OK, "a replayed create is not a new share");
        for (o, parts) in u.parts.iter().enumerate() {
            for (p, bytes) in parts.iter().enumerate() {
                let uri = format!("/staff/v1/shares/{id}/objects/{o}/parts/{p}");
                let (status, _) = call(&store, allow(&who), "PUT", &uri, Some(("application/octet-stream", bytes.clone()))).await?;
                assert_eq!(status, StatusCode::NO_CONTENT, "part {o}/{p}");
            }
        }
        let commit = serde_json::to_vec(&serde_json::json!({ "idempotency_key": u.key })).must()?;
        let (status, body) = call(&store, allow(&who), "POST", &format!("/staff/v1/shares/{id}/commit"), Some(("application/json", commit))).await?;
        assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
        let reply: CommitResponse = serde_json::from_slice(&body).must()?;
        assert_eq!(&reply.share_id, id);
        let (status, body) = call(&store, allow(&who), "GET", "/staff/v1/shares", None).await?;
        assert_eq!(status, StatusCode::OK);
        let list: linchpin_share_workflow::wire::ShareList = serde_json::from_slice(&body).must()?;
        assert!(list.shares.iter().any(|s| &s.share_id == id));
        let (status, _) = call(&store, allow(&who), "DELETE", &format!("/staff/v1/shares/{id}"), None).await?;
        assert_eq!(status, StatusCode::NO_CONTENT);
        Ok(())
    }

    #[tokio::test]
    async fn another_sender_cannot_touch_a_share() -> Checked<()> {
        let (_dir, store) = store()?;
        store.add_linked_sender(AUTH_INSTALLATION, "usr_one", "One").must()?;
        store.add_linked_sender(AUTH_INSTALLATION, "usr_two", "Two").must()?;
        let owner = identity("usr_one", "dvc_one");
        let intruder = identity("usr_two", "dvc_two");
        let u = upload()?;
        let id = &u.create.share_id;
        assert_eq!(call(&store, allow(&owner), "POST", "/staff/v1/shares", create_body(&u)?).await?.0, StatusCode::CREATED);
        let uri = format!("/staff/v1/shares/{id}/objects/0/parts/0");
        let (status, _) = call(&store, allow(&intruder), "PUT", &uri, Some(("application/octet-stream", u.parts[0][0].clone()))).await?;
        assert_ne!(status, StatusCode::NO_CONTENT);
        let (status, _) = call(&store, allow(&intruder), "DELETE", &format!("/staff/v1/shares/{id}"), None).await?;
        assert_ne!(status, StatusCode::NO_CONTENT);
        let (status, body) = call(&store, allow(&intruder), "GET", "/staff/v1/shares", None).await?;
        assert_eq!(status, StatusCode::OK);
        let list: linchpin_share_workflow::wire::ShareList = serde_json::from_slice(&body).must()?;
        assert!(list.shares.iter().all(|s| &s.share_id != id), "another sender's list must not show the share");
        assert_eq!(store.share_rows().must()?, 1, "the owner's share is intact");
        Ok(())
    }

    #[tokio::test]
    async fn first_publish_links_an_admitted_user_once_and_only_after_effect() -> Checked<()> {
        let (_dir, store) = store()?;
        let who = identity("usr_new", "dvc_one");
        let u = upload()?;
        let (status, _) =
            call(&store, vec![Decision::Allow(who.clone()), Decision::Deny("not_permitted")], "POST", "/staff/v1/shares", create_body(&u)?).await?;
        assert_ne!(status, StatusCode::CREATED);
        assert_eq!(store.sender_for_user(AUTH_INSTALLATION, "usr_new").must()?, None, "a refused effect links nobody");
        assert_eq!(call(&store, allow(&who), "POST", "/staff/v1/shares", create_body(&u)?).await?.0, StatusCode::CREATED);
        let sender = store.sender_for_user(AUTH_INSTALLATION, "usr_new").must()?.must()?;
        assert_eq!(call(&store, allow(&who), "POST", "/staff/v1/shares", create_body(&upload()?)?).await?.0, StatusCode::CREATED);
        assert_eq!(store.sender_for_user(AUTH_INSTALLATION, "usr_new").must()?, Some(sender.clone()), "one sender per user");
        assert_eq!(call(&store, allow(&who), "GET", "/staff/v1/shares", None).await?.0, StatusCode::OK);
        // Disabling the auto-linked sender still refuses publishing; no new sender replaces it.
        store.disable_sender(&sender).must()?;
        assert_eq!(call(&store, allow(&who), "POST", "/staff/v1/shares", create_body(&upload()?)?).await?.0, StatusCode::FORBIDDEN);
        assert_eq!(store.sender_for_user(AUTH_INSTALLATION, "usr_new").must()?, Some(sender));
        Ok(())
    }

    #[tokio::test]
    async fn denied_disabled_and_revoked_callers_write_nothing() -> Checked<()> {
        let (_dir, store) = store()?;
        let sender = store.add_linked_sender(AUTH_INSTALLATION, "usr_one", "One").must()?;
        let who = identity("usr_one", "dvc_one");
        let u = upload()?;
        // Auth refuses at admission (revoked device, wrong firm) or at effect.
        for decisions in [
            vec![Decision::Deny("device_revoked")],
            vec![Decision::Deny("not_permitted")],
            vec![Decision::Allow(who.clone()), Decision::Deny("not_permitted")],
            vec![Decision::Allow(who.clone()), Decision::Unavailable],
        ] {
            let (status, _) = call(&store, decisions, "POST", "/staff/v1/shares", create_body(&u)?).await?;
            assert!(status.is_client_error() || status.is_server_error());
        }
        // A different identity at effect is refused.
        let other = identity("usr_one", "dvc_other");
        let (status, _) =
            call(&store, vec![Decision::Allow(who.clone()), Decision::Allow(other)], "POST", "/staff/v1/shares", create_body(&u)?).await?;
        assert_ne!(status, StatusCode::CREATED);
        assert_eq!((store.share_rows().must()?, store.device_rows().must()?), (0, 0), "no refused request writes");
        // A Share device revoked locally is refused on reads and writes.
        assert_eq!(call(&store, allow(&who), "POST", "/staff/v1/shares", create_body(&u)?).await?.0, StatusCode::CREATED);
        let device = store.sender_devices(&sender).must()?.must()?.remove(0).id;
        store.revoke_device(&device).must()?;
        let revoked = StatusCode::from_u16(ErrorCode::DeviceRevoked.status()).must()?;
        assert_eq!(call(&store, allow(&who), "GET", "/staff/v1/shares", None).await?.0, revoked);
        let (status, _) = call(&store, allow(&who), "POST", "/staff/v1/shares", create_body(&upload()?)?).await?;
        assert_eq!(status, revoked, "a revoked device cannot publish");
        let (status, _) = call(&store, allow(&who), "DELETE", &format!("/staff/v1/shares/{}", u.create.share_id), None).await?;
        assert_eq!(status, revoked, "a revoked device cannot delete");
        assert_eq!((store.share_rows().must()?, store.device_rows().must()?), (1, 1), "a revoked device changed nothing");
        // A disabled sender is refused everywhere, from any device.
        store.disable_sender(&sender).must()?;
        let fresh = identity("usr_one", "dvc_fresh");
        assert_eq!(call(&store, allow(&fresh), "GET", "/staff/v1/shares", None).await?.0, StatusCode::FORBIDDEN);
        let (status, _) = call(&store, allow(&fresh), "POST", "/staff/v1/shares", create_body(&upload()?)?).await?;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(store.share_rows().must()?, 1);
        Ok(())
    }

    #[tokio::test]
    async fn an_oversized_part_is_refused_over_http() -> Checked<()> {
        let (dir, store) = store()?;
        store.add_linked_sender(AUTH_INSTALLATION, "usr_one", "One").must()?;
        let who = identity("usr_one", "dvc_one");
        let u = upload()?;
        assert_eq!(call(&store, allow(&who), "POST", "/staff/v1/shares", create_body(&u)?).await?.0, StatusCode::CREATED);
        let mut big = u.parts[0][0].clone();
        big.push(0);
        let uri = format!("/staff/v1/shares/{}/objects/0/parts/0", u.create.share_id);
        let too_large = StatusCode::from_u16(ErrorCode::TooLarge.status()).must()?;
        // A declared length over the plan is refused before the body is read.
        let (status, _) = call(&store, allow(&who), "PUT", &uri, Some(("application/octet-stream", big.clone()))).await?;
        assert_eq!(status, too_large);
        // With no declared length, streaming stops at the planned size and removes its temp file.
        let (client, _) = AdmissionClient::scripted(allow(&who));
        let request = Request::builder()
            .method("PUT")
            .uri(&uri)
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .body(Body::from_stream(futures_util::stream::iter([Ok::<_, std::io::Error>(axum::body::Bytes::from(big))])))
            .must()?;
        let (status, body) = send_to(&store, client, request).await?;
        assert_eq!(status, too_large, "{}", String::from_utf8_lossy(&body));
        assert!(String::from_utf8_lossy(&body).contains("too_large"));
        assert_eq!(temp_files(dir.path()), 0, "a refused part leaves no temp file");
        let (status, _) = call(&store, allow(&who), "PUT", &uri, Some(("application/octet-stream", u.parts[0][0].clone()))).await?;
        assert_eq!(status, StatusCode::NO_CONTENT, "the exact part still fits after a refusal");
        Ok(())
    }

    #[tokio::test]
    async fn a_part_over_its_declared_length_is_refused() -> Checked<()> {
        let dir = tempfile::tempdir().must()?;
        let temp = dir.path().join("part");
        let body = Body::from(vec![0u8; 9]);
        let err = crate::http::stream_part(body, &temp, 8).await.err().must()?;
        assert_eq!(err.0, ErrorCode::TooLarge);
        Ok(())
    }

    #[tokio::test]
    async fn a_part_short_of_its_declared_length_is_refused() -> Checked<()> {
        let dir = tempfile::tempdir().must()?;
        let temp = dir.path().join("part");
        let body = Body::from(vec![0u8; 3]);
        let err = crate::http::stream_part(body, &temp, 8).await.err().must()?;
        assert_eq!(err.0, ErrorCode::InvalidRequest);
        Ok(())
    }
}
