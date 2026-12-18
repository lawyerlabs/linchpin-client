//! Private full-router listener. Handshakes are bounded and concurrent so a
//! silent local peer cannot block every other client.
use std::{
    io,
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use axum::serve::Listener;
use rustls_pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime, pem::PemObject};
use tokio::{
    net::{TcpListener, TcpStream},
    task::JoinSet,
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        RootCertStore, ServerConfig,
        client::{WebPkiServerVerifier, danger::ServerCertVerifier},
    },
    server::TlsStream,
};

pub fn load(paths: &linchpin_auth_server::config::PrivateTls, bind_ip: IpAddr) -> Result<TlsAcceptor, &'static str> {
    let certificates = CertificateDer::pem_file_iter(&paths.certificate)
        .map_err(|_| "cannot read private TLS certificate")?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "invalid private TLS certificate")?;
    let key = PrivateKeyDer::from_pem_file(&paths.key).map_err(|_| "cannot read private TLS key")?;
    let (leaf, intermediates) = certificates.split_first().ok_or("missing private TLS leaf certificate")?;
    let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
    let mut roots = RootCertStore::empty();
    for certificate in CertificateDer::pem_file_iter(&paths.ca).map_err(|_| "cannot read private TLS CA")? {
        roots.add(certificate.map_err(|_| "invalid private TLS CA certificate")?).map_err(|_| "invalid private TLS CA certificate")?;
    }
    let verifier =
        WebPkiServerVerifier::builder_with_provider(Arc::new(roots), Arc::clone(&provider)).build().map_err(|_| "invalid private TLS CA bundle")?;
    verifier
        .verify_server_cert(leaf, intermediates, &ServerName::IpAddress(bind_ip.into()), &[], UnixTime::now())
        .map_err(|_| "private TLS certificate is not valid for the bind IP and configured CA")?;
    let config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|_| "cannot configure private TLS")?
        .with_no_client_auth()
        .with_single_cert(certificates, key)
        .map_err(|_| "invalid private TLS certificate or key")?;
    Ok(TlsAcceptor::from(Arc::new(config)))
}

pub struct PrivateListener {
    listener: TcpListener,
    acceptor: TlsAcceptor,
    handshakes: JoinSet<Option<(TlsStream<TcpStream>, SocketAddr)>>,
    failed: tokio::sync::watch::Sender<bool>,
}

impl PrivateListener {
    pub fn new(listener: TcpListener, acceptor: TlsAcceptor, failed: tokio::sync::watch::Sender<bool>) -> Self {
        Self { listener, acceptor, handshakes: JoinSet::new(), failed }
    }
}

#[derive(Clone)]
pub struct PrivateAddress(pub SocketAddr);

impl axum::extract::connect_info::Connected<axum::serve::IncomingStream<'_, PrivateListener>> for PrivateAddress {
    fn connect_info(stream: axum::serve::IncomingStream<'_, PrivateListener>) -> Self {
        Self(*stream.remote_addr())
    }
}

pub async fn connect_info(mut request: axum::extract::Request, next: axum::middleware::Next) -> axum::response::Response {
    if let Some(axum::extract::ConnectInfo(address)) = request.extensions().get::<axum::extract::ConnectInfo<PrivateAddress>>() {
        let address = address.0;
        request.extensions_mut().insert(axum::extract::ConnectInfo(address));
    }
    next.run(request).await
}

