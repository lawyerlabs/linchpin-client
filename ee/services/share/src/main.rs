//! `share-server`: the LinchpinShare service (`serve`) and the firm admin commands (`admin`).

use futures_util::FutureExt;
use linchpin_share_server::cli::{AdminCommand, parse_admin, run_admin};
use linchpin_share_server::clock::SystemClock;
use linchpin_share_server::config::{Config, Limits, USAGE, parse_args};
use linchpin_share_server::http::{Network, serve_with_recipient};
use linchpin_share_server::store::Store;
use linchpin_share_server::viewer::ViewerFiles;
use std::io::Write;
use std::process::ExitCode;
use std::sync::Arc;

/// Writes log lines to stderr. The service logs only route templates, status and sizes.
struct StderrLogger;

impl log::Log for StderrLogger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() <= log::Level::Info
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            let _ = writeln!(std::io::stderr(), "{} {}", record.level(), record.args());
        }
    }

    fn flush(&self) {}
}

static LOGGER: StderrLogger = StderrLogger;

fn usage_error(message: &str) -> ExitCode {
    let _ = writeln!(std::io::stderr(), "{message}");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let _ = log::set_logger(&LOGGER);
    log::set_max_level(log::LevelFilter::Info);
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("admin") => admin(&args[1..]),
        Some("serve") => match parse_args(args) {
            Ok(config) => start(config),
            Err(message) => usage_error(&message),
        },
        _ => usage_error(USAGE),
    }
}

fn admin(args: &[String]) -> ExitCode {
    let (db, command) = match parse_admin(args) {
        Ok(parsed) => parsed,
        Err(message) => return usage_error(&message),
    };
    let mut out = std::io::stdout().lock();
    let result = match (db, &command) {
        (_, AdminCommand::Help) | (None, _) => run_admin_help(&mut out),
        (Some(db), command) => Store::open_database(&db, Arc::new(SystemClock))
            .map_err(|e| format!("cannot open the database: {:?}", e.0))
            .and_then(|store| run_admin(&store, command, &mut out)),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            let _ = writeln!(std::io::stderr(), "error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run_admin_help(out: &mut dyn Write) -> Result<(), String> {
    writeln!(out, "{}", linchpin_share_server::cli::ADMIN_USAGE).map_err(|e| format!("cannot write output: {}", e.kind()))
}

fn start(config: Config) -> ExitCode {
    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(_) => return ExitCode::FAILURE,
    };
    match runtime.block_on(run(config)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            let _ = writeln!(std::io::stderr(), "{message}");
            ExitCode::FAILURE
        }
    }
}

fn open_store(config: &Config) -> Result<Store, String> {
    let store =
        Store::open(&config.db, &config.blobs, Arc::new(SystemClock), Limits::default()).map_err(|e| format!("cannot open storage: {:?}", e.0))?;
    Ok(match &config.plan_config {
        Some(path) => match linchpin_share_server::config::bind_plan(store.clone(), path) {
            Ok(bound) => bound,
            Err(message) => {
                log::error!("{message}; new publication is unavailable");
                store
            }
        },
        None => store,
    })
}

async fn run(config: Config) -> Result<(), String> {
    let store = open_store(&config)?;
    let management = match &config.plan_management_config {
        Some(path) => match linchpin_share_server::plan_management::listener(store.clone(), path).await {
            Ok(listener) => Some(listener),
            Err(message) => {
                log::error!("{message}; private plan management is unavailable");
                None
            }
        },
        None => None,
    };
    // Spec §10.2: the service refuses to start the public surface without the viewer module.
    let viewer = ViewerFiles::load(&config.viewer_dir).map_err(|e| format!("cannot load the viewer module: {e}"))?;
    let verification = match linchpin_share_server::verification::Context::for_running(&config.public_url, &viewer) {
        Ok(context) => Some(context),
        Err(_) => {
            log::warn!("cannot establish verification context; synthetic verification is unavailable");
            None
        }
    };
    let senders = match &config.sender_management_config {
        Some(path) => match linchpin_share_server::sender_management::listener(store.clone(), path, verification).await {
            Ok(listener) => Some(listener),
            Err(message) => {
                log::error!("{message}; private sender management is unavailable");
                None
            }
        },
        None => None,
    };
    let staff = match &config.staff_config {
        Some(path) => Some(
            linchpin_share_server::staff_shares::listener(store.clone(), path)
                .await
                .map_err(|message| format!("{message}; private staff shares are unavailable"))?,
        ),
        None => None,
    };
    let (listener, recipient) = linchpin_share_server::http::bind_listeners(config.listen, config.recipient_listen)
        .await
        .map_err(|e| format!("cannot bind HTTP listeners: {}", e.kind()))?;
    log::info!("listening on {}", config.listen);
    if let Some(addr) = config.recipient_listen {
        log::info!("recipient listener on {addr}");
    }
    let network = Network { trusted_proxies: config.trusted_proxies, viewer: Some(Arc::new(viewer)) };
    let mut tasks = Vec::new();
    if let Some((private, router)) = management {
        tasks.push(async move { axum::serve(private, router).with_graceful_shutdown(linchpin_share_server::http::shutdown()).await }.boxed());
    }
    if let Some((private, router)) = senders {
        tasks.push(async move { axum::serve(private, router).with_graceful_shutdown(linchpin_share_server::http::shutdown()).await }.boxed());
    }
    if let Some((private, router)) = staff {
        tasks.push(async move { axum::serve(private, router).with_graceful_shutdown(linchpin_share_server::http::shutdown()).await }.boxed());
    }
    if tasks.is_empty() {
        return serve_with_recipient(store, network, listener, recipient).await.map_err(|e| format!("server stopped: {}", e.kind()));
    }
    let private = futures_util::future::try_join_all(tasks);
    tokio::select! {
        result = serve_with_recipient(store, network, listener, recipient) => result,
        result = private => result.map(|_| ()),
    }
    .map_err(|e| format!("server stopped: {}", e.kind()))
}
