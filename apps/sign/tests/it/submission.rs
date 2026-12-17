//! Native boundary tests use original PDF fixtures and loopback fake HTTP replies.
//! They exercise the Rust client, not the actual Go handler (covered separately).
use linchpin_sign::{
    geometry::{DisplayRect, PageBox},
    preparation::{FieldKind, Pdf, Preparation},
    submission::{DevelopmentService, Error, Intent, Snapshot, State},
};
use sha2::{Digest as _, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead as _, Read as _, Write as _},
    net::{TcpListener, TcpStream},
    path::Path,
    thread,
    time::{Duration, Instant},
};

fn prepared() -> Preparation {
    let mut p = Preparation::new(Pdf::from_bytes("Synthetic.pdf".into(), crate::fixtures::portrait(1)).expect("PDF"));
    let recipient = p.add_recipient("Synthetic signer").expect("recipient");
    p.set_recipient_email(recipient, "signer@example.test").expect("contact");
    let field = p.add_field(1, FieldKind::Signature).expect("field");
    p.assign(field, recipient).expect("assignment");
    let page = PageBox::new([0.0, 0.0, 612.0, 792.0], 0, 1.0).expect("page");
    p.set_placement(field, page, page.to_pdf(DisplayRect { x: 40.0, y: 50.0, w: 120.0, h: 36.0 })).expect("placement");
    p.set_destination("Synthetic repository note".into());
    p.review().expect("review");
    p
}
pub(crate) fn config(listener: &TcpListener) -> DevelopmentService {
    DevelopmentService::new(
        &format!("http://{}", listener.local_addr().expect("address")),
        "synthetic-development-caller".into(),
        "synthetic-repository",
    )
    .expect("development config")
}
pub(crate) struct Request {
    pub(crate) method: String,
    pub(crate) path: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}
fn request(stream: &mut TcpStream) -> std::io::Result<Request> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut reader = std::io::BufReader::new(stream);
    let mut first = String::new();
    reader.read_line(&mut first)?;
    let mut words = first.split_whitespace();
    let method = words.next().unwrap_or_default().to_owned();
    let path = words.next().unwrap_or_default().to_owned();
    let mut headers = BTreeMap::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line)?;
        if line.trim().is_empty() {
            break;
        }
        if let Some((key, value)) = line.split_once(':') {
            headers.insert(key.to_ascii_lowercase(), value.trim().to_owned());
        }
    }
    let length: usize = headers.get("content-length").and_then(|value| value.parse().ok()).unwrap_or(0);
    if length > 1 << 20 {
        return Err(std::io::Error::other("test request unexpectedly large"));
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    Ok(Request { method, path, headers, body })
}
pub(crate) fn server(
    listener: TcpListener,
    count: usize,
    mut reply: impl FnMut(usize, Request) -> (u16, String) + Send + 'static,
) -> thread::JoinHandle<()> {
    listener.set_nonblocking(true).expect("nonblocking listener");
    thread::spawn(move || {
        for index in 0..count {
            let until = Instant::now() + Duration::from_secs(10);
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < until => {
                        thread::sleep(Duration::from_millis(10))
                    }
                    Err(error) => panic!("synthetic HTTP accept: {error}"),
                }
            };
            let (status, body) = reply(index, request(&mut stream).expect("request"));
            write!(
                stream,
                "HTTP/1.1 {status} Synthetic\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .expect("response");
        }
    })
}
pub(crate) fn accepted(path: &Path) -> serde_json::Value {
    let record: serde_json::Value = serde_json::from_slice(&fs::read(path).expect("record")).expect("JSON");
    serde_json::json!({"request_id":record["request_id"],"snapshot_sha256":record["snapshot_sha256"],"sha256":record["sha256"],
        "package_digest":"a".repeat(64),"draft_reference":"synthetic_request","status":"send_accepted","send_block":null})
}

