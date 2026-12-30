use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use linchpin_draft_service::apply_child::{ApplyRunner, CHILD_ARG, check_descriptors, child_main};
use linchpin_draft_service::config::Config;
use linchpin_draft_service::http::{Service, log_panics_without_text, routes};
use linchpin_draft_service::store::Store;

const PURGE_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

fn main() -> ExitCode {
    // First of all: the child must not have the threads, files or settings of the service.
    if std::env::args_os().nth(1).is_some_and(|argument| argument == CHILD_ARG) {
        return child_main();
    }
    if check_descriptors().is_err() {
        eprintln!(
            "Draft service: the program that started this service left a file open. Apply does not run until you start the service without it."
        );
    }
    serve()
}

#[tokio::main]
async fn serve() -> ExitCode {
    log_panics_without_text();
    let Some(path) = std::env::args_os().nth(1) else {
        eprintln!("Usage: linchpin-draft-service <config.json>");
        return ExitCode::FAILURE;
    };
    if let Err(error) = run(Path::new(&path)).await {
        eprintln!("Draft service stopped: {error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

async fn run(path: &Path) -> Result<(), String> {
    let config = Config::read(path).map_err(|e| e.to_string())?;
    let auth = config.auth().map_err(|e| e.to_string())?;
    let plugins = config.plugins().map_err(|e| e.to_string())?;
    let keys = config.template_keys().map_err(|e| e.to_string())?;
    let assistant = config.template_assistant().map_err(|e| e.to_string())?;
    // Takes the state lock and does the first purge.
    let store = Store::open(&config.state_dir).map_err(|e| format!("store: {e}"))?;
    let apply = ApplyRunner::current().map_err(|_| "the program path is not known".to_owned())?;
    let mut service = Service::new(store, auth, plugins, config.product_installation_id.clone(), apply).with_template_keys(keys);
    if let Some(assistant) = assistant {
        service = service.with_template_assistant(assistant);
    }
    let service = Arc::new(service);
    let listener = tokio::net::TcpListener::bind(config.listen).await.map_err(|_| "the listen address is not available".to_owned())?;
    let purger = service.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(PURGE_EVERY).await;
            let service = purger.clone();
            // A panic in one pass is logged by the panic hook and does not stop the next pass.
            let _ = tokio::task::spawn_blocking(move || service.purge()).await;
        }
    });
    axum::serve(listener, routes(service)).await.map_err(|_| "the listener failed".to_owned())
}
