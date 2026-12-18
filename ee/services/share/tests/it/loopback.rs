//! The service end to end over real TCP on loopback (spec §13, §14 step 3): the same flow a
//! recipient and a sender take, through a small HTTP/1.1 client rather than the in-process router.
//! All data is synthetic.

use super::*;
use linchpin_share_server::http::serve;
use linchpin_share_server::net::IpNet;
use linchpin_share_workflow::wire::Token;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// One response, as the client decoded it.
struct Response {
    status: u16,
    body: Vec<u8>,
}

impl Response {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    fn error(&self) -> String {
        self.json()["error"].as_str().unwrap_or("").to_owned()
    }
}

/// Reads one `Transfer-Encoding: chunked` body.
fn decode_chunked(mut data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let Some(line_end) = data.windows(2).position(|w| w == b"\r\n") else { return out };
        let size_text = String::from_utf8_lossy(&data[..line_end]);
        let size_text = size_text.split(';').next().unwrap_or("").trim();
        let Ok(size) = usize::from_str_radix(size_text, 16) else { return out };
        data = data.get(line_end + 2..).unwrap_or_default();
        if size == 0 {
            return out;
        }
        if data.len() < size {
            out.extend_from_slice(data);
            return out;
        }
        out.extend_from_slice(&data[..size]);
        data = data.get(size..).unwrap_or_default();
        if let Some(rest) = data.strip_prefix(b"\r\n") {
            data = rest;
        }
    }
}

/// Splits an HTTP/1.1 response into its status and decoded body.
fn parse_response(raw: &[u8]) -> Response {
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n");
    let (head, body) = match split {
        Some(p) => (&raw[..p], &raw[p + 4..]),
        None => (raw, &[][..]),
    };
    let head = String::from_utf8_lossy(head);
    let mut lines = head.split("\r\n");
    let status = lines.next().and_then(|line| line.split_whitespace().nth(1)).and_then(|code| code.parse::<u16>().ok()).unwrap_or(0);
    let chunked = lines.any(|line| {
        line.split_once(':')
            .is_some_and(|(name, value)| name.eq_ignore_ascii_case("transfer-encoding") && value.to_ascii_lowercase().contains("chunked"))
    });
    Response { status, body: if chunked { decode_chunked(body) } else { body.to_vec() } }
}

/// One request on its own connection: sends the head and body, then reads until the server closes.
async fn request(addr: SocketAddr, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Response {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
    for (name, value) in headers {
        head.push_str(name);
        head.push_str(": ");
        head.push_str(value);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).await.unwrap();
    if !body.is_empty() {
        stream.write_all(body).await.unwrap();
    }
    stream.flush().await.unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.unwrap();
    parse_response(&raw)
}

async fn post_json_to(addr: SocketAddr, path: &str, headers: &[(&str, &str)], body: &Value) -> Response {
    let mut all = vec![("content-type", "application/json")];
    all.extend_from_slice(headers);
    request(addr, "POST", path, &all, &serde_json::to_vec(body).unwrap()).await
}

/// A running service on loopback, with its store and task. The task is aborted when the test ends.
struct Loopback {
    addr: SocketAddr,
    store: Store,
    task: tokio::task::JoinHandle<std::io::Result<()>>,
    _dir: tempfile::TempDir,
}

impl Loopback {
    async fn start(network: Network) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open_in_memory(dir.path(), Arc::new(ManualClock::new(T0)), Limits::default())
            .unwrap()
            .with_plan_authority("3f2504e0-4f89-41d3-9a0c-0305e82c3301".to_owned(), Default::default())
            .unwrap();
        store.provision_free_plan("3f2504e0-4f89-41d3-9a0c-0305e82c3301").unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(serve(store.clone(), network, listener));
        Self { addr, store, task, _dir: dir }
    }
}

