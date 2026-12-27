//! Serves the live catalog of the shared parts to this computer only. Run it with `scripts/catalog.sh`.
use std::net::{Ipv4Addr, SocketAddr};

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let port = std::env::args().nth(1).and_then(|port| port.parse().ok()).unwrap_or(4173);
    let listener = tokio::net::TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port))).await?;
    println!("Catalog: http://{}", listener.local_addr()?);
    axum::serve(listener, linchpin_app::router::catalog::routes()).await
}
