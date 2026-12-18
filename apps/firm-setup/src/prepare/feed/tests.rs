use super::*;
use std::io::{Cursor, Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};

const DEPLOYMENT: &str = "12345678-1234-1234-1234-123456789abc";
struct Source;
impl CredentialSource for Source {
    fn load(&self, _: &str) -> Result<[u8; 32], CredentialError> {
        Ok([7; 32])
    }
}

#[test]
fn validates_origin_and_deployment() {
    assert!(HttpsReleaseFeed::new("https://example.invalid", DEPLOYMENT, Source).is_ok());
    for origin in ["http://example.invalid", "https://user@example.invalid", "https://example.invalid/path", "https://example.invalid?x=1"] {
        assert!(HttpsReleaseFeed::new(origin, DEPLOYMENT, Source).is_err());
    }
    for invalid in ["", "00000000-0000-0000-0000-000000000000", "12345678-1234-1234-1234-123456789abC"] {
        assert!(HttpsReleaseFeed::new("https://example.invalid", invalid, Source).is_err());
    }
}

#[test]
fn bounded_read_preserves_bytes_and_rejects_extra() {
    assert_eq!(read_bounded(Cursor::new([0, 255, 1]), 3).unwrap(), [0, 255, 1]);
    let mut input = Cursor::new(vec![7; 100]);
    assert_eq!(read_bounded(&mut input, 4), Err(FeedError::InvalidResponse));
    assert_eq!(input.position(), 5);
}

#[test]
fn status_failures_are_opaque_and_classified() {
    for status in [401, 403] {
        assert_eq!(classify_status(status), Err(FeedError::Denied));
    }
    for status in [429, 500, 503] {
        assert_eq!(classify_status(status), Err(FeedError::Unavailable));
    }
    for status in [204, 301, 400] {
        assert_eq!(classify_status(status), Err(FeedError::InvalidResponse));
    }
    assert_eq!(classify_status(200), Ok(()));
}

struct CountingSource(AtomicUsize);
impl CredentialSource for CountingSource {
    fn load(&self, deployment: &str) -> Result<[u8; 32], CredentialError> {
        assert_eq!(deployment, DEPLOYMENT);
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok([7; 32])
    }
}

#[test]
fn each_fetch_requests_exact_bytes_with_deployment_and_credential() {
    // Test-only loopback HTTP agent: production constructor always enforces HTTPS and public roots.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let oversized = vec![b'x'; MAX_ENVELOPE_BYTES + 1];
        for body in [b"first".as_slice(), b"second".as_slice(), oversized.as_slice()] {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(std::time::Duration::from_secs(2))).unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                let mut byte = [0];
                stream.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
            }
            let request = String::from_utf8(request).unwrap();
            assert!(request.starts_with("GET /v2/firm/release HTTP/1.1\r\n"));
            let matches_header = |name: &str, value: &str| {
                request.lines().any(|line| {
                    line.split_once(": ").is_some_and(|(actual_name, actual_value)| actual_name.eq_ignore_ascii_case(name) && actual_value == value)
                })
            };
            assert!(matches_header("X-Linchpin-Deployment", DEPLOYMENT));
            assert!(matches_header("Authorization", &format!("Bearer {}", URL_SAFE_NO_PAD.encode([7; 32]))));
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
            stream.write_all(body).unwrap();
        }
    });
    let agent = ureq::Agent::config_builder().proxy(None).max_redirects(0).timeout_global(Some(std::time::Duration::from_secs(2))).build().into();
    let feed = HttpsReleaseFeed {
        endpoint: format!("http://{address}/v2/firm/release").parse().unwrap(),
        agent,
        deployment: DEPLOYMENT.into(),
        credential: CountingSource(AtomicUsize::new(0)),
    };
    assert_eq!(feed.fetch_current().unwrap(), b"first");
    assert_eq!(feed.fetch_current().unwrap(), b"second");
    assert_eq!(feed.fetch_current(), Err(FeedError::InvalidResponse));
    assert_eq!(feed.credential.0.load(Ordering::SeqCst), 3);
    server.join().unwrap();
}

#[test]
fn production_feed_requires_bundled_roots_and_never_follows_redirects() {
    let feed = HttpsReleaseFeed::new("https://example.invalid", DEPLOYMENT, Source).unwrap();
    let config = feed.agent.config();
    assert!(config.https_only());
    assert_eq!(config.max_redirects(), 0);
    assert!(config.proxy().is_none());
    assert!(matches!(config.tls_config().root_certs(), ureq::tls::RootCerts::WebPki));
}

#[test]
fn missing_protected_credential_fails_before_network() {
    struct Missing;
    impl CredentialSource for Missing {
        fn load(&self, _: &str) -> Result<[u8; 32], CredentialError> {
            Err(CredentialError)
        }
    }
    let feed = HttpsReleaseFeed::new("https://example.invalid", DEPLOYMENT, Missing).unwrap();
    assert_eq!(feed.fetch_current(), Err(FeedError::CredentialUnavailable));
}