#[test]
fn intent_precedes_post_and_reopen_checks_without_redispatch() {
    let root = crate::temp_dir("submission-recovery");
    let path = root.join("intent.json");
    let listener = TcpListener::bind("127.0.0.1:0").expect("listener");
    listener.set_nonblocking(true).expect("nonblocking");
    let service = config(&listener);
    let p = prepared();
    let snapshot = Snapshot::reviewed(&p, service.destination()).expect("snapshot");
    let mut intent = Intent::begin(&path, &snapshot, &service).expect("durable initial intent");
    assert!(
        matches!(listener.accept(), Err(error) if error.kind()==std::io::ErrorKind::WouldBlock),
        "prepare/review/local save cause zero HTTP requests"
    );
    let saved = fs::read_to_string(&path).expect("intent");
    assert!(
        !saved.contains("signer@example.test") && !saved.contains("synthetic-development-caller") && !saved.contains("%PDF-"),
        "journal contains no recipient, credential or PDF bytes"
    );
    let journal = path.clone();
    let server = server(listener, 2, move |index, request| {
        let response = accepted(&journal);
        if index == 0 {
            let record: serde_json::Value = serde_json::from_str(&fs::read_to_string(&journal).expect("record exists before POST")).expect("JSON");
            assert_eq!(record["state"], "pending");
            assert_eq!(request.method, "POST");
            let hash: String = Sha256::digest(&request.body).iter().map(|byte| format!("{byte:02x}")).collect();
            assert_eq!(request.headers["x-sign-snapshot-sha256"], hash);
            assert_eq!(response["snapshot_sha256"], hash);
            let payload: serde_json::Value = serde_json::from_slice(&request.body).expect("body");
            assert_eq!(payload["package"]["recipients"][0]["email"], "signer@example.test");
            assert_eq!(payload["destination_id"], "synthetic-repository");
        } else {
            assert_eq!(request.method, "GET");
            assert!(request.body.is_empty());
        }
        assert!(request.path.ends_with(response["request_id"].as_str().expect("request ID")));
        (200, response.to_string())
    });
    let answer = service.submit(&mut intent, &snapshot);
    intent.apply(&path, answer).expect("validated acceptance persisted");
    assert_eq!(intent.state(), State::Accepted);
    drop(intent);
    let mut fresh = Intent::load(&path).expect("reopen").expect("record");
    assert_eq!(fresh.state(), State::Unknown, "fresh clients verify service state rather than trusting a local acceptance flag");
    assert!(matches!(service.submit(&mut fresh, &snapshot), Err(Error::AlreadySubmitted)));
    let answer = service.check(&fresh);
    fresh.apply(&path, answer).expect("read-only recovery");
    assert_eq!(fresh.state(), State::Accepted);
    server.join().expect("server");
    drop(fresh);
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn missing_unknown_or_mismatched_block_reply_never_enables_another_send() {
    for (case, field, value) in [
        ("missing-block", "send_block", None),
        ("unknown-block", "send_block", Some(serde_json::json!("future_policy"))),
        ("wrong-pdf", "sha256", Some(serde_json::json!("b".repeat(64)))),
    ] {
        let root = crate::temp_dir(case);
        let path = root.join("intent.json");
        let listener = TcpListener::bind("127.0.0.1:0").expect("listener");
        let service = config(&listener);
        let snapshot = Snapshot::reviewed(&prepared(), service.destination()).expect("snapshot");
        let mut intent = Intent::begin(&path, &snapshot, &service).expect("intent");
        let journal = path.clone();
        let server = server(listener, 1, move |_, _| {
            let mut response = accepted(&journal);
            if let Some(value) = &value {
                response[field] = value.clone();
            } else {
                response.as_object_mut().expect("object").remove(field);
            }
            (200, response.to_string())
        });
        let answer = service.submit(&mut intent, &snapshot);
        assert_eq!(intent.apply(&path, answer), Err(Error::Protocol));
        assert_eq!(intent.state(), State::Unknown);
        assert!(matches!(service.submit(&mut intent, &snapshot), Err(Error::AlreadySubmitted)));
        server.join().expect("server");
        drop(intent);
        let mut fresh = Intent::load(&path).expect("load").expect("intent");
        assert!(matches!(service.submit(&mut fresh, &snapshot), Err(Error::AlreadySubmitted)));
        drop(fresh);
        fs::remove_dir_all(root).expect("cleanup");
    }
}

#[test]
fn ownership_and_future_journals_prevent_dispatch_and_overwrite() {
    let root = crate::temp_dir("submission-journal-guard");
    let path = root.join("intent.json");
    let listener = TcpListener::bind("127.0.0.1:0").expect("listener");
    listener.set_nonblocking(true).expect("nonblocking");
    let service = config(&listener);
    let snapshot = Snapshot::reviewed(&prepared(), service.destination()).expect("snapshot");
    let mut intent = Intent::begin(&path, &snapshot, &service).expect("intent");
    assert!(
        matches!(Intent::begin(&path, &snapshot, &service), Err(Error::Local)),
        "a second workflow cannot acquire the same live submission lease"
    );
    let mut future: serde_json::Value = serde_json::from_slice(&fs::read(&path).expect("journal")).expect("JSON");
    future["version"] = serde_json::json!(99);
    let bytes = serde_json::to_vec(&future).expect("JSON");
    fs::write(&path, &bytes).expect("future record");
    assert!(matches!(service.submit(&mut intent, &snapshot), Err(Error::Local)));
    assert_eq!(intent.apply(&path, Err(Error::Protocol)), Err(Error::Local));
    assert_eq!(fs::read(&path).expect("future journal unchanged"), bytes);
    assert!(matches!(listener.accept(), Err(error) if error.kind()==std::io::ErrorKind::WouldBlock));
    drop(intent);
    assert!(matches!(Intent::load(&path), Err(Error::Local)));
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn connection_scope_and_review_mutations_guard_the_snapshot() {
    for base in [
        "http://localhost:8092",
        "https://127.0.0.1:8092",
        "http://127.0.0.1:0",
        "http://127.0.0.1:8092/path",
        "http://127.0.0.1:8092?x=1",
        "http://caller@127.0.0.1:8092",
    ] {
        assert!(DevelopmentService::new(base, "synthetic".into(), "synthetic-repository").is_err());
    }
    let mut p = prepared();
    let before = Snapshot::reviewed(&p, "synthetic-repository").expect("reviewed");
    p.set_recipient_email(p.recipients()[0].id, "changed@example.test").expect("contact edit");
    assert!(matches!(Snapshot::reviewed(&p, "synthetic-repository"), Err(Error::Invalid(_))));
    p.review().expect("new review");
    let after = Snapshot::reviewed(&p, "synthetic-repository").expect("snapshot");
    assert_ne!(before.digest(), after.digest());
    assert_eq!(before.pdf_digest(), after.pdf_digest());
}

#[test]
fn destination_note_limit_matches_service_before_an_intent_or_upload() {
    let mut p = prepared();
    p.set_destination("n".repeat(501));
    p.review().expect("local review");
    assert!(matches!(Snapshot::reviewed(&p, "synthetic-repository"), Err(Error::Invalid(_))));
    p.set_destination("é".repeat(500));
    p.review().expect("local review");
    assert!(Snapshot::reviewed(&p, "synthetic-repository").is_ok(), "limit is characters, not UTF-8 bytes");
}

#[test]
fn verified_pre_dispatch_storage_rejection_is_distinct_from_unavailable_or_contradictory_state() {
    for (name, mode, rejected) in [
        ("bound-rejection", 0, true),
        ("generic-unavailable", 1, false),
        ("reference-contradiction", 2, false),
        ("rejection-unknown-block", 3, false),
    ] {
        let root = crate::temp_dir(name);
        let path = root.join("intent.json");
        let listener = TcpListener::bind("127.0.0.1:0").expect("listener");
        let service = config(&listener);
        let mut preparation = prepared();
        let snapshot = Snapshot::reviewed(&preparation, service.destination()).expect("snapshot");
        let mut intent = Intent::begin(&path, &snapshot, &service).expect("intent");
        let journal = path.clone();
        let server = server(listener, 1, move |_, _| {
            let mut response = accepted(&journal);
            response["status"] = serde_json::json!("rejected");
            response["reason"] = serde_json::json!("state_unavailable");
            response["draft_reference"] = serde_json::Value::Null;
            response["package_digest"] = serde_json::Value::Null;
            if mode == 1 {
                response = serde_json::json!({"error":"state_unavailable"});
            }
            if mode == 2 {
                response["draft_reference"] = serde_json::json!("provider_reference");
            }
            if mode == 3 {
                response["send_block"] = serde_json::json!("rejected");
            }
            (503, response.to_string())
        });
        let answer = service.submit(&mut intent, &snapshot);
        let outcome = intent.apply(&path, answer);
        server.join().expect("server");
        if rejected {
            assert!(outcome.is_ok(), "correlated pre-dispatch rejection remains a rejection");
            assert_eq!(intent.state(), State::Rejected);
        } else {
            assert_eq!(outcome, Err(Error::Protocol));
            assert_eq!(intent.state(), State::Unknown);
        }
        let old = intent.request_id().to_owned();
        drop(intent);
        preparation.review().expect("fresh review");
        let snapshot = Snapshot::reviewed(&preparation, service.destination()).expect("new snapshot");
        let next = Intent::begin(&path, &snapshot, &service);
        if rejected {
            assert_ne!(next.expect("new explicit intent permitted").request_id(), old);
        } else {
            assert!(matches!(next, Err(Error::AlreadySubmitted)));
        }
        fs::remove_dir_all(root).expect("cleanup");
    }
}

#[test]
fn cloned_pending_intents_share_one_transport_permission() {
    let root = crate::temp_dir("cloned-submit-permission");
    let path = root.join("intent.json");
    let listener = TcpListener::bind("127.0.0.1:0").expect("listener");
    let service = config(&listener);
    let snapshot = Snapshot::reviewed(&prepared(), service.destination()).expect("snapshot");
    let mut first = Intent::begin(&path, &snapshot, &service).expect("intent");
    let mut copied = first.clone();
    let journal = path.clone();
    let server = server(listener, 1, move |_, request| {
        assert_eq!(request.method, "POST");
        (200, accepted(&journal).to_string())
    });
    let answer = service.submit(&mut first, &snapshot).expect("single dispatch");
    server.join().expect("server");
    assert!(
        matches!(service.submit(&mut copied, &snapshot), Err(Error::AlreadySubmitted)),
        "a pending clone cannot make another transport attempt before the first result is applied"
    );
    first.apply(&path, Ok(answer)).expect("acceptance");
    drop(copied);
    drop(first);
    fs::remove_dir_all(root).expect("cleanup");
}
