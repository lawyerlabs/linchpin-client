//! `auth-server`: local bootstrap and private browser email-code sign-in.
//! Startup validates configuration, bootstrapped storage and the audited
//! public-bind override before listening. Arguments are never echoed.

mod private_tls;

use linchpin_auth_server::clock::SystemClock;
use linchpin_auth_server::config::{Config, EmailSetting, Tls, ValidatedConfig};
use linchpin_auth_server::mail::{FirmMail, MailChange, MailSource};
use linchpin_auth_server::router;
use linchpin_auth_server::store::Store;
use linchpin_auth_server::store::notice::NoticeWorker;
use linchpin_auth_server::validate;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

const USAGE: &str = "usage: auth-server bootstrap --data-dir DIR --admin-email EMAIL --admin-name NAME\n       auth-server fresh-init --data-dir DIR --admin-email EMAIL --admin-name NAME\n       auth-server resume-init --data-dir DIR --admin-email EMAIL --admin-name NAME\n       auth-server serve --config FILE [--public-bind-override] [--admission]\n       auth-server check-config --config FILE\n       auth-server bootstrap-link --config FILE\n       auth-server recover-admin --config FILE\n       auth-server installation init --data-dir DIR\n       auth-server admission credential --data-dir DIR --audience NAME --product-installation-id ID --out FILE\n       auth-server admission revoke --data-dir DIR --credential-id ID";

fn main() -> ExitCode {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let (_recovery_guard, args) = match linchpin_sealed_store::RecoveryGuard::for_args(&args) {
        Ok(guard_and_args) => guard_and_args,
        Err(error) => {
            eprintln!("Auth cannot take the recovery guard: {error}");
            return ExitCode::FAILURE;
        }
    };
    match args.first().and_then(|arg| arg.to_str()) {
        Some("bootstrap") => bootstrap(&args[1..], false),
        Some("fresh-init") => bootstrap(&args[1..], true),
        Some("resume-init") => resume_init(&args[1..]),
        Some("serve") => serve(&args[1..]),
        Some("bootstrap-link") => bootstrap_link(&args[1..], false),
        Some("recover-admin") => bootstrap_link(&args[1..], true),
        Some("check-config") => check_config(&args[1..]),
        Some("installation") if args.get(1).and_then(|a| a.to_str()) == Some("init") => installation_init(&args[2..]),
        Some("admission") => match args.get(1).and_then(|a| a.to_str()) {
            Some("credential") => admission_credential(&args[2..]),
            Some("revoke") => admission_revoke(&args[2..]),
            _ => usage_error(),
        },
        _ => usage_error(),
    }
}

fn usage_error() -> ExitCode {
    let _ = writeln!(std::io::stderr(), "unknown or missing command\n{USAGE}");
    ExitCode::from(2)
}

/// Parses `--data-dir`, `--admin-email` and `--admin-name` (each at most once,
/// each with a value) and validates the personal inputs before any filesystem
/// access. The init commands share this contract.
fn init_inputs(args: &[std::ffi::OsString]) -> Result<(PathBuf, String, String), ExitCode> {
    let mut data_dir = None;
    let mut admin_email = None;
    let mut admin_name = None;
    let mut index = 0;
    while index < args.len() {
        let Some(value) = args.get(index + 1) else {
            return Err(usage_error());
        };
        match args[index].to_str() {
            Some("--data-dir") if data_dir.is_none() => data_dir = Some(PathBuf::from(value)),
            Some("--admin-email") if admin_email.is_none() => admin_email = Some(value.to_str()),
            Some("--admin-name") if admin_name.is_none() => admin_name = Some(value.to_str()),
            _ => return Err(usage_error()),
        }
        index += 2;
    }
    if data_dir.is_none() || admin_email.is_none() || admin_name.is_none() {
        return Err(usage_error());
    }
    let (Some(data_dir), Some(Some(admin_email)), Some(Some(admin_name))) = (data_dir, admin_email, admin_name) else {
        return Err(failure("argument values must be valid UTF-8"));
    };
    let admin_email = validate::email(admin_email).map_err(|_| failure("administrator email is not valid"))?;
    let admin_name = validate::display_name(admin_name).map_err(|_| failure("administrator name is not valid"))?;
    Ok((data_dir, admin_email, admin_name))
}

