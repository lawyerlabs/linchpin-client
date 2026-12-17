//! #186 native client regressions. Synthetic values and owned loopback sockets only; no keyring.

use linchpin_auth_client::{CredentialLock, Error, Pending, Server, map_status, parse_callback};
use std::io::{Read as _, Write as _};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const STATE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const CODE: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn head(target: &str) -> Vec<u8> {
    format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").into_bytes()
}

#[test]
fn callback_parser_accepts_only_exact_flow() {
    let ok = parse_callback(&head(&format!("/callback?code={CODE}&state={STATE}")), STATE).expect("valid callback");
    assert_eq!(ok.expose(), CODE);
    let other_state = STATE.replace('a', "b");
    let cases = [
        format!("/callback?code={CODE}&state={other_state}"),
        format!("/callback?code={CODE}"),
        format!("/callback?code={CODE}&state={STATE}&extra=1"),
        format!("/callback?code={CODE}&code={CODE}&state={STATE}"),
        format!("/callback?code=XYZ&state={STATE}"),
        format!("/other?code={CODE}&state={STATE}"),
        format!("/callback/?code={CODE}&state={STATE}"),
    ];
    for target in cases {
        assert_eq!(parse_callback(&head(&target), STATE).err(), Some(Error::InvalidCallback), "{target}");
    }
    let post = format!("POST /callback?code={CODE}&state={STATE} HTTP/1.1\r\n\r\n");
    assert_eq!(parse_callback(post.as_bytes(), STATE).err(), Some(Error::InvalidCallback));
}

#[test]
fn server_address_must_be_plain_https() {
    assert!(Server::parse("https://auth.example.test").is_ok());
    assert_eq!(Server::parse("https://auth.example.test/base").err(), Some(Error::InvalidServer));
    for bad in [
        "http://auth.example.test",
        "https://u:p@auth.example.test",
        "https://auth.example.test/?q=1",
        "https://auth.example.test/#f",
        "auth.example.test",
    ] {
        assert_eq!(Server::parse(bad).err(), Some(Error::InvalidServer), "{bad}");
    }
}

#[test]
fn authorize_url_uses_literal_loopback_and_hides_verifier() {
    let server = Server::parse("https://auth.example.test").expect("server");
    let pending = Pending::bind(&server).expect("bind");
    let uri = pending.redirect_uri();
    assert!(uri.starts_with("http://127.0.0.1:") && uri.ends_with("/callback"));
    assert!(!uri.contains(":0/"));
    let url = url::Url::parse(pending.authorize_url()).expect("authorize url");
    assert_eq!(url.path(), "/native/authorize");
    let keys: Vec<String> = url.query_pairs().map(|(k, _)| k.into_owned()).collect();
    assert_eq!(keys, ["redirect_uri", "state", "code_challenge"]);
    let challenge = url.query_pairs().find(|(k, _)| k == "code_challenge").expect("challenge").1.into_owned();
    assert_eq!(challenge.len(), 43);
}

fn send(port: u16, request: &[u8]) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    stream.write_all(request).expect("write");
    let mut out = String::new();
    let _ = stream.read_to_string(&mut out);
    out
}

#[test]
fn stray_callbacks_do_not_consume_the_flow() {
    let server = Server::parse("https://auth.example.test").expect("server");
    let pending = Pending::bind(&server).expect("bind");
    let port: u16 = pending.redirect_uri().trim_start_matches("http://127.0.0.1:").trim_end_matches("/callback").parse().expect("port");
    let url = url::Url::parse(pending.authorize_url()).expect("url");
    let state = url.query_pairs().find(|(k, _)| k == "state").expect("state").1.into_owned();
    let cancel = AtomicBool::new(false);
    std::thread::scope(|s| {
        let waiter = s.spawn(|| pending.wait(Duration::from_secs(20), &cancel).map(|c| c.code().expose().to_owned()));
        // A silent connection must not block the real one beyond its budget.
        let _idle = TcpStream::connect(("127.0.0.1", port)).expect("idle");
        assert!(send(port, &head(&format!("/callback?code={CODE}&state={STATE}"))).starts_with("HTTP/1.1 400"));
        assert!(send(port, b"garbage\r\n\r\n").starts_with("HTTP/1.1 400"));
        let mut real = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        real.write_all(&head(&format!("/callback?code={CODE}&state={state}"))).expect("write");
        assert_eq!(waiter.join().expect("join").expect("callback"), CODE);
    });
}

