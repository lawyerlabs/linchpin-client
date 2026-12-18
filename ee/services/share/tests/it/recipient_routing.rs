//! Recipient-only routing is exercised in process with synthetic shares and viewer files.

use super::*;
use linchpin_share_server::config::parse_args;
use linchpin_share_server::http::{CSP, VIEWER_BOOT_JS, VIEWER_MODULE_JS, VIEWER_MODULE_WASM, VIEWER_STYLE_CSS, recipient_router_with};
use linchpin_share_server::viewer::ViewerFiles;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[test]
fn recipient_listener_requires_distinct_concrete_address_and_loopback_native() {
    let args = |native: &str, extra: &[&str]| {
        ["serve", "--db", "d", "--blobs", "b", "--listen", native, "--viewer-dir", "v", "--public-url", "https://share.example.test"]
            .into_iter()
            .chain(extra.iter().copied())
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert!(parse_args(args("0.0.0.0:8080", &[])).is_ok());
    assert!(parse_args(args("127.0.0.1:8080", &["--recipient-listen", "127.0.0.1:8081"])).is_ok());
    for (native, extra) in [
        ("0.0.0.0:8080", vec!["--recipient-listen", "127.0.0.1:8081"]),
        ("127.0.0.1:8080", vec!["--recipient-listen", "0.0.0.0:8081"]),
        ("127.0.0.1:8080", vec!["--recipient-listen", "[::]:8081"]),
        ("127.0.0.1:8080", vec!["--recipient-listen", "127.0.0.1:8080"]),
        ("127.0.0.1:8080", vec!["--recipient-listen", "localhost:8081"]),
        ("127.0.0.1:8080", vec!["--recipient-listen", "127.0.0.1:0"]),
        ("127.0.0.1:8080", vec!["--recipient-listen", "127.0.0.1:8081", "--recipient-listen", "127.0.0.1:8082"]),
    ] {
        assert!(parse_args(args(native, &extra)).is_err(), "{native} {extra:?}");
    }
}

#[tokio::test]
async fn failed_recipient_bind_releases_native_socket() {
    let occupied = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let native = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let native_addr = native.local_addr().unwrap();
    drop(native);
    assert!(linchpin_share_server::http::bind_listeners(native_addr, Some(occupied.local_addr().unwrap())).await.is_err());
    assert!(tokio::net::TcpListener::bind(native_addr).await.is_ok());
}

#[tokio::test]
async fn separate_listener_exposes_only_recipient_routes_over_tcp() {
    let h = harness();
    let native = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let recipient = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let native_addr = native.local_addr().unwrap();
    let recipient_addr = recipient.local_addr().unwrap();
    let task = tokio::spawn(linchpin_share_server::http::serve_with_recipient(h.store.clone(), Network::default(), native, Some(recipient)));
    async fn status(addr: std::net::SocketAddr, method: &str, path: &str) -> String {
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        stream
            .write_all(format!("{method} {path} HTTP/1.1\r\nHost: test\r\nConnection: close\r\nContent-Length: 0\r\n\r\n").as_bytes())
            .await
            .unwrap();
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).await.unwrap();
        String::from_utf8_lossy(&bytes).lines().next().unwrap_or_default().to_owned()
    }
    assert!(status(native_addr, "POST", route::ENROL).await.contains(" 400 "));
    assert!(status(recipient_addr, "POST", route::ENROL).await.contains(" 404 "));
    assert!(status(recipient_addr, "GET", VIEWER_BOOT_JS).await.contains(" 200 "));
    task.abort();
}

#[tokio::test]
async fn recipient_router_dispatches_only_the_public_surface() {
    let h = harness();
    let d = new_device(&h).await;
    let s = Sample::small();
    publish(&h, &d, &s).await;
    let files = ViewerFiles { js: "export default function init() {}".into(), wasm: b"synthetic wasm".as_slice().into() };
    let app = recipient_router_with(h.store.clone(), Network { viewer: Some(Arc::new(files)), ..Network::default() });

    for path in [&route::viewer(&s.id), VIEWER_BOOT_JS, VIEWER_STYLE_CSS, VIEWER_MODULE_JS, VIEWER_MODULE_WASM] {
        let get = call(&app, "GET", path, &[], Vec::new()).await;
        let head = call(&app, "HEAD", path, &[], Vec::new()).await;
        assert_eq!(get.status, StatusCode::OK, "GET {path}");
        assert_eq!(head.status, get.status, "HEAD {path}");
        assert!(head.body.is_empty(), "HEAD {path}");
        assert_eq!(get.headers["content-security-policy"], CSP);
    }
    let info = post_json(&app, &route::info(&s.id), None, &json!({"link_proof": s.create.link_proof})).await;
    assert_eq!(info.status, StatusCode::OK);
    let claim = post_json(&app, &route::claim(&s.id), None, &json!({"link_proof": s.create.link_proof, "open_proof": s.create.open_proof})).await;
    assert_eq!(claim.status, StatusCode::OK);
    let auth = vec![("authorization", format!("Claim {}", claim.json()["claim_token"].as_str().unwrap()))];
    let object = call(&app, "GET", &route::object(&s.id, 0), &auth, Vec::new()).await;
    assert_eq!(object.status, StatusCode::OK);
    assert_eq!(object.body, object_bytes(&s, 0));
    let head = call(&app, "HEAD", &route::object(&s.id, 0), &auth, Vec::new()).await;
    assert_eq!(head.status, StatusCode::OK);
    assert!(head.body.is_empty());
    assert_eq!(call(&app, "POST", &route::complete(&s.id), &auth, Vec::new()).await.status, StatusCode::NO_CONTENT);

    for (method, path) in [
        ("POST", route::ENROL),
        ("POST", route::REFRESH),
        ("GET", route::SHARES),
        ("POST", route::SHARES),
        ("DELETE", "/api/v1/shares/example"),
        ("PUT", "/api/v1/shares/example/objects/0/parts/0"),
        ("POST", "/api/v1/shares/example/commit"),
        ("GET", "/staff/v1/shares"),
        ("GET", "/manage/v1/plan"),
        ("GET", "/manage/v1/senders"),
        ("GET", "/internal/health"),
        ("POST", VIEWER_BOOT_JS),
        ("GET", "/v1/shares/example/info"),
        ("HEAD", "/v1/shares/example/claim"),
    ] {
        let res = call(&app, method, path, &[], Vec::new()).await;
        assert_eq!(res.status, StatusCode::NOT_FOUND, "{method} {path}");
        assert_eq!(res.headers["content-security-policy"], CSP);
    }
}