/// Opens the store and runs the one-time bootstrap (or fresh initialization).
/// Output names no person.
fn bootstrap(args: &[std::ffi::OsString], fresh: bool) -> ExitCode {
    let (data_dir, admin_email, admin_name) = match init_inputs(args) {
        Ok(inputs) => inputs,
        Err(code) => return code,
    };
    let opened = if fresh { Store::open_fresh(&data_dir, Arc::new(SystemClock)) } else { Store::open(&data_dir, Arc::new(SystemClock)) };
    let mut store = match opened {
        Ok(store) => store,
        Err(error @ linchpin_auth_server::error::AuthError::NotFresh) => return failure(&error.to_string()),
        Err(_) if fresh => return failure("could not open the fresh data directory; inspect it before retrying"),
        Err(error) => return failure(&error.to_string()),
    };
    if fresh {
        return match store.fresh_init(&admin_email, &admin_name) {
            Ok(id) => match writeln!(std::io::stdout(), "auth installation id: {id}") {
                Ok(()) => ExitCode::SUCCESS,
                Err(_) => failure("initialization committed but output failed; inspect the data directory before retrying"),
            },
            Err(_) => failure("fresh initialization could not complete; inspect the data directory before retrying"),
        };
    }
    match store.bootstrap(&admin_email, &admin_name) {
        Ok(_) => {
            let _ = writeln!(std::io::stdout(), "bootstrap complete");
            ExitCode::SUCCESS
        }
        // Display output is safe by contract: it names no person and echoes no input.
        Err(error) => failure(&error.to_string()),
    }
}

/// Resumes an interrupted initialization: prints the existing Auth installation
/// id when the store is exactly the result of a completed initialization and the
/// operator presents the same normalized owner. Read-only: it never bootstraps,
/// mints, audits or regenerates identity, and any other state fails with one
/// generic error that names no person.
fn resume_init(args: &[std::ffi::OsString]) -> ExitCode {
    let (data_dir, admin_email, admin_name) = match init_inputs(args) {
        Ok(inputs) => inputs,
        Err(code) => return code,
    };
    let store = match Store::open_existing_read_only(&data_dir, Arc::new(SystemClock)) {
        Ok(store) => store,
        Err(error) => return failure(&error.to_string()),
    };
    match resumed_installation_id(&store, &admin_email, &admin_name) {
        Some(id) => match writeln!(std::io::stdout(), "auth installation id: {id}") {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => failure("output failed; inspect the data directory before retrying"),
        },
        None => failure("identity state is not resumable"),
    }
}

/// The existing installation id, or `None` unless the store holds exactly one
/// firm, one active administrator whose normalized email and display name match
/// `expected_email`/`expected_name`, and one valid Auth installation id. Any
/// other state — partial bootstrap, partial installation, extra or inactive
/// rows, a malformed id — is not a completed initialization and returns `None`.
/// The counts, user and installation id come from one read snapshot, so a
/// concurrent writer cannot tear the checks.
fn resumed_installation_id(store: &Store, expected_email: &str, expected_name: &str) -> Option<String> {
    let snapshot = store.resume_snapshot().ok()?;
    if snapshot.counts.firms != 1 || snapshot.counts.users != 1 || snapshot.counts.admins != 1 {
        return None;
    }
    let user = snapshot.user?;
    if !user.active || !user.is_admin || user.email != expected_email || user.display_name != expected_name {
        return None;
    }
    let id = snapshot.installation_id?;
    linchpin_auth_server::store::admission::is_installation_id(&id, "lpa_").then_some(id)
}

/// Parses `--name value` pairs; each name must be allowed and appear once.
fn flags(args: &[std::ffi::OsString], allowed: &[&str]) -> Option<Vec<(String, std::ffi::OsString)>> {
    let mut out: Vec<(String, std::ffi::OsString)> = Vec::new();
    let mut index = 0;
    while index < args.len() {
        let name = args[index].to_str()?.strip_prefix("--")?;
        if !allowed.contains(&name) || out.iter().any(|(n, _)| n == name) {
            return None;
        }
        out.push((name.to_owned(), args.get(index + 1)?.clone()));
        index += 2;
    }
    (out.len() == allowed.len()).then_some(out)
}