#[test]
fn wait_honours_cancel_and_timeout() {
    let server = Server::parse("https://auth.example.test").expect("server");
    let pending = Pending::bind(&server).expect("bind");
    let cancel = AtomicBool::new(false);
    assert_eq!(pending.wait(Duration::from_millis(100), &cancel).err(), Some(Error::TimedOut));
    cancel.store(true, Ordering::SeqCst);
    assert_eq!(pending.wait(Duration::from_secs(5), &cancel).err(), Some(Error::Cancelled));
    let uri = pending.redirect_uri().to_owned();
    drop(pending);
    let port: u16 = uri.trim_start_matches("http://127.0.0.1:").trim_end_matches("/callback").parse().expect("port");
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err(), "listener must close with the flow");
}

#[test]
fn error_bodies_map_to_distinct_states() {
    let cases = [
        ("rejected", Error::Rejected),
        ("invalid_request", Error::Rejected),
        ("account_disabled", Error::AccountDisabled),
        ("device_revoked", Error::DeviceRevoked),
        ("expired", Error::Expired),
        ("unavailable", Error::Unavailable),
        ("rate_limited", Error::Unavailable),
    ];
    for (code, want) in cases {
        assert_eq!(map_status(400, format!("{{\"error\":\"{code}\"}}").as_bytes()), want);
    }
    assert_eq!(map_status(403, br#"{"error":"not_permitted"}"#), Error::Denied);
    assert_eq!(map_status(429, br#"{"error":"rate_limited"}"#), Error::Unavailable, "429 rate_limited must map to Unavailable");
    assert_eq!(map_status(302, b""), Error::Protocol, "redirects are never followed");
    assert_eq!(map_status(503, b"<html>"), Error::Unavailable);
}

#[test]
fn unreachable_server_is_distinct_from_rejection() {
    let dir = std::env::temp_dir().join(format!("linchpin-auth-186-unreach-{}", std::process::id()));
    let config = linchpin_auth_client::Config {
        server: Server::parse("https://127.0.0.1:9/").expect("server"),
        trust: Default::default(),
        state_dir: dir.clone(),
        device_name: "synthetic".into(),
        bus_address: Some("unix:path=/nonexistent/linchpin-186-bus".into()),
    };
    let mut client = match linchpin_auth_client::Client::new(config) {
        Ok(client) => client,
        Err(Error::Unsupported) if !cfg!(target_os = "linux") => return,
        Err(error) => panic!("client initialization failed: {error}"),
    };
    // Storage is checked first and fails closed; no plaintext fallback is attempted.
    assert!(matches!(client.check_storage(), Err(Error::StorageUnavailable(_))));
    assert!(matches!(client.sign_out(), Err(Error::StorageUnavailable(_))));
    assert!(!dir.join("refresh").exists());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn credential_lock_serializes_holders() {
    let dir = std::env::temp_dir().join(format!("linchpin-auth-186-lock-{}", std::process::id()));
    let order = Arc::new(Mutex::new(Vec::new()));
    let first = CredentialLock::acquire(&dir).expect("first");
    let (d, o) = (dir.clone(), order.clone());
    let second = std::thread::spawn(move || {
        let _held = CredentialLock::acquire(&d).expect("second");
        o.lock().expect("order").push(2);
    });
    std::thread::sleep(Duration::from_millis(200));
    order.lock().expect("order").push(1);
    drop(first);
    second.join().expect("join");
    assert_eq!(*order.lock().expect("order"), [1, 2]);
    let _ = std::fs::remove_dir_all(dir);
}
