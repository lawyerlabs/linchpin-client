//! The HTTPS connection to a backend in the same stack.

use linchpin_plugins_service::{
    Boundary as _, Failure,
    runtime::{Config, Runtime},
};
use rustls::{ServerConfig, ServerConnection, StreamOwned, pki_types::PrivateKeyDer};
use serde_json::json;
use std::{
    io::{Read as _, Write as _},
    net::TcpListener,
    path::Path,
    sync::Arc,
};

const PACKAGE: &str = "firm.canlii";

/// Starts a backend that answers each health check. The result is its port and its certificate.
fn backend() -> (u16, String) {
    let rcgen::CertifiedKey { cert, signing_key } = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let config = ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert.der().clone()], PrivateKeyDer::Pkcs8(signing_key.serialize_der().into()))
        .unwrap();
    let config = Arc::new(config);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut tls = StreamOwned::new(ServerConnection::new(config.clone()).unwrap(), stream);
            // A client that refuses the certificate sends no request.
            if tls.read(&mut [0; 4096]).is_ok_and(|length| length > 0) {
                let _ = tls.write_all(b"HTTP/1.1 204 No Content\r\nconnection: close\r\n\r\n");
                tls.conn.send_close_notify();
                let _ = tls.flush();
            }
        }
    });
    (port, cert.pem())
}

fn runtime(folder: &Path, port: u16, ca_file: Option<&str>) -> Result<Runtime, Failure> {
    let path = |name: &str| folder.join(name).to_str().unwrap().to_owned();
    for (name, value) in [("management", "a"), ("staff", "b"), ("token", "c")] {
        std::fs::write(path(name), value.repeat(64)).unwrap();
    }
    let mut backend = json!({"destination": format!("https://localhost:{port}/v2/action"), "credential_file": path("token")});
    if let Some(name) = ca_file {
        backend["ca_file"] = path(name).into();
    }
    let config = json!({
        "listen": "127.0.0.2:8784", "database": path("db"), "auth_origin": "https://auth.example.test",
        "auth_installation_id": format!("lpa_{}", "0".repeat(32)), "product_installation_id": format!("lps_{}", "0".repeat(32)),
        "management_credential_file": path("management"), "staff_credential_file": path("staff"),
        "deployment_id": "33333333-3333-4333-8333-333333333333", "receipt_file": path("receipt"), "receipt_keys": {},
        "backends": {PACKAGE: backend}
    });
    std::fs::write(path("config"), config.to_string()).unwrap();
    Config::read(&folder.join("config")).and_then(Runtime::new)
}

#[test]
fn a_backend_is_trusted_only_through_its_own_ca() {
    let folder = tempfile::tempdir().unwrap();
    let (port, certificate) = backend();
    let (_, other) = backend();
    std::fs::write(folder.path().join("ca.pem"), certificate).unwrap();
    std::fs::write(folder.path().join("other.pem"), other).unwrap();
    assert_eq!(runtime(folder.path(), port, Some("ca.pem")).unwrap().healthy(PACKAGE), Ok(()));
    assert_eq!(runtime(folder.path(), port, Some("other.pem")).unwrap().healthy(PACKAGE), Err(Failure::Unavailable));
    assert_eq!(runtime(folder.path(), port, None).unwrap().healthy(PACKAGE), Err(Failure::Unavailable));
}

#[test]
fn a_ca_file_without_certificates_stops_the_start() {
    let folder = tempfile::tempdir().unwrap();
    let key = "-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n";
    for text in ["", "no certificate", key] {
        std::fs::write(folder.path().join("ca.pem"), text).unwrap();
        assert!(runtime(folder.path(), 1, Some("ca.pem")).is_err(), "{text}");
    }
    assert!(runtime(folder.path(), 1, Some("absent.pem")).is_err());
}

#[test]
fn hosted_legalx_has_one_destination_and_no_mount_or_backend_override() {
    let dir = tempfile::tempdir().unwrap();
    let legacy = runtime(dir.path(), 1, None).unwrap();
    assert_eq!(legacy.destination("firm.legalx"), None);
    let path = dir.path().join("config");
    let mut config: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    config["hosted_legalx"] = json!(true);
    let load = |value| Runtime::new(serde_json::from_value(value).unwrap());
    let hosted = load(config.clone()).unwrap();
    let url = "https://plugins.linchpinpractice.com/legalx/v2/action";
    assert_eq!(hosted.destination("firm.legalx"), Some(url));
    assert_eq!(hosted.post("firm.legalx", b""), Err(Failure::NotReady));
    config["key_mounts"] = json!({"firm.legalx":"/tmp/key"});
    assert!(matches!(load(config.clone()), Err(Failure::Invalid)));
    config["key_mounts"] = json!({});
    config["backends"]["firm.legalx"] = config["backends"][PACKAGE].clone();
    assert!(matches!(load(config.clone()), Err(Failure::Invalid)));
    config["hosted_legalx"] = json!(false);
    config["backends"]["firm.legalx"]["destination"] = json!(url);
    assert!(matches!(load(config), Err(Failure::Invalid)));
}