fn flag<'a>(parsed: &'a [(String, std::ffi::OsString)], name: &str) -> &'a std::ffi::OsString {
    &parsed.iter().find(|(n, _)| n == name).expect("flags() checked every name").1
}

fn open_store(data_dir: &std::ffi::OsString) -> Result<Store, ExitCode> {
    Store::open(Path::new(data_dir), Arc::new(SystemClock)).map_err(|error| failure(&error.to_string()))
}

/// Mints the stable installation identity of an existing database, once.
fn installation_init(args: &[std::ffi::OsString]) -> ExitCode {
    let Some(parsed) = flags(args, &["data-dir"]) else { return usage_error() };
    let mut store = match open_store(flag(&parsed, "data-dir")) {
        Ok(store) => store,
        Err(code) => return code,
    };
    match store.init_installation() {
        Ok(id) => {
            let _ = writeln!(std::io::stdout(), "auth installation id: {id}");
            ExitCode::SUCCESS
        }
        Err(error) => failure(&error.to_string()),
    }
}

/// Mints a service credential and writes it to a new owner-only file. The
/// value never reaches standard output, standard error or an argument.
fn admission_credential(args: &[std::ffi::OsString]) -> ExitCode {
    use std::os::unix::fs::OpenOptionsExt;
    let Some(parsed) = flags(args, &["data-dir", "audience", "product-installation-id", "out"]) else { return usage_error() };
    let (Some(audience), Some(product)) = (flag(&parsed, "audience").to_str(), flag(&parsed, "product-installation-id").to_str()) else {
        return failure("argument values must be valid UTF-8");
    };
    let mut file = match std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(flag(&parsed, "out")) {
        Ok(file) => file,
        Err(_) => return failure("cannot create the output file; it must not exist"),
    };
    let mut store = match open_store(flag(&parsed, "data-dir")) {
        Ok(store) => store,
        Err(code) => {
            let _ = std::fs::remove_file(flag(&parsed, "out"));
            return code;
        }
    };
    let minted = store.mint_service_credential(audience, product);
    let written = match &minted {
        Ok((_, secret)) => file.write_all(secret.as_bytes()).and_then(|()| file.sync_all()),
        Err(_) => Ok(()),
    };
    match (minted, written) {
        (Ok((id, _)), Ok(())) => {
            let _ = writeln!(std::io::stdout(), "service credential id: {id}");
            ExitCode::SUCCESS
        }
        (Ok((id, _)), Err(_)) => {
            let _ = store.revoke_service_credential(&id);
            let _ = std::fs::remove_file(flag(&parsed, "out"));
            failure("cannot write the credential file; the credential was revoked")
        }
        (Err(error), _) => {
            let _ = std::fs::remove_file(flag(&parsed, "out"));
            failure(&error.to_string())
        }
    }
}

fn admission_revoke(args: &[std::ffi::OsString]) -> ExitCode {
    let Some(parsed) = flags(args, &["data-dir", "credential-id"]) else { return usage_error() };
    let Some(id) = flag(&parsed, "credential-id").to_str() else { return failure("argument values must be valid UTF-8") };
    let mut store = match open_store(flag(&parsed, "data-dir")) {
        Ok(store) => store,
        Err(code) => return code,
    };
    match store.revoke_service_credential(id) {
        Ok(()) => {
            let _ = writeln!(std::io::stdout(), "service credential revoked");
            ExitCode::SUCCESS
        }
        Err(error) => failure(&error.to_string()),
    }
}

