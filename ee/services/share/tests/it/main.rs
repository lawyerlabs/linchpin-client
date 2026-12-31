//! Behaviour tests for the share service (step 3): credentials, the sender API, the public
//! surface, the sweeper, the admin commands and the hostile inputs the spec lists. They call the
//! router in process, with a clock the tests move. All data is synthetic.

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Request, StatusCode};
use http_body_util::BodyExt;
use linchpin_share_server::clock::ManualClock;
use linchpin_share_server::config::Limits;
use linchpin_share_server::http::{Network, router_with};
use linchpin_share_server::store::Store;
use linchpin_share_workflow::keys::ShareId;
use linchpin_share_workflow::os_random;
use linchpin_share_workflow::wire::{CreateShareRequest, route};
use linchpin_share_workflow::workflow::{Options, SourceFile, Workflow};
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::sync::Arc;
use tower::ServiceExt;

mod admin;
mod admission;
mod annual_lifecycle;
mod config;
mod entitlement;
mod logging;
mod loopback;
mod module_grants;
mod plan_clock;
mod plan_usage;
mod public;
mod recipient_routing;
mod sender;
mod sender_management;
mod session;
mod staff_shares;
mod viewer;

const T0: i64 = 1_800_000_000;

struct Harness {
    app: Router,
    store: Store,
    clock: ManualClock,
    dir: tempfile::TempDir,
}

fn harness() -> Harness {
    harness_with(Limits::default())
}

fn harness_with(limits: Limits) -> Harness {
    harness_net(limits, Network::default())
}

fn harness_net(limits: Limits, network: Network) -> Harness {
    logging::init();
    let dir = tempfile::tempdir().unwrap();
    let clock = ManualClock::new(T0);
    let store = Store::open_in_memory(dir.path(), Arc::new(clock.clone()), limits)
        .unwrap()
        .with_plan_authority("3f2504e0-4f89-41d3-9a0c-0305e82c3301".to_owned(), Default::default())
        .unwrap();
    store.provision_free_plan("3f2504e0-4f89-41d3-9a0c-0305e82c3301").unwrap();
    Harness { app: router_with(store.clone(), network), store, clock, dir }
}

/// The address every test request comes from unless a test says otherwise.
const PEER: &str = "192.0.2.10:40000";

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }

    /// The `error` code of an error reply.
    fn error(&self) -> String {
        self.json()["error"].as_str().unwrap_or("").to_owned()
    }
}

async fn call(app: &Router, method: &str, path: &str, headers: &[(&str, String)], body: Vec<u8>) -> Reply {
    call_from(app, PEER, method, path, headers, body).await
}

/// A request from the socket address `peer`.
async fn call_from(app: &Router, peer: &str, method: &str, path: &str, headers: &[(&str, String)], body: Vec<u8>) -> Reply {
    let mut req = Request::builder().method(method).uri(path);
    for (name, value) in headers {
        req = req.header(*name, value);
    }
    let mut req = req.body(Body::from(body)).unwrap();
    req.extensions_mut().insert(ConnectInfo(peer.parse::<SocketAddr>().unwrap()));
    let res = app.clone().oneshot(req).await.unwrap();
    let (status, headers) = (res.status(), res.headers().clone());
    Reply { status, headers, body: res.into_body().collect().await.unwrap().to_bytes().to_vec() }
}

fn json_headers(bearer: Option<&str>) -> Vec<(&'static str, String)> {
    let mut h = vec![("content-type", "application/json".to_owned())];
    if let Some(token) = bearer {
        h.push(("authorization", format!("Bearer {token}")));
    }
    h
}

async fn post_json(app: &Router, path: &str, bearer: Option<&str>, body: &Value) -> Reply {
    call(app, "POST", path, &json_headers(bearer), serde_json::to_vec(body).unwrap()).await
}

fn bearer(token: &str) -> Vec<(&'static str, String)> {
    vec![("authorization", format!("Bearer {token}"))]
}

/// An enrolled device and the tokens it holds.
#[derive(Clone)]
struct Device {
    sender: String,
    device_id: String,
    access: String,
    refresh: String,
}

async fn enrol_for(h: &Harness, sender: &str) -> Device {
    let code = h.store.create_enrol_code(sender).unwrap().code;
    let res = post_json(&h.app, route::ENROL, None, &json!({"code": code, "device_name": "Test laptop"})).await;
    assert_eq!(res.status, StatusCode::CREATED, "{}", String::from_utf8_lossy(&res.body));
    let b = res.json();
    Device {
        sender: sender.to_owned(),
        device_id: b["device_id"].as_str().unwrap().to_owned(),
        access: b["access_token"].as_str().unwrap().to_owned(),
        refresh: b["refresh_token"].as_str().unwrap().to_owned(),
    }
}

