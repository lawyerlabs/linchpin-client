//! Loopback-only synthetic spike tests. Servers are local TcpListeners only.
//! The public API submits only bundled fixture bytes; no caller payloads.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::process::Command;
use std::thread;

use linchpin_graph_eval::spike::{SYNTHETIC_SOURCE, extract_synthetic, validate_model_output};

fn serve_once(status: u16, body: &str, extra_headers: &str) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let body = body.to_owned();
    let extra_headers = extra_headers.to_owned();
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0u8; 16384];
        let _ = stream.read(&mut buf);
        let response = format!(
            "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{extra_headers}Connection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(response.as_bytes());
    });
    addr
}

fn chat_body(candidates: &str) -> String {
    serde_json::json!({ "choices": [{ "message": { "content": candidates } }] }).to_string()
}

#[test]
fn synthetic_only_entry_point_returns_pending_with_exact_span() {
    let candidates = r#"[{"label":"SPA signed","type":"event","date":"2025-03-01","evidence":"Signed 1 March 2025"}]"#;
    let addr = serve_once(200, &chat_body(candidates), "");
    let result = extract_synthetic(addr).unwrap();
    assert_eq!(result.pending.len(), 1);
    assert_eq!(result.pending[0].date.unwrap().format("%Y-%m-%d").to_string(), "2025-03-01");
    assert_eq!(&SYNTHETIC_SOURCE.as_bytes()[result.pending[0].span.0..result.pending[0].span.1], b"Signed 1 March 2025");
    assert!(result.unknown.is_empty() && result.abstained.is_empty());
}

#[test]
fn request_contains_only_the_bundled_fixture_and_fixed_model() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let (sender, receiver) = std::sync::mpsc::channel();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(std::time::Duration::from_secs(3))).unwrap();
        let mut request = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let n = stream.read(&mut buf).unwrap();
            assert!(n > 0);
            request.extend_from_slice(&buf[..n]);
            if let Some(header_end) = request.windows(4).position(|b| b == b"\r\n\r\n") {
                let headers = std::str::from_utf8(&request[..header_end]).unwrap();
                let length: usize = headers
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length").then(|| value.trim().parse().unwrap())
                    })
                    .unwrap();
                if request.len() >= header_end + 4 + length {
                    sender.send(request[header_end + 4..header_end + 4 + length].to_vec()).unwrap();
                    break;
                }
            }
        }
        let body = chat_body("[]");
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
    });
    extract_synthetic(addr).unwrap();
    let body: serde_json::Value = serde_json::from_slice(&receiver.recv().unwrap()).unwrap();
    assert_eq!(body["model"], "glimmer-multi");
    assert!(body["messages"][0]["content"].as_str().unwrap().contains(SYNTHETIC_SOURCE));
    server.join().unwrap();
}

#[test]
fn non_loopback_refused_without_connecting() {
    let addr: SocketAddr = "93.184.216.34:80".parse().unwrap();
    assert!(extract_synthetic(addr).is_err());
}

#[test]
fn redirect_is_refused() {
    let addr = serve_once(302, "", "Location: http://127.0.0.1:1/v1/chat/completions\r\n");
    assert!(extract_synthetic(addr).is_err());
}

#[test]
fn non_2xx_refused() {
    let addr = serve_once(500, "boom", "");
    assert!(extract_synthetic(addr).is_err());
}

#[test]
fn oversized_response_is_refused() {
    let body = "x".repeat(linchpin_graph_eval::spike::MAX_RESPONSE_BYTES as usize + 1);
    let addr = serve_once(200, &body, "");
    assert!(extract_synthetic(addr).is_err());
}