impl Listener for PrivateListener {
    type Io = TlsStream<TcpStream>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            tokio::select! {
                accepted = self.listener.accept(), if self.handshakes.len() < 128 => match accepted {
                    Ok((stream, address)) => {
                        let acceptor = self.acceptor.clone();
                        self.handshakes.spawn(async move {
                            let stream = tokio::time::timeout(Duration::from_secs(10), acceptor.accept(stream)).await.ok()?.ok()?;
                            Some((stream, address))
                        });
                    }
                    Err(error) if matches!(error.kind(), io::ErrorKind::ConnectionAborted | io::ErrorKind::ConnectionReset | io::ErrorKind::Interrupted) => {},
                    Err(_) => {
                        let _ = self.failed.send(true);
                        return std::future::pending().await;
                    },
                },
                result = self.handshakes.join_next(), if !self.handshakes.is_empty() => {
                    if let Some(Ok(Some(connection))) = result { return connection; }
                }
            }
        }
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        self.listener.local_addr()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio_rustls::rustls::ClientConfig;

    #[tokio::test]
    async fn private_listener_requires_tls_and_correct_trust_and_preserves_peer() {
        let dir = tempfile::tempdir().unwrap();
        let cert = dir.path().join("cert.pem");
        let key = dir.path().join("key.pem");
        let output = std::process::Command::new("openssl")
            .args([
                "req",
                "-x509",
                "-newkey",
                "rsa:2048",
                "-nodes",
                "-days",
                "1",
                "-subj",
                "/CN=synthetic",
                "-addext",
                "subjectAltName=IP:127.0.0.1",
                "-addext",
                "basicConstraints=critical,CA:FALSE",
                "-keyout",
            ])
            .arg(&key)
            .arg("-out")
            .arg(&cert)
            .output()
            .unwrap();
        assert!(output.status.success());
        let paths = linchpin_auth_server::config::PrivateTls {
            certificate: cert.to_str().unwrap().into(),
            ca: cert.to_str().unwrap().into(),
            key: key.to_str().unwrap().into(),
        };
        assert!(load(&paths, "127.0.0.2".parse().unwrap()).is_err());
        let acceptor = load(&paths, IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (failed, _) = tokio::sync::watch::channel(false);
        let routes = axum::Router::new()
            .route(
                "/",
                axum::routing::get(|axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<SocketAddr>| async move { peer.ip().to_string() }),
            )
            .layer(axum::middleware::from_fn(connect_info));
        let server = tokio::spawn(async move {
            axum::serve(PrivateListener::new(listener, acceptor, failed), routes.into_make_service_with_connect_info::<PrivateAddress>())
                .await
                .unwrap()
        });

        let mut plain = TcpStream::connect(address).await.unwrap();
        plain.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n").await.unwrap();
        let mut bytes = [0; 128];
        let read = tokio::time::timeout(Duration::from_secs(3), plain.read(&mut bytes)).await.unwrap();
        assert!(!matches!(read, Ok(n) if n > 0 && bytes[..n].starts_with(b"HTTP/")));

        let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
        let client = |roots| {
            ClientConfig::builder_with_provider(provider.clone())
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_root_certificates(roots)
                .with_no_client_auth()
        };
        let name = rustls_pki_types::ServerName::try_from("127.0.0.1").unwrap().to_owned();
        let bad = tokio_rustls::TlsConnector::from(Arc::new(client(RootCertStore::empty())));
        assert!(bad.connect(name.clone(), TcpStream::connect(address).await.unwrap()).await.is_err());
        let mut roots = RootCertStore::empty();
        roots.add(CertificateDer::from_pem_file(&cert).unwrap()).unwrap();
        let good = tokio_rustls::TlsConnector::from(Arc::new(client(roots)));
        let wrong_name = rustls_pki_types::ServerName::try_from("wrong.example.invalid").unwrap().to_owned();
        assert!(good.connect(wrong_name, TcpStream::connect(address).await.unwrap()).await.is_err());
        let mut stream = good.connect(name, TcpStream::connect(address).await.unwrap()).await.unwrap();
        stream.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").await.unwrap();
        let mut response = Vec::new();
        let _ = stream.read_to_end(&mut response).await;
        let response = String::from_utf8(response).unwrap();
        assert!(response.contains("200 OK") && response.contains("127.0.0.1"));
        server.abort();
    }

    #[test]
    fn rejects_unreadable_and_invalid_material() {
        let dir = tempfile::tempdir().unwrap();
        let cert = dir.path().join("cert");
        let key = dir.path().join("key");
        let paths = linchpin_auth_server::config::PrivateTls {
            certificate: cert.to_str().unwrap().into(),
            ca: cert.to_str().unwrap().into(),
            key: key.to_str().unwrap().into(),
        };
        let ip = std::net::Ipv4Addr::LOCALHOST.into();
        assert!(load(&paths, ip).is_err());
        std::fs::write(cert, "invalid").unwrap();
        std::fs::write(key, "invalid").unwrap();
        assert!(load(&paths, ip).is_err());
    }
}