/// Prints a one-time sign-in link for the first administrator. The link is a
/// credential: it goes to standard output only, and the advice to standard error.
fn bootstrap_link(args: &[std::ffi::OsString], recovery: bool) -> ExitCode {
    let Some(parsed) = flags(args, &["config"]) else { return usage_error() };
    let validated = match std::fs::read_to_string(flag(&parsed, "config"))
        .map_err(|_| "cannot read the configuration file".to_owned())
        .and_then(|text| Config::from_json(&text).and_then(|config| config.validate(false)).map_err(|error| error.to_string()))
    {
        Ok(validated) => validated,
        Err(error) => return failure(&error),
    };
    // Only the staff listener serves the page, so a link would be dead without it.
    if validated.staff_bind.is_none() {
        return failure("the bootstrap link needs staff_bind_address in the configuration");
    }
    let token = match Store::open_existing(Path::new(&validated.config.data_directory), Arc::new(SystemClock))
        .and_then(|mut store| if recovery { store.create_host_recovery_link() } else { store.create_bootstrap_link() })
    {
        Ok(token) => token,
        Err(error) => return failure(&error.to_string()),
    };
    let mut out = std::io::stdout();
    if writeln!(out, "{}/bootstrap#{}", validated.config.server_address, token.as_str()).and_then(|()| out.flush()).is_err() {
        return failure("the link was made but output failed; run the command again");
    }
    let _ = writeln!(std::io::stderr(), "This link registers an administrator passkey. It works once, for 15 minutes. Do not share or log it.");
    ExitCode::SUCCESS
}

fn failure(message: &str) -> ExitCode {
    let _ = writeln!(std::io::stderr(), "error: {message}");
    ExitCode::FAILURE
}

/// Serves the private identity endpoints. The whole startup is fail-closed and
/// ordered before any listener: parse and validate the configuration (host,
/// RP ID, origins, TLS, bind), open the store under its filesystem-safety
/// rules, refuse an unbootstrapped store, and — only when the audited
/// public-bind override applies — record its high-severity audit event before
/// binding. Browser routes use bounded store access and queued mail delivery.
fn check_config(args: &[std::ffi::OsString]) -> ExitCode {
    let [option, path] = args else { return usage_error() };
    if option != "--config" {
        return usage_error();
    }
    match load_http_config(Path::new(path), false) {
        Ok(_) => {
            let _ = writeln!(std::io::stdout(), "Configuration verified; identity storage and listener availability were not checked");
            ExitCode::SUCCESS
        }
        Err(error) => failure(&error),
    }
}

fn load_http_config(path: &Path, public_bind_override: bool) -> Result<(ValidatedConfig, Option<tokio_rustls::TlsAcceptor>), String> {
    let text = std::fs::read_to_string(path).map_err(|_| "cannot read the configuration file")?;
    let mut validated = Config::from_json(&text).and_then(|config| config.validate(public_bind_override)).map_err(|error| error.to_string())?;
    if let Some(path) = &validated.config.mail_file {
        validated.config.email_delivery = Some(EmailSetting::load(Path::new(path)).map_err(|error| error.reason())?);
    }
    let tls = validated.config.private_tls.as_ref().map(|paths| private_tls::load(paths, validated.bind.ip())).transpose()?;
    Ok((validated, tls))
}