#[test]
fn fabricated_evidence_and_bad_date_abstain() {
    let candidates = r#"[
        {"label":"Fake","type":"event","date":"2025-03-01","evidence":"Signed 9 March 2099"},
        {"label":"BadDate","type":"event","date":"2025-02-30","evidence":"Signed 1 March 2025"},
        {"label":"Good","type":"event","date":"2025-03-01","evidence":"Signed 1 March 2025"}
    ]"#;
    let result = validate_model_output(&chat_body(candidates)).unwrap();
    assert_eq!(result.pending.len(), 1);
    assert_eq!(result.pending[0].label, "Good");
    assert_eq!(result.abstained, vec!["Fake".to_owned(), "BadDate".to_owned()]);
}

#[test]
fn ambiguous_evidence_abstains() {
    // This phrase occurs twice in the bundled fixture.
    let candidates = r#"[{"label":"Dup","type":"event","date":"2025-03-01","evidence":"Alice Example countersigned the copy."}]"#;
    let result = validate_model_output(&chat_body(candidates)).unwrap();
    assert!(result.pending.is_empty());
    assert_eq!(result.abstained, vec!["Dup".to_owned()]);
}

#[test]
fn event_without_date_abstains() {
    let candidates = r#"[{"label":"NoDate","type":"event","evidence":"Signed 1 March 2025"}]"#;
    let result = validate_model_output(&chat_body(candidates)).unwrap();
    assert!(result.pending.is_empty());
    assert_eq!(result.abstained, vec!["NoDate".to_owned()]);
}

#[test]
fn unknown_type_preserved_separately_not_pending() {
    let candidates = r#"[{"label":"Mystery","type":"invented_type","evidence":"Signed 1 March 2025"}]"#;
    let result = validate_model_output(&chat_body(candidates)).unwrap();
    assert!(result.pending.is_empty());
    assert_eq!(result.unknown.len(), 1);
    assert_eq!(result.unknown[0].type_name, "invented_type");
    assert_eq!(&SYNTHETIC_SOURCE.as_bytes()[result.unknown[0].span.0..result.unknown[0].span.1], b"Signed 1 March 2025");
}

#[test]
fn malformed_output_abstains() {
    assert!(validate_model_output("not json").is_err());
    assert!(validate_model_output(&chat_body("not json")).is_err());
    assert!(validate_model_output(&serde_json::json!({"choices": []}).to_string()).is_err());
    assert!(
        validate_model_output(&serde_json::json!({"choices": [{"message":{"content":"[]"}}, {"message":{"content":"[]"}}]}).to_string()).is_err()
    );
    assert!(
        validate_model_output(&chat_body(r#"[{"label":"x","type":"event","date":"2025-03-01","evidence":"Signed 1 March 2025","unexpected":true}]"#))
            .is_err()
    );
}

#[test]
fn proxy_env_is_ignored_by_cli_subprocess() {
    let candidates = r#"[{"label":"SPA signed","type":"event","date":"2025-03-01","evidence":"Signed 1 March 2025"}]"#;
    let addr = serve_once(200, &chat_body(candidates), "");
    // A dead proxy: if env proxy were honoured, the request would fail.
    let output = Command::new(env!("CARGO_BIN_EXE_spike"))
        .arg(addr.to_string())
        .env("HTTP_PROXY", "http://127.0.0.1:1")
        .env("http_proxy", "http://127.0.0.1:1")
        .env("HTTPS_PROXY", "http://127.0.0.1:1")
        .env("ALL_PROXY", "http://127.0.0.1:1")
        .env("NO_PROXY", "")
        .env("no_proxy", "")
        .output()
        .unwrap();
    assert!(output.status.success(), "stderr: {}", String::from_utf8_lossy(&output.stderr));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("pending=1"), "{stdout}");
    assert!(!stdout.contains("Signed"), "CLI must not echo model/fixture text");
}

#[test]
fn cli_rejects_non_literal_and_non_loopback() {
    for arg in ["localhost:8080", "93.184.216.34:80", "not-an-address"] {
        let output = Command::new(env!("CARGO_BIN_EXE_spike")).arg(arg).output().unwrap();
        assert!(!output.status.success(), "{arg} must be refused");
    }
    let output = Command::new(env!("CARGO_BIN_EXE_spike")).output().unwrap();
    assert!(!output.status.success());
}