impl Drop for Loopback {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Adds a sender and an enrolment code to the store, then enrols a device over HTTP.
async fn enrol(lb: &Loopback) -> Device {
    let sender = lb.store.add_sender("Loopback Sender", "sender@example.test").unwrap();
    let code = lb.store.create_enrol_code(&sender).unwrap().code;
    let res = post_json_to(lb.addr, route::ENROL, &[], &json!({"code": code, "device_name": "Test laptop"})).await;
    assert_eq!(res.status, 201, "enrol: {}", res.text());
    let b = res.json();
    Device {
        sender,
        device_id: b["device_id"].as_str().unwrap().to_owned(),
        access: b["access_token"].as_str().unwrap().to_owned(),
        refresh: b["refresh_token"].as_str().unwrap().to_owned(),
    }
}

/// Creates, uploads every part and commits a share over HTTP.
async fn publish_over(lb: &Loopback, d: &Device, s: &Sample) {
    let auth = format!("Bearer {}", d.access);
    let create = post_json_to(lb.addr, route::SHARES, &[("authorization", auth.as_str())], &serde_json::to_value(&s.create).unwrap()).await;
    assert_eq!(create.status, 201, "create: {}", create.text());
    for (o, parts) in s.parts.iter().enumerate() {
        for (p, bytes) in parts.iter().enumerate() {
            let res = request(
                lb.addr,
                "PUT",
                &route::part(&s.id, o as u32, p as u32),
                &[("authorization", auth.as_str()), ("content-type", "application/octet-stream")],
                bytes,
            )
            .await;
            assert_eq!(res.status, 204, "object {o} part {p}: {}", res.text());
        }
    }
    let commit = post_json_to(lb.addr, &route::commit(&s.id), &[("authorization", auth.as_str())], &json!({"idempotency_key": s.key})).await;
    assert_eq!(commit.status, 200, "commit: {}", commit.text());
}

/// The recipient IP the service recorded for the first open of `s`.
fn first_open_ip(list: &Value, s: &Sample) -> String {
    let id = s.id.encode();
    let share = list["shares"].as_array().unwrap().iter().find(|x| x["share_id"].as_str() == Some(id.as_str())).unwrap();
    share["opens"][0]["ip"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn the_full_flow_works_over_loopback() {
    let lb = Loopback::start(Network::default()).await;
    let d = enrol(&lb).await;
    let s = Sample::small();
    publish_over(&lb, &d, &s).await;

    let page = request(lb.addr, "GET", &route::viewer(&s.id), &[], &[]).await;
    assert_eq!(page.status, 200, "viewer: {}", page.text());

    let info = post_json_to(lb.addr, &route::info(&s.id), &[], &json!({"link_proof": s.create.link_proof})).await;
    assert_eq!(info.status, 200, "info: {}", info.text());

    let wrong = Token::random(&mut os_random).unwrap().encode();
    let refused = post_json_to(lb.addr, &route::claim(&s.id), &[], &json!({"link_proof": s.create.link_proof, "open_proof": wrong})).await;
    assert_eq!(refused.status, 403, "wrong proof: {}", refused.text());
    assert_eq!(refused.error(), "wrong_proof");
    assert_eq!(refused.json()["attempts_remaining"], 9);

    let claim =
        post_json_to(lb.addr, &route::claim(&s.id), &[], &json!({"link_proof": s.create.link_proof, "open_proof": s.create.open_proof})).await;
    assert_eq!(claim.status, 200, "claim: {}", claim.text());
    let token = claim.json()["claim_token"].as_str().unwrap().to_owned();
    let claim_auth = format!("Claim {token}");

    let all = object_bytes(&s, 0);
    let full = request(lb.addr, "GET", &route::object(&s.id, 0), &[("authorization", claim_auth.as_str())], &[]).await;
    assert_eq!(full.status, 200, "object: {}", full.text());
    assert_eq!(full.body, all, "the whole object comes back as uploaded");

    let range = request(lb.addr, "GET", &route::object(&s.id, 0), &[("authorization", claim_auth.as_str()), ("range", "bytes=0-3")], &[]).await;
    assert_eq!(range.status, 206, "range: {}", range.text());
    assert_eq!(range.body.len(), 4);
    assert_eq!(range.body, all[..4]);

    let done = request(lb.addr, "POST", &route::complete(&s.id), &[("authorization", claim_auth.as_str())], &[]).await;
    assert_eq!(done.status, 204, "complete: {}", done.text());

    let auth = format!("Bearer {}", d.access);
    let list = request(lb.addr, "GET", route::SHARES, &[("authorization", auth.as_str())], &[]).await;
    assert_eq!(list.status, 200, "list: {}", list.text());
    let shares = list.json();
    let id = s.id.encode();
    let share = shares["shares"].as_array().unwrap().iter().find(|x| x["share_id"].as_str() == Some(id.as_str())).unwrap();
    assert_eq!(share["state"], "consumed");
    let opens = share["opens"].as_array().unwrap();
    assert_eq!(opens.len(), 1, "one open");
    assert_eq!(opens[0]["completed"], true);
    assert_eq!(opens[0]["ip"], "127.0.0.1");
}

/// Runs one loopback share and returns the IP recorded for its open, with a forged header.
async fn open_ip_with(network: Network) -> String {
    let lb = Loopback::start(network).await;
    let d = enrol(&lb).await;
    let s = Sample::reusable(&[10]);
    publish_over(&lb, &d, &s).await;

    let claim = post_json_to(
        lb.addr,
        &route::claim(&s.id),
        &[("x-forwarded-for", "203.0.113.7")],
        &json!({"link_proof": s.create.link_proof, "open_proof": s.create.open_proof}),
    )
    .await;
    assert_eq!(claim.status, 200, "claim: {}", claim.text());

    let auth = format!("Bearer {}", d.access);
    let list = request(lb.addr, "GET", route::SHARES, &[("authorization", auth.as_str())], &[]).await;
    assert_eq!(list.status, 200, "list: {}", list.text());
    first_open_ip(&list.json(), &s)
}

#[tokio::test]
async fn forwarded_for_counts_only_from_a_trusted_proxy_over_loopback() {
    let untrusted = open_ip_with(Network::default()).await;
    assert_eq!(untrusted, "127.0.0.1", "a caller cannot forge the recorded address");

    let trusted = open_ip_with(Network { trusted_proxies: vec![IpNet::parse("127.0.0.1").unwrap()], viewer: None }).await;
    assert_eq!(trusted, "203.0.113.7", "a trusted proxy's header is used");
}
