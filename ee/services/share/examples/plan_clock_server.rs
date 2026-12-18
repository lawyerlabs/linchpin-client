//! Local synthetic acceptance server with a file-driven service clock.

use linchpin_share_server::{
    clock::Clock,
    config::{Limits, parse_args},
    http::{Network, serve},
    plan_management,
    store::Store,
    viewer::ViewerFiles,
};
use std::{path::PathBuf, sync::Arc};

struct FileClock(PathBuf);

impl Clock for FileClock {
    fn now(&self) -> i64 {
        std::fs::read_to_string(&self.0).ok().and_then(|text| text.trim().parse().ok()).unwrap_or(0)
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::var_os("LINCHPIN_SYNTHETIC_CLOCK").ok_or("missing synthetic clock")?;
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|arg| arg == "admin") {
        let (db, command) = linchpin_share_server::cli::parse_admin(&args[1..]).map_err(std::io::Error::other)?;
        let store = Store::open_database(db.as_deref().ok_or("missing database")?, Arc::new(FileClock(path.into())))
            .map_err(|error| std::io::Error::other(format!("store: {error:?}")))?;
        linchpin_share_server::cli::run_admin(&store, &command, &mut std::io::stdout()).map_err(std::io::Error::other)?;
        return Ok(());
    }
    let config = parse_args(args).map_err(std::io::Error::other)?;
    let store = Store::open(&config.db, &config.blobs, Arc::new(FileClock(path.into())), Limits::default())
        .map_err(|error| std::io::Error::other(format!("store: {error:?}")))?;
    let store = linchpin_share_server::config::bind_plan(store, config.plan_config.as_deref().ok_or("missing plan config")?)
        .map_err(std::io::Error::other)?;
    let (private, router) = plan_management::listener(store.clone(), config.plan_management_config.as_deref().ok_or("missing management config")?)
        .await
        .map_err(std::io::Error::other)?;
    let viewer = ViewerFiles::load(&config.viewer_dir)?;
    let listener = tokio::net::TcpListener::bind(config.listen).await?;
    let network = Network { trusted_proxies: config.trusted_proxies, viewer: Some(Arc::new(viewer)) };
    tokio::try_join!(serve(store, network, listener), axum::serve(private, router).into_future())?;
    Ok(())
}