async fn new_device(h: &Harness) -> Device {
    let sender = h.store.add_sender("Test Sender", "sender@example.test").unwrap();
    enrol_for(h, &sender).await
}

/// A share as a client would build it, with its parts cut.
struct Sample {
    id: ShareId,
    create: CreateShareRequest,
    key: String,
    /// `parts[object][part]`
    parts: Vec<Vec<Vec<u8>>>,
}

impl Sample {
    fn new(file_lens: &[usize]) -> Self {
        Self::with(file_lens, true)
    }

    /// A share that can be opened many times.
    fn reusable(file_lens: &[usize]) -> Self {
        Self::with(file_lens, false)
    }

    fn with(file_lens: &[usize], read_once: bool) -> Self {
        let mut wf = Workflow::new();
        wf.set_options(Options { password: None, read_once, ..Options::default() }).unwrap();
        for (i, &len) in file_lens.iter().enumerate() {
            wf.add_file(SourceFile { name: format!("f{i}.bin"), media_type: "application/octet-stream".into(), bytes: vec![i as u8; len] }).unwrap();
        }
        Self::from_workflow(wf)
    }

    fn note() -> Self {
        let mut wf = Workflow::new();
        wf.set_note("Synthetic Share note").unwrap();
        Self::from_workflow(wf)
    }

    fn from_workflow(mut wf: Workflow) -> Self {
        wf.review(100 << 20).unwrap();
        let plan = wf.prepare_upload(&mut os_random).unwrap();
        Sample {
            id: plan.id,
            create: plan.create_request(),
            key: plan.idempotency_key_text(),
            parts: (0..plan.object_count()).map(|o| plan.parts(o).map(<[u8]>::to_vec).collect()).collect(),
        }
    }

    fn small() -> Self {
        Self::new(&[10])
    }

    fn total(&self) -> u64 {
        self.create.header.objects.iter().map(|o| o.size).sum()
    }
}

async fn create(h: &Harness, d: &Device, s: &Sample) -> Reply {
    post_json(&h.app, route::SHARES, Some(&d.access), &serde_json::to_value(&s.create).unwrap()).await
}

fn put_headers(token: &str, len: usize) -> Vec<(&'static str, String)> {
    vec![("authorization", format!("Bearer {token}")), ("content-type", "application/octet-stream".into()), ("content-length", len.to_string())]
}

async fn put_part(h: &Harness, d: &Device, s: &Sample, object: u32, part: u32) -> Reply {
    let bytes = s.parts[object as usize][part as usize].clone();
    call(&h.app, "PUT", &route::part(&s.id, object, part), &put_headers(&d.access, bytes.len()), bytes).await
}

async fn upload_all(h: &Harness, d: &Device, s: &Sample) {
    for (o, parts) in s.parts.iter().enumerate() {
        for p in 0..parts.len() {
            let res = put_part(h, d, s, o as u32, p as u32).await;
            assert_eq!(res.status, StatusCode::NO_CONTENT, "object {o} part {p}: {}", res.error());
        }
    }
}

async fn commit(h: &Harness, d: &Device, s: &Sample) -> Reply {
    post_json(&h.app, &route::commit(&s.id), Some(&d.access), &json!({"idempotency_key": s.key})).await
}

async fn list(h: &Harness, d: &Device) -> Reply {
    call(&h.app, "GET", route::SHARES, &bearer(&d.access), Vec::new()).await
}

async fn delete(h: &Harness, d: &Device, s: &Sample) -> Reply {
    call(&h.app, "DELETE", &route::share(&s.id), &bearer(&d.access), Vec::new()).await
}

async fn refresh(h: &Harness, token: &str) -> Reply {
    post_json(&h.app, route::REFRESH, None, &json!({"refresh_token": token})).await
}

fn event_kinds(h: &Harness) -> Vec<String> {
    h.store.events(None, None).unwrap().into_iter().map(|e| e.kind).collect()
}

/// Every file under the blob folder.
fn blob_files(h: &Harness) -> Vec<std::path::PathBuf> {
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    walk(h.dir.path(), &mut out);
    out
}

/// Creates, uploads and commits a share.
async fn publish(h: &Harness, d: &Device, s: &Sample) {
    assert_eq!(create(h, d, s).await.status, StatusCode::CREATED);
    upload_all(h, d, s).await;
    assert_eq!(commit(h, d, s).await.status, StatusCode::OK);
}

/// The ciphertext of object `object`, as the sender uploaded it.
fn object_bytes(s: &Sample, object: usize) -> Vec<u8> {
    s.parts[object].concat()
}

/// The device with a fresh token pair, for tests that move the clock past the access token.
async fn renew(h: &Harness, d: &Device) -> Device {
    let b = refresh(h, &d.refresh).await.json();
    Device { access: b["access_token"].as_str().unwrap().to_owned(), refresh: b["refresh_token"].as_str().unwrap().to_owned(), ..d.clone() }
}