fn serve(args: &[std::ffi::OsString]) -> ExitCode {
    let mut config_path = None;
    let mut public_bind_override = false;
    let mut admission = false;
    let mut index = 0;
    while index < args.len() {
        match args[index].to_str() {
            Some("--config") if config_path.is_none() => {
                let Some(value) = args.get(index + 1) else {
                    return usage_error();
                };
                // Paths stay OS-native; only their content must parse as UTF-8.
                config_path = Some(PathBuf::from(value));
                index += 2;
            }
            Some("--public-bind-override") if !public_bind_override => {
                public_bind_override = true;
                index += 1;
            }
            Some("--admission") if !admission => {
                admission = true;
                index += 1;
            }
            _ => return usage_error(),
        }
    }
    let Some(config_path) = config_path else {
        return usage_error();
    };
    let (validated, private_tls) = match load_http_config(&config_path, public_bind_override) {
        Ok(config) => config,
        Err(error) => return failure(&error),
    };
    let mut store = match Store::open(Path::new(&validated.config.data_directory), Arc::new(SystemClock)) {
        Ok(store) => store,
        Err(error) => return failure(&error.to_string()),
    };
    let counts = match store.counts() {
        Ok(counts) => counts,
        Err(_) => return failure("identity storage is unreadable"),
    };
    if counts.firms == 0 {
        return failure("identity store is not bootstrapped; run the bootstrap command first");
    }
    if store.record_configuration_loaded().is_err() {
        return failure("cannot record configuration loading; refusing to serve");
    }
    // The audited override is recorded before anything listens; a failed audit
    // record refuses the start.
    if validated.public_bind_override && store.record_public_bind_override().is_err() {
        return failure("cannot record the public-bind override audit event; refusing to serve");
    }
    let worker_store = match Store::open(Path::new(&validated.config.data_directory), Arc::new(SystemClock)) {
        Ok(store) => store,
        Err(error) => return failure(&error.to_string()),
    };
    let source = match (validated.config.mail_file, validated.config.email_delivery) {
        (Some(path), _) => MailSource::File(path.into()),
        (None, Some(setting)) => MailSource::Fixed(setting),
        (None, None) => return failure("the mail setting is missing"),
    };
    let transport = Arc::new(FirmMail::auth(source));
    // Reads the SMTP password file now, so a missing secret refuses the start.
    match transport.open() {
        Ok(Some(_)) => {}
        Ok(None) => {
            let _ = writeln!(std::io::stderr(), "warning: email is off; sign-in codes and notices are not sent, and new staff cannot sign in");
        }
        Err(error) => return failure(error.reason()),
    }
    let browser = match router::Browser::new(store, validated.config.server_address.clone(), validated.config.rp_id.clone(), transport.clone()) {
        Ok(browser) => browser,
        Err(_) => return failure("cannot start the browser service"),
    };
    if admission && !matches!(browser_has_installation(&validated.config.data_directory), Ok(true)) {
        return failure("admission needs an installation identity; run `installation init` first");
    }
    let browser = browser
        .with_mail_change(transport.clone(), MailChange::transport)
        .with_admission(admission)
        .with_private_tls(validated.config.tls == Tls::PrivateFirm)
        .with_staff_proxy(validated.config.staff_proxy);
    let listener = match std::net::TcpListener::bind(validated.bind) {
        Ok(listener) => listener,
        Err(_) => return failure("cannot bind the configured address"),
    };
    let staff_listener = match validated.staff_bind.map(std::net::TcpListener::bind).transpose() {
        Ok(listener) => listener,
        Err(_) => return failure("cannot bind the configured staff address"),
    };
    let staff_address = match staff_listener.as_ref().map(std::net::TcpListener::local_addr).transpose() {
        Ok(address) => address,
        Err(_) => return failure("cannot inspect the bound staff address"),
    };
    let address = match listener.local_addr() {
        Ok(address) => address,
        Err(_) => return failure("cannot inspect the bound address"),
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(_) => return failure("cannot start HTTP runtime"),
    };
    if listener.set_nonblocking(true).is_err() || staff_listener.as_ref().is_some_and(|listener| listener.set_nonblocking(true).is_err()) {
        return failure("cannot start HTTP listener");
    }
    let notice_worker = std::thread::spawn(move || {
        let mut worker = NoticeWorker::new(worker_store, transport);
        loop {
            if worker.run_due().is_err() {
                let _ = writeln!(std::io::stderr(), "notice worker storage operation failed; retrying");
                std::thread::sleep(Duration::from_secs(5));
            } else {
                std::thread::sleep(Duration::from_secs(1));
            }
        }
    });
    let _ = writeln!(std::io::stdout(), "listening on {address}; browser sign-in available");
    if let Some(address) = staff_address {
        let _ = writeln!(std::io::stdout(), "staff listening on {address}");
    }
    let _ = std::io::stdout().flush();
    let staff = staff_listener.map(|listener| (listener, router::staff_routes(browser.clone())));
    match runtime.block_on(serve_http(listener, router::routes(browser), staff, notice_worker, private_tls)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => failure("HTTP service or notice worker stopped unexpectedly"),
    }
}

