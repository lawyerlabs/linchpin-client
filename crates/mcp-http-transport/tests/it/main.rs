use linchpin_mcp_client::{AuthKind, ClientError, ServerConfig, Transport};
use linchpin_mcp_http_transport::HttpTransport;
use serde_json::json;
use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;
use std::time::Duration;

/// Serves one request, records the raw request, replies with `body`.
fn fake_server(status: u16, content_type: &str, body: &str) -> (String, thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let body = body.to_string();
    let content_type = content_type.to_string();
    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        // Read headers + body: read until we have seen the header terminator
        // and consumed Content-Length bytes.
        loop {
            let n = stream.read(&mut chunk).unwrap();
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
            if let Some(pos) = find(&buf, b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&buf[..pos]);
                let len: usize = headers
                    .lines()
                    .find(|l| l.to_ascii_lowercase().starts_with("content-length:"))
                    .and_then(|l| l.split(':').nth(1))
                    .and_then(|v| v.trim().parse().ok())
                    .unwrap_or(0);
                if buf.len() >= pos + 4 + len {
                    break;
                }
            }
        }
        let request = String::from_utf8_lossy(&buf).to_string();
        let reason = if status == 200 { "OK" } else { "Error" };
        write!(
            stream,
            "HTTP/1.1 {status} {reason}\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        request
    });
    (format!("http://{addr}/mcp"), handle)
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn server(endpoint: String, auth: AuthKind, header_name: Option<&str>) -> ServerConfig {
    ServerConfig {
        id: "test".into(),
        endpoint,
        auth,
        header_name: header_name.map(str::to_string),
        timeout: Duration::from_secs(5),
        allowlist: BTreeSet::new(),
    }
}

#[test]
fn plain_json_reply_and_bearer_header() {
    let (endpoint, handle) = fake_server(
        200,
        "application/json",
        r#"{"jsonrpc":"2.0","id":1,"result":{"ok":true}}"#,
    );
    let cfg = server(endpoint, AuthKind::Bearer, None);
    let out = HttpTransport::new()
        .request(&cfg, Some("tok-123"), "initialize", json!({}))
        .unwrap();
    assert_eq!(out["result"]["ok"], json!(true));
    let req = handle.join().unwrap();
    assert!(req.contains("authorization: Bearer tok-123"), "{req}");
    assert!(req.contains("\"method\":\"initialize\""), "{req}");
}

#[test]
fn sse_reply_and_header_key() {
    let (endpoint, handle) = fake_server(
        200,
        "text/event-stream",
        "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"tools\":[]}}\n\n",
    );
    let cfg = server(endpoint, AuthKind::HeaderKey, Some("X-CanLII-Token"));
    let out = HttpTransport::new()
        .request(&cfg, Some("key-9"), "tools/list", json!({}))
        .unwrap();
    assert_eq!(out["result"]["tools"], json!([]));
    let req = handle.join().unwrap();
    assert!(req.contains("x-canlii-token: key-9"), "{req}");
}

#[test]
fn non_2xx_is_unavailable_not_a_result() {
    let (endpoint, handle) = fake_server(500, "application/json", "{}");
    let cfg = server(endpoint, AuthKind::None, None);
    let err = HttpTransport::new()
        .request(&cfg, None, "initialize", json!({}))
        .unwrap_err();
    assert!(matches!(err, ClientError::Unavailable(_)), "{err:?}");
    let _ = handle.join().unwrap();
}

#[test]
fn unparseable_body_is_unavailable() {
    let (endpoint, handle) = fake_server(200, "application/json", "not json");
    let cfg = server(endpoint, AuthKind::None, None);
    let err = HttpTransport::new()
        .request(&cfg, None, "initialize", json!({}))
        .unwrap_err();
    assert!(matches!(err, ClientError::Unavailable(_)), "{err:?}");
    let _ = handle.join().unwrap();
}
