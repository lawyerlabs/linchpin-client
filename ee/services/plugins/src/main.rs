use linchpin_plugins_service::{
    Service, routes,
    runtime::{Config, Runtime, lock_state},
};
use std::{path::Path, sync::Arc};

#[tokio::main]
async fn main() -> std::process::ExitCode {
    let Some(path) = std::env::args_os().nth(1) else {
        eprintln!("Usage: linchpin-plugins-service <config.json>");
        return std::process::ExitCode::FAILURE;
    };
    if run(Path::new(&path)).await.is_err() {
        eprintln!("Plugins service could not start or listen");
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}

async fn run(path: &Path) -> Result<(), ()> {
    let config = Config::read(path).map_err(|_| ())?;
    let addr = config.listen;
    let database = config.database.clone();
    let mount = config.canlii_key_mount.clone();
    let runtime = Runtime::new(config).map_err(|_| ())?;
    let _state_lock = lock_state(&database, mount.as_deref()).map_err(|_| ())?;
    let service = Arc::new(
        match mount {
            Some(mount) => Service::open_with_mount(&database, runtime, &mount),
            None => Service::open(&database, runtime),
        }
        .map_err(|_| ())?,
    );
    let listener = tokio::net::TcpListener::bind(addr).await.map_err(|_| ())?;
    axum::serve(listener, routes(service)).await.map_err(|_| ())
}