fn browser_has_installation(data_dir: &str) -> Result<bool, linchpin_auth_server::error::AuthError> {
    Store::open(Path::new(data_dir), Arc::new(SystemClock))?.installation_id().map(|id| id.is_some())
}

async fn serve_http(
    listener: std::net::TcpListener,
    routes: axum::Router,
    staff: Option<(std::net::TcpListener, axum::Router)>,
    notice_worker: std::thread::JoinHandle<()>,
    private_tls: Option<tokio_rustls::TlsAcceptor>,
) -> std::io::Result<()> {
    let listener = tokio::net::TcpListener::from_std(listener)?;
    let staff = staff.map(|(listener, routes)| tokio::net::TcpListener::from_std(listener).map(|listener| (listener, routes))).transpose()?;
    let (shutdown, _) = tokio::sync::watch::channel(false);
    let mut full_shutdown = shutdown.subscribe();
    let private_tls_enabled = private_tls.is_some();
    let (listener_failed, mut listener_failure) = tokio::sync::watch::channel(false);
    let full = async move {
        let shutdown = async move {
            let _ = full_shutdown.changed().await;
        };
        if let Some(acceptor) = private_tls {
            let routes = routes.layer(axum::middleware::from_fn(private_tls::connect_info));
            axum::serve(
                private_tls::PrivateListener::new(listener, acceptor, listener_failed),
                routes.into_make_service_with_connect_info::<private_tls::PrivateAddress>(),
            )
            .with_graceful_shutdown(shutdown)
            .await
        } else {
            axum::serve(listener, routes.into_make_service_with_connect_info::<std::net::SocketAddr>()).with_graceful_shutdown(shutdown).await
        }
    };
    let mut staff_shutdown = shutdown.subscribe();
    let has_staff = staff.is_some();
    let staff = async move {
        if let Some((listener, routes)) = staff {
            axum::serve(listener, routes.into_make_service_with_connect_info::<std::net::SocketAddr>())
                .with_graceful_shutdown(async move {
                    let _ = staff_shutdown.changed().await;
                })
                .await
        } else {
            std::future::pending().await
        }
    };
    let worker = async move {
        while !notice_worker.is_finished() {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    };
    tokio::pin!(full, staff, worker);
    enum Stopped {
        Full(std::io::Result<()>),
        Staff(std::io::Result<()>),
        Worker,
        Listener,
    }
    let stopped = tokio::select! {
        result = &mut full => Stopped::Full(result),
        result = &mut staff => Stopped::Staff(result),
        () = &mut worker => Stopped::Worker,
        result = listener_failure.changed(), if private_tls_enabled => { let _ = result; Stopped::Listener },
    };
    let _ = shutdown.send(true);
    if !matches!(stopped, Stopped::Full(_)) {
        full.await?;
    }
    if has_staff && !matches!(stopped, Stopped::Staff(_)) {
        staff.await?;
    }
    match stopped {
        Stopped::Full(result) | Stopped::Staff(result) => result?,
        Stopped::Worker | Stopped::Listener => {}
    }
    Err(std::io::Error::other("HTTP service or notice worker stopped"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stopped_notice_worker_shuts_down_both_listeners() {
        let full = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let staff = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        full.set_nonblocking(true).unwrap();
        staff.set_nonblocking(true).unwrap();
        let worker = std::thread::spawn(|| {});
        // serve_http resolves only after awaiting both server futures, each of
        // which owns and closes its listener; the timeout fails the test if either
        // shutdown hangs, so this proves both listeners ended. Re-binding the two
        // just-freed loopback ports to watch for the release would instead race
        // every other ephemeral-port binder (EADDRINUSE is not a shutdown defect).
        let result =
            tokio::time::timeout(Duration::from_secs(5), serve_http(full, axum::Router::new(), Some((staff, axum::Router::new())), worker, None))
                .await
                .expect("both listeners must shut down once the notice worker stops");
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn stopped_notice_worker_makes_http_completion_fail() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let worker = std::thread::spawn(|| {});
        let result = tokio::time::timeout(Duration::from_secs(5), serve_http(listener, axum::Router::new(), None, worker, None)).await.unwrap();
        assert!(result.is_err());
    }
}
