//! HTTPS transport for enrolment. The origin is supplied by the owner.

use super::{ENROL_PATH, MAX_RESPONSE_BYTES, Response, Transport, TransportError};
use std::io::Read;
use std::time::Duration;

// ureq-proto logs raw wire bytes at trace. This must stay compiled out even
// if a caller installs a process-wide trace logger.
const _: () = assert!((log::STATIC_MAX_LEVEL as usize) <= (log::LevelFilter::Debug as usize));

/// Posts enrolment requests to one validated HTTPS origin.
pub struct HttpsTransport {
    endpoint: ureq::http::Uri,
    agent: ureq::Agent,
}

impl HttpsTransport {
    /// Reject anything other than an HTTPS origin, optionally ending in `/`.
    pub fn new(origin: &str) -> Result<Self, TransportError> {
        let (endpoint, agent) = trusted_https(origin, ENROL_PATH)?;
        Ok(Self { endpoint, agent })
    }
}

/// Shared origin validation and fixed public-root HTTPS policy.
pub(crate) fn trusted_https(origin: &str, path: &str) -> Result<(ureq::http::Uri, ureq::Agent), TransportError> {
    use ureq::http::uri::Scheme;

    let uri = origin.parse::<ureq::http::Uri>().map_err(|_| TransportError)?;
    if uri.scheme() != Some(&Scheme::HTTPS) || uri.path() != "/" || uri.query().is_some() {
        return Err(TransportError);
    }
    let authority = uri.authority().filter(|value| !value.as_str().contains('@')).ok_or(TransportError)?;
    let host = authority.host();
    let port = authority.as_str().strip_prefix(host).ok_or(TransportError)?;
    if host.is_empty()
        || (!port.is_empty() && port.strip_prefix(':').and_then(|value| value.parse::<u16>().ok()).filter(|value| *value != 0).is_none())
    {
        return Err(TransportError);
    }
    if origin.strip_suffix('/').unwrap_or(origin) != format!("https://{authority}") {
        return Err(TransportError);
    }
    let endpoint =
        ureq::http::Uri::builder().scheme(Scheme::HTTPS).authority(authority.clone()).path_and_query(path).build().map_err(|_| TransportError)?;
    // Platform trust on Unix can be overridden with SSL_CERT_FILE/DIR.
    // Use the bundled public roots instead, independent of process environment.
    let tls = ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::WebPki).build();
    let agent = ureq::Agent::config_builder()
        .https_only(true)
        .proxy(None)
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .tls_config(tls)
        .build()
        .into();
    Ok((endpoint, agent))
}

impl Transport for HttpsTransport {
    fn post_enrol(&self, body: &[u8], max_response_bytes: usize) -> Result<Response, TransportError> {
        let mut response =
            self.agent.post(self.endpoint.clone()).header("Content-Type", "application/json").send(body).map_err(|_| TransportError)?;
        let status = response.status().as_u16();
        if (300..400).contains(&status) {
            return Err(TransportError);
        }
        let body = read_bounded(response.body_mut().as_reader(), max_response_bytes.min(MAX_RESPONSE_BYTES))?;
        Ok(Response { status, body })
    }
}

fn read_bounded(reader: impl Read, limit: usize) -> Result<Vec<u8>, TransportError> {
    let mut body = Vec::new();
    reader.take(limit as u64 + 1).read_to_end(&mut body).map_err(|_| TransportError)?;
    if body.len() > limit {
        return Err(TransportError);
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};

    #[test]
    fn trace_logger_cannot_capture_post_bodies_or_bearer_headers() {
        use std::sync::atomic::{AtomicBool, Ordering};

        struct Capture;
        static LEAKED: AtomicBool = AtomicBool::new(false);
        const SYNTHETIC: &str = "synthetic-private-test-marker";
        impl log::Log for Capture {
            fn enabled(&self, _: &log::Metadata<'_>) -> bool {
                true
            }
            fn log(&self, record: &log::Record<'_>) {
                if record.target().starts_with("ureq") && (record.level() == log::Level::Trace || record.args().to_string().contains(SYNTHETIC)) {
                    LEAKED.store(true, Ordering::Relaxed);
                }
            }
            fn flush(&self) {}
        }
        log::set_logger(&Capture).unwrap();
        log::set_max_level(log::LevelFilter::Trace);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint: ureq::http::Uri = format!("http://{}/", listener.local_addr().unwrap()).parse().unwrap();
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                let mut headers = Vec::new();
                while !headers.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    stream.read_exact(&mut byte).unwrap();
                    headers.push(byte[0]);
                }
                if headers.starts_with(b"POST ") {
                    let mut body = [0; SYNTHETIC.len()];
                    stream.read_exact(&mut body).unwrap();
                }
                stream.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n").unwrap();
            }
        });
        // Test-only loopback below TLS; ureq uses the same request encoder.
        let agent: ureq::Agent = ureq::Agent::config_builder().proxy(None).timeout_global(Some(Duration::from_secs(2))).build().into();
        let transport = HttpsTransport { endpoint: endpoint.clone(), agent: agent.clone() };
        assert_eq!(transport.post_enrol(SYNTHETIC.as_bytes(), 16).ok().unwrap().status, 204);
        assert_eq!(agent.get(endpoint).header("Authorization", format!("Bearer {SYNTHETIC}")).call().unwrap().status(), 204);
        server.join().unwrap();
        assert!(!LEAKED.load(Ordering::Relaxed));
    }

    #[test]
    fn accepts_only_https_origins() {
        for origin in ["https://example.invalid", "https://example.invalid/", "https://[::1]:443"] {
            assert!(HttpsTransport::new(origin).is_ok(), "{origin}");
        }
        for origin in [
            "http://example.invalid",
            "https://example.invalid/path",
            "https://example.invalid?x=1",
            "https://example.invalid#fragment",
            "https://user@example.invalid",
            "https://example.invalid//",
            "https://example.invalid/?",
            "https://example.invalid/#",
            "https://example.invalid:bad",
        ] {
            assert!(HttpsTransport::new(origin).is_err(), "{origin}");
        }
    }

    #[test]
    fn reads_at_most_the_limit_plus_one_byte_and_rejects_oversize() {
        let mut input = Cursor::new(vec![7; 100]);
        assert!(read_bounded(&mut input, 4).is_err());
        assert!(input.position() <= 5);
        assert_eq!(read_bounded(&mut Cursor::new(vec![1, 2]), 2).ok(), Some(vec![1, 2]));
        assert!(read_bounded(&mut Cursor::new(vec![1]), 0).is_err());
    }

    #[test]
    fn endpoint_is_fixed_to_enrol_path() {
        let client = HttpsTransport::new("https://example.invalid:443").ok().unwrap();
        assert_eq!(client.endpoint.path(), ENROL_PATH);
        assert!(client.endpoint.query().is_none());
    }
}
