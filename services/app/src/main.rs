//! `linchpin-app`: Linchpin staff browser PWA — session bridge and front door.
//!
//! Reads a JSON config file given as `--config FILE`.  Binds on a loopback
//! port; `tailscale serve` proxies the public HTTPS surface to it.
//!
//! Every request on a protected path must carry a valid `__Host-auth-session`
//! cookie.  The service exchanges it for a short-lived delegated token
//! server-side; the session token and delegated token never reach the browser.

use linchpin_app::{
    config::Config,
    firm_sign::lower_hex,
    people::{Members, ShareManagement, ShareManagementClient},
    router,
};
use linchpin_auth_client::members::MembersClient;
use linchpin_auth_client::{Secret, Server, Trust, admission::PlanProduct, session_bridge::SessionBridge};
use linchpin_sealed_store::RecoveryGuard;
use std::ffi::OsString;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

const USAGE: &str = "usage: linchpin-app --config FILE";

struct StderrLogger;
impl log::Log for StderrLogger {
    fn enabled(&self, m: &log::Metadata<'_>) -> bool {
        m.level() <= log::Level::Info
    }
    fn log(&self, r: &log::Record<'_>) {
        if self.enabled(r.metadata()) {
            let _ = writeln!(std::io::stderr(), "{} {}", r.level(), r.args());
        }
    }
    fn flush(&self) {}
}
static LOGGER: StderrLogger = StderrLogger;

/// Directory for the firm settings store, or `None` when unconfigured.
/// An explicit `firm_settings` block wins; absent, fall back to
/// `sign.state_dir` exactly as before. When the explicit directory differs
/// from `sign.state_dir` and a record exists only in the Sign directory,
/// refuse: starting would silently lose the firm's settings.
fn resolve_firm_settings_dir(config: &Config) -> Result<Option<PathBuf>, String> {
    let Some(explicit) = config.firm_settings.as_ref().map(|c| c.state_dir.clone()) else {
        return Ok(config.sign.as_ref().map(|sc| sc.state_dir.clone()));
    };
    let exists = |dir: &std::path::Path| {
        linchpin_app::firm_settings::settings_record_exists(dir).map_err(|e| format!("cannot check for firm settings: {}", e.kind()))
    };
    if let Some(sign_dir) = config.sign.as_ref().map(|sc| sc.state_dir.clone())
        && !same_path(&explicit, &sign_dir)
        && exists(&sign_dir)?
        && !exists(&explicit)?
    {
        return Err("firm_settings.state_dir differs from sign.state_dir but firm settings exist only in sign.state_dir; move firm-settings.bin and firm.key to firm_settings.state_dir first".to_owned());
    }
    Ok(Some(explicit))
}

type FirmSettings = (Option<Arc<linchpin_app::firm_settings::FirmSettingsStore>>, Option<linchpin_sealed_store::StateLock>);

/// Opens the firm settings. Keep the lock while the store is in use.
fn open_firm_settings(config: &Config, sign_drafts_open: bool) -> Result<FirmSettings, String> {
    use linchpin_app::firm_settings::{FirmSettingsStore, lock_state_dir};
    let Some(dir) = resolve_firm_settings_dir(config)? else { return Ok((None, None)) };
    let failed = |e| format!("firm settings folder: {e}");
    // An open Sign draft store already holds the lock of its folder.
    let locked = sign_drafts_open && config.sign.as_ref().is_some_and(|sc| same_path(&dir, &sc.state_dir));
    let lock = if locked { None } else { Some(lock_state_dir(&dir).map_err(failed)?) };
    Ok((Some(Arc::new(FirmSettingsStore::open(&dir).map_err(failed)?)), lock))
}

fn same_path(a: &std::path::Path, b: &std::path::Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

fn build_licence(config: &Config) -> Result<Option<router::LicenceState>, String> {
    use linchpin_app::licence::{HttpLicenceAuthority, load_credential};
    let Some(lc) = &config.licence else { return Ok(None) };
    if config.plan.as_ref().is_none_or(|p| p.admission.is_none()) && config.plugins.is_none() {
        return Err("licence requires plan.admission or plugins to also be configured".to_owned());
    }
    if !lc.origin.starts_with("https://") {
        return Err("licence.origin must be an https:// URL".to_owned());
    }
    let is_uuid = lc.deployment_id.len() == 36
        && lc.deployment_id.char_indices().all(|(i, c)| if matches!(i, 8 | 13 | 18 | 23) { c == '-' } else { c.is_ascii_hexdigit() });
    if !is_uuid {
        return Err("licence.deployment_id must be a UUID".to_owned());
    }
    let cred = load_credential(&lc.credential_file).map_err(|e| format!("licence credential: {e}"))?;
    let fingerprint = cred.fingerprint.clone();
    let origin = lc.origin.trim_end_matches('/').to_owned();
    let installer = config.installer.as_ref().map(|folders| {
        // Each holder of the credential has its own copy, so that each one is erased.
        let own = load_credential(&lc.credential_file).map_err(|e| format!("licence credential: {e}"))?;
        let (downloads, answers) = (folders.downloads_dir.clone(), folders.status_dir.clone());
        let deployment = lc.deployment_id.clone();
        Ok::<_, String>(Arc::new(linchpin_app::installer::Installer::new(
            downloads,
            answers,
            origin.clone(),
            deployment,
            own,
            linchpin_app_package::KEYS,
        )))
    });
    let installer = installer.transpose()?;
    let authority = HttpLicenceAuthority::new(origin, lc.deployment_id.clone(), cred);
    Ok(Some(router::LicenceState { authority: Arc::new(authority), fingerprint, installer }))
}

fn build_convert(config: &Config) -> Result<Option<linchpin_app::convert::Convert>, String> {
    let Some(cc) = &config.convert else { return Ok(None) };
    let module = linchpin_app::share::ModuleFiles::load(&cc.module_dir, "convert").map_err(|e| format!("convert.module_dir: {e}"))?;
    Ok(Some(linchpin_app::convert::Convert::current(module)))
}

fn build_assistant(
    config: &Config,
    server: &Server,
    trust: &Trust,
) -> Result<Option<std::sync::Arc<linchpin_app::assistant::AssistantState>>, String> {
    let Some(a) = config.assistant.as_ref() else { return Ok(None) };
    if a.mock {
        return Ok(Some(linchpin_app::assistant::AssistantState::mock()));
    }
    let Some(lb) = a.loopback.as_ref() else {
        return Ok(Some(linchpin_app::assistant::AssistantState::disabled()));
    };
    let access = a.management.as_ref().map(|m| build_ai_access(m, config, server, trust)).transpose()?;
    linchpin_app::assistant::AssistantState::configured(&lb.base_url, &lb.model, access)
        .map(Some)
        .ok_or_else(|| "assistant loopback base_url must be a literal loopback address and model must be non-empty".to_owned())
}

fn build_ai_access(
    settings: &linchpin_app::config::AiManagement,
    config: &Config,
    server: &Server,
    trust: &Trust,
) -> Result<Box<dyn linchpin_app::assistant::TestAccess>, String> {
    use linchpin_app::assistant::ModelAccess;
    use linchpin_auth_client::admission::{AI_AUDIENCE, AiAdmission};
    let credential = read_cred(&settings.credential_file).map_err(|_| "cannot read AI management credential")?;
    let bridge =
        SessionBridge::new(server.clone(), trust, Secret::from_string(credential.expose().to_owned()), AI_AUDIENCE, &config.auth_installation_id)
            .map_err(|_| "cannot build AI session bridge")?;
    let admission = AiAdmission::new(server.clone(), trust, credential, config.auth_installation_id.clone(), settings.installation_id.clone())
        .map_err(|_| "invalid AI management configuration")?;
    Ok(Box::new(ModelAccess { bridge, admission }))
}

fn build_assistant_admin(config: &Config, server: &Server, trust: &Trust) -> Result<Option<Arc<router::AssistantAdminGateway>>, String> {
    let Some(plugin) = &config.assistant_plugin else { return Ok(None) };
    let Some(admin) = &plugin.admin else { return Ok(None) };
    let permission = build_ai_access(&admin.management, config, server, trust)?;
    router::AssistantAdminGateway::configured(&plugin.origin, plugin.credential_file.clone(), admin.credential_file.clone(), permission)
        .map(Some)
        .map_err(str::to_owned)
}

fn main() -> ExitCode {
    // A Convert child sets its limits before anything else runs.
    if std::env::args_os().nth(1).is_some_and(|arg| arg == linchpin_app::convert::CHILD_ARG) {
        return linchpin_app::convert::child_main();
    }
    serve()
}

fn recovery_startup(args: &[OsString]) -> Result<(Option<RecoveryGuard>, &[OsString], bool), String> {
    let (guard, args) = RecoveryGuard::for_args(args).map_err(|error| format!("cannot take the recovery guard: {error}"))?;
    let mail_paused = guard
        .as_ref()
        .map(|guard| guard.marker_present("sign-mail-paused"))
        .transpose()
        .map_err(|error| format!("cannot check the Sign mail pause: {error}"))?
        .unwrap_or(false);
    Ok((guard, args, mail_paused))
}

fn serve() -> ExitCode {
    let _ = log::set_logger(&LOGGER);
    log::set_max_level(log::LevelFilter::Info);
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let (_recovery_guard, args, restore_mail_paused) = match recovery_startup(&args) {
        Ok(startup) => startup,
        Err(error) => return fail(&error),
    };
    let mut config_path: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        match (args[i].to_str(), args.get(i + 1)) {
            (Some("--config"), Some(v)) if config_path.is_none() => {
                config_path = Some(PathBuf::from(v));
                i += 2;
            }
            _ => {
                let _ = writeln!(std::io::stderr(), "unknown argument\n{USAGE}");
                return ExitCode::from(2);
            }
        }
    }
    let Some(config_path) = config_path else {
        let _ = writeln!(std::io::stderr(), "missing --config\n{USAGE}");
        return ExitCode::from(2);
    };

    let data = match read_bounded(&config_path, 8192) {
        Ok(d) => d,
        Err(e) => return fail(&format!("cannot read config: {e}")),
    };
    let config: Config = match serde_json::from_slice(&data) {
        Ok(c) => c,
        Err(e) => return fail(&format!("invalid config: {e}")),
    };
    if !config.listen.ip().is_loopback() {
        return fail("listen address must be a loopback address");
    }
    let cred_bytes = match read_bounded(&config.service_credential_file, 256) {
        Ok(b) => b,
        Err(e) => return fail(&format!("cannot read service credential: {e}")),
    };
    let cred_str = match std::str::from_utf8(&cred_bytes) {
        Ok(s) => s.trim().to_owned(),
        Err(_) => return fail("service credential file is not valid UTF-8"),
    };
    if !lower_hex(&cred_str, 64) {
        return fail("service credential must be 64 lowercase hex characters");
    }
    let credential = Secret::from_string(cred_str.clone());
    let mut checks = router::CredentialChecks { auth: Some(router::CredentialCheck { checked_at: router::now_secs() }), ..Default::default() };
    let server = match Server::parse(&config.auth_origin) {
        Ok(s) => s,
        Err(_) => return fail("auth_origin must be an https:// URL with no path"),
    };
    let auth_trust = match load_auth_trust(config.auth_ca_file.as_deref()) {
        Ok(trust) => trust,
        Err(e) => return fail(&format!("cannot read auth_ca_file: {e}")),
    };
    let members = match MembersClient::new(server.clone(), &auth_trust, Secret::from_string(cred_str)) {
        Ok(m) => Arc::new(m) as Arc<dyn Members>,
        Err(_) => return fail("cannot build members client"),
    };
    let bridge = match SessionBridge::new(server.clone(), &auth_trust, credential, &config.audience, &config.auth_installation_id) {
        Ok(b) => b,
        Err(_) => return fail("cannot build session bridge"),
    };
    let bridge = Arc::new(bridge);
    let share_management = match config.plan.as_ref().and_then(|plan| plan.admission.as_ref().map(|admission| (plan, admission))) {
        None => None,
        Some((plan, admission)) => {
            let credential = match read_cred(&plan.share_credential_file) {
                Ok(credential) => credential,
                Err(e) => return fail(&format!("cannot read share_credential_file: {e}")),
            };
            let bridge =
                match SessionBridge::new(server.clone(), &auth_trust, credential, PlanProduct::Share.audience(), &config.auth_installation_id) {
                    Ok(bridge) => Arc::new(bridge),
                    Err(_) => return fail("cannot build Share management session bridge"),
                };
            Some(Arc::new(ShareManagementClient::new(&plan.share_origin, &admission.share_installation_id, bridge)) as Arc<dyn ShareManagement>)
        }
    };
    let plan = match config.plan {
        None => None,
        Some(ref pc) => {
            let sign_cred = match read_cred(&pc.sign_credential_file) {
                Ok(c) => c,
                Err(e) => return fail(&format!("cannot read sign_credential_file: {e}")),
            };
            checks.plan_sign = Some(router::CredentialCheck { checked_at: router::now_secs() });
            let share_cred = match read_cred(&pc.share_credential_file) {
                Ok(c) => c,
                Err(e) => return fail(&format!("cannot read share_credential_file: {e}")),
            };
            checks.plan_share = Some(router::CredentialCheck { checked_at: router::now_secs() });
            let sign_srv = match Server::parse(&pc.sign_origin) {
                Ok(s) => s,
                Err(_) => return fail("plan.sign_origin must be an https:// URL"),
            };
            let share_srv = match Server::parse(&pc.share_origin) {
                Ok(s) => s,
                Err(_) => return fail("plan.share_origin must be an https:// URL"),
            };
            use linchpin_app::plan::{PlanExchange, ProductPlanBridge};
            let bridge = ProductPlanBridge::new_with_auth_trust(
                server.clone(),
                sign_cred,
                share_cred,
                sign_srv,
                share_srv,
                &config.auth_installation_id,
                &auth_trust,
            );
            let bridge = match (bridge, &pc.admission) {
                (Ok(b), None) => Ok(b),
                (Ok(b), Some(ad)) => match build_admission(pc, ad, &server, &config.auth_installation_id, &auth_trust) {
                    Ok((sign, share)) => Ok(b.with_admission(sign, share)),
                    Err(msg) => return fail(&msg),
                },
                (Err(e), _) => Err(e),
            };
            match bridge {
                Ok(b) => Some(Arc::new(b) as Arc<dyn PlanExchange>),
                Err(e) => return fail(&format!("cannot build plan bridge: {e:?}")),
            }
        }
    };
    let share = match config.share {
        None => None,
        Some(ref sc) => Some(match build_share(sc, &server, &config.auth_installation_id, &auth_trust) {
            Ok(s) => {
                checks.share = Some(router::CredentialCheck { checked_at: router::now_secs() });
                Arc::new(s)
            }
            Err(msg) => return fail(&msg),
        }),
    };
    let mail = match config.mail() {
        Ok(mail) => mail.map(Arc::new),
        Err(message) => return fail(message),
    };
    let sign_mail = if restore_mail_paused {
        use linchpin_sendmail::{FirmMail, MailSetting, MailSource, OffWord};
        Some(Arc::new(FirmMail::sign(MailSource::Fixed(MailSetting::Off(OffWord::Disabled)))))
    } else {
        mail.clone()
    };
    let sign = match config.sign {
        None => None,
        Some(ref sc) => match build_sign(sc, sign_mail, config.licence.as_ref(), &server, &config.auth_installation_id, &auth_trust) {
            Ok(sign) => {
                if sign.is_some() {
                    checks.sign = Some(router::CredentialCheck { checked_at: router::now_secs() });
                }
                sign.map(Arc::new)
            }
            Err(message) => return fail(&message),
        },
    };
    let licence = match build_licence(&config) {
        Ok(licence) => licence.map(Arc::new),
        Err(message) => return fail(&message),
    };
    checks.licence = licence.as_ref().map(|_| router::CredentialCheck { checked_at: router::now_secs() });
    let sign_drafts = sign.as_ref().and_then(|sign| sign.drafts.clone());
    let (sign_firm, sign_mail) = sign
        .as_ref()
        .map(|s| (Some(s.firm.clone() as std::sync::Arc<dyn linchpin_app::firm_sign::FirmForward>), s.mail.clone()))
        .unwrap_or((None, None));
    let (firm_settings, _firm_settings_lock) = match open_firm_settings(&config, sign_drafts.is_some()) {
        Ok(opened) => opened,
        Err(msg) => return fail(&msg),
    };
    let assistant = match build_assistant(&config, &server, &auth_trust) {
        Ok(a) => a,
        Err(e) => return fail(&e),
    };
    let assistant_admin = match build_assistant_admin(&config, &server, &auth_trust) {
        Ok(admin) => admin,
        Err(error) => return fail(&error),
    };
    let deployment_id = config.licence.as_ref().map(|l| l.deployment_id.clone());
    let sign_installation_id = config.sign.as_ref().and_then(|sc| sc.installation_id.clone());
    let auth_installation_id = config.auth_installation_id.clone();
    let convert = match build_convert(&config) {
        Ok(convert) => convert.map(Arc::new),
        Err(message) => return fail(&message),
    };
    let (draft, finance, time) = match build_apps(&config, &server, &auth_trust) {
        Ok(apps) => apps,
        Err(e) => return fail(&e),
    };
    let capture = match config.capture.map(linchpin_app::capture::Capture::open).transpose() {
        Ok(capture) => capture,
        Err(e) => return fail(&format!("capture configuration: {e}")),
    };
    let recordings = capture.clone();
    let plugins = match config.plugins.as_ref().map(|pc| build_plugins(pc, &server, &config.auth_installation_id, &auth_trust)).transpose() {
        Ok(plugins) => plugins,
        Err(e) => return fail(&e),
    };
    let assistant_gateway = match config
        .assistant_plugin
        .map(|settings| router::AssistantGateway::configured(settings)?.with_register(server.clone(), &auth_trust, &config.auth_installation_id))
        .transpose()
    {
        Ok(gateway) => gateway,
        Err(message) => return fail(message),
    };
    let state = router::AppState {
        capture,
        bridge,
        expected_hostname: Arc::from(config.expected_hostname.as_str()),
        plan,
        share,
        sign,
        mail,
        licence,
        firm_settings,
        firm_reviews: std::sync::Arc::new(router::FirmNameReviews::default()),
        credential_checks: checks,
        deployment_id,
        auth_installation_id,
        sign_installation_id,
        members: Some(members),
        share_management,
        assistant,
        plugins,
        draft,
        convert,
        finance,
        time,
    };

    tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("runtime").block_on(async move {
        if let Some(store) = sign_drafts.clone() {
            // Hourly sweep of drafts unsaved for 30 days (ADR 0017). Routes that use the store arrive in ticket 05.
            tokio::spawn(async move {
                let mut tick = tokio::time::interval(std::time::Duration::from_secs(3600));
                loop {
                    tick.tick().await;
                    let s = Arc::clone(&store);
                    match tokio::task::spawn_blocking(move || s.sweep_expired()).await {
                        Ok(Ok(n)) if n > 0 => log::info!("swept {n} expired sign drafts"),
                        Ok(Ok(_)) => {}
                        _ => log::warn!("sign draft sweep failed"),
                    }
                }
            });
        }
        if let (Some(store), Some(firm), Some(mail)) = (sign_drafts.clone(), sign_firm, sign_mail) {
            tokio::spawn(async move {
                loop {
                    let secs =
                        90 + (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().subsec_nanos() % 60) as u64;
                    tokio::time::sleep(std::time::Duration::from_secs(secs)).await;
                    let s = Arc::clone(&store);
                    let f = Arc::clone(&firm);
                    let m = Arc::clone(&mail);
                    match tokio::task::spawn_blocking(move || {
                        if restore_mail_paused {
                            linchpin_app::sign_poller::poll_once_during_restore_pause(&s, &f)
                        } else {
                            linchpin_app::sign_poller::poll_once(&s, &f, &m)
                        }
                    })
                    .await
                    {
                        Ok((checked, inv, fi, errors)) if errors > 0 => {
                            log::warn!("sign poller: checked={checked} inv={inv} filed={fi} errors={errors}")
                        }
                        Ok((checked, inv, fi, _)) => log::info!("sign poller: checked={checked} inv={inv} filed={fi}"),
                        Err(e) => log::warn!("sign poller panicked: {e:?}"),
                    }
                }
            });
        }
        let app = router::routes_with_assistant_admin(
            state,
            std::env::var("LINCHPIN_CHAT_PILOT").as_deref() == Ok("1"),
            assistant_gateway,
            assistant_admin,
        );
        let listener = match tokio::net::TcpListener::bind(config.listen).await {
            Ok(l) => l,
            Err(e) => {
                let _ = writeln!(std::io::stderr(), "cannot bind {}: {e}", config.listen);
                std::process::exit(1);
            }
        };
        log::info!("listening on {}", config.listen);
        axum::serve(listener, app).with_graceful_shutdown(shutdown(recordings)).await.expect("server");
    });
    ExitCode::SUCCESS
}

/// Waits for Ctrl-C, or for the SIGTERM that `docker stop` sends.
async fn shutdown(capture: Option<linchpin_app::capture::Capture>) {
    #[cfg(unix)]
    match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
        Ok(mut terminate) => tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = terminate.recv() => {}
        },
        Err(e) => {
            log::warn!("cannot watch for SIGTERM: {e}");
            let _ = tokio::signal::ctrl_c().await;
        }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
    // Now, not after the last request: a slow request can outlast the time that Docker gives.
    if let Some(capture) = capture {
        capture.stop();
    }
}

/// Validates the `plugins` block. Errors name the field, never a secret.
fn build_plugins(
    pc: &linchpin_app::config::PluginsConfig,
    server: &Server,
    installation: &str,
    trust: &Trust,
) -> Result<std::sync::Arc<router::PluginState>, String> {
    use linchpin_app::plugins;
    plugins::check_origin(&pc.origin).map_err(str::to_owned)?;
    let bridge = |field: &str, path: &std::path::Path, audience: &str| {
        let cred = read_cred(path).map_err(|e| format!("cannot read plugins.{field}: {e}"))?;
        plugins::bridge(server.clone(), cred, audience, installation, trust).map_err(|_| "cannot build plugins session bridge".to_owned())
    };
    let staff = match &pc.staff_credential_file {
        Some(path) => {
            Some(std::sync::Arc::new(bridge("staff_credential_file", path, plugins::STAFF_AUDIENCE)?) as std::sync::Arc<dyn plugins::PluginExchange>)
        }
        None => None,
    };
    let catalogue = match &pc.catalogue {
        Some(cc) => {
            use linchpin_app::catalogue::{Catalogue, HttpSource, KEEP, RETRY, parse_keys};
            let source = HttpSource::new(&cc.url).map_err(str::to_owned)?;
            let keys = parse_keys(&cc.keys).map_err(str::to_owned)?;
            Some(std::sync::Arc::new(Catalogue::new(Box::new(source), keys, KEEP, RETRY)))
        }
        None => None,
    };
    Ok(std::sync::Arc::new(router::PluginState {
        exchange: std::sync::Arc::new(bridge("credential_file", &pc.credential_file, plugins::AUDIENCE)?),
        staff,
        forward: std::sync::Arc::new(linchpin_app::share::HttpForward::with_limit(&pc.origin, plugins::MAX_REPLY)),
        not_activated: Default::default(),
        catalogue,
    }))
}

/// Validates the `draft` block. A missing or changed editor does not stop the application: staff must
/// always be able to get their documents, so Draft starts without its editor and says so.
fn build_draft(
    dc: &linchpin_app::config::DraftConfig,
    server: &Server,
    installation: &str,
    trust: &Trust,
) -> Result<Arc<linchpin_app::draft::DraftState>, String> {
    use linchpin_app::{draft, share};
    use linchpin_auth_client::session_bridge::SessionBridge;
    if !share::is_loopback_origin(&dc.origin) {
        return Err("draft.origin must be an http:// loopback IP address and port".to_owned());
    }
    let cred = read_cred(&dc.credential_file).map_err(|e| format!("cannot read draft.credential_file: {e}"))?;
    let bridge =
        SessionBridge::new(server.clone(), trust, cred, draft::AUDIENCE, installation).map_err(|_| "cannot build draft session bridge".to_owned())?;
    let editor = match draft::EditorFiles::load(&dc.editor_dir) {
        Ok(files) => Some(files),
        Err(e) => {
            log::error!("the Draft editor is off: draft.editor_dir: {e}");
            None
        }
    };
    let forward = share::HttpForward::with_timeout(&dc.origin, draft::MAX_REPLY, std::time::Duration::from_secs(210));
    draft::DraftState::new(Arc::new(bridge), Arc::new(forward), editor).map(Arc::new)
}

use linchpin_app::app_service::{AppService, FINANCE, ServedApp, TIME};

type Apps = (Option<Arc<linchpin_app::draft::DraftState>>, Option<Arc<AppService>>, Option<Arc<AppService>>);

/// The app plugins that the settings name.
fn build_apps(config: &Config, server: &Server, trust: &Trust) -> Result<Apps, String> {
    let installation = &config.auth_installation_id;
    let draft = config.draft.as_ref().map(|dc| build_draft(dc, server, installation, trust)).transpose()?;
    let finance = build_app_service(&FINANCE, "finance", config.finance.as_ref(), server, installation, trust)?;
    let time = build_app_service(&TIME, "time", config.time.as_ref(), server, installation, trust)?;
    Ok((draft, finance, time))
}

/// Validates the settings of an app that draws its own pages. `name` is their name.
fn build_app_service(
    app: &'static ServedApp,
    name: &str,
    settings: Option<&linchpin_app::config::AppServiceConfig>,
    server: &Server,
    installation: &str,
    trust: &Trust,
) -> Result<Option<Arc<AppService>>, String> {
    let Some(settings) = settings else { return Ok(None) };
    if !linchpin_app::share::is_loopback_origin(&settings.origin) {
        return Err(format!("{name}.origin must be an http:// loopback IP address and port"));
    }
    let cred = read_cred(&settings.credential_file).map_err(|e| format!("cannot read {name}.credential_file: {e}"))?;
    let bridge =
        SessionBridge::new(server.clone(), trust, cred, app.audience, installation).map_err(|_| format!("cannot build {name} session bridge"))?;
    Ok(Some(Arc::new(AppService::new(app, Arc::new(bridge), &settings.origin))))
}

/// Validates the `share` block and loads its files. Errors name the field, never a secret.
fn build_share(sc: &linchpin_app::config::ShareConfig, server: &Server, installation: &str, trust: &Trust) -> Result<router::ShareState, String> {
    use linchpin_app::share;
    share::check_staff_origin(&sc.staff_origin).map_err(str::to_owned)?;
    share::check_public_origin(&sc.public_origin).map_err(str::to_owned)?;
    let cred = read_cred(&sc.credential_file).map_err(|e| format!("cannot read share.credential_file: {e}"))?;
    let files = share::ModuleFiles::load(&sc.module_dir, "share").map_err(|e| format!("share.module_dir: {e}"))?;
    let bridge = share::bridge_with_trust(server.clone(), cred, installation, trust).map_err(|_| "cannot build share session bridge".to_owned())?;
    Ok(router::ShareState {
        exchange: Arc::new(bridge),
        forward: Arc::new(share::HttpForward::new(&sc.staff_origin)),
        public_origin: sc.public_origin.clone(),
        files: Arc::new(files),
    })
}

/// Build the Sign boundary from server-owned configuration, never browser headers.
fn build_sign(
    sc: &linchpin_app::config::SignConfig,
    mail: Option<Arc<linchpin_sendmail::FirmMail>>,
    licence: Option<&linchpin_app::config::LicenceConfig>,
    server: &Server,
    issuer: &str,
    trust: &Trust,
) -> Result<Option<router::SignState>, String> {
    use linchpin_app::{firm_sign, licence::load_credential, share::ModuleFiles};
    use linchpin_auth_client::admission::SignAdmission;
    let (origin, file, installation_id) = match (&sc.firm_origin, &sc.credential_file, &sc.installation_id) {
        (Some(origin), Some(file), Some(installation)) => (origin, file, installation),
        (None, None, None) if sc.mail.is_none() => {
            // A legacy preparation-only config must not prevent the other workspaces starting.
            log::warn!("Sign is unavailable until the hosted firm configuration is added");
            return Ok(None);
        }
        _ => return Err("sign requires firm_origin, credential_file, and installation_id together".into()),
    };
    let licence = licence.ok_or("sign requires licence deployment configuration")?;
    firm_sign::check_origin(origin).map_err(str::to_owned)?;
    if !firm_sign::valid_deployment(&licence.deployment_id) {
        return Err("licence.deployment_id must be a lowercase UUID".into());
    }
    let credential = || read_cred(file).map_err(|_| "cannot read sign.credential_file".to_owned());
    let exchange =
        SessionBridge::new(server.clone(), trust, credential()?, SignAdmission::AUDIENCE, issuer).map_err(|_| "cannot build Sign session bridge")?;
    let admission = SignAdmission::new(server.clone(), trust, credential()?, issuer.into(), installation_id.clone())
        .map_err(|_| "cannot build Sign admission client")?;
    let firm_credential = Arc::new(load_credential(&licence.credential_file).map_err(|_| "cannot load firm credential")?);
    let firm = firm_sign::FirmSign::new(origin, licence.deployment_id.clone(), Arc::clone(&firm_credential));
    let hosted = linchpin_app::sign_registration::HostedHttp::new(&licence.origin, origin, licence.deployment_id.clone(), firm_credential)?;
    // Desktop setup marks installs with built-in addresses, not the firms already connected by hand.
    let required = sc.state_dir.join("sign-registration-required").try_exists().map_err(|_| "cannot read the Sign registration setting")?;
    let registration = linchpin_app::sign_registration::Registrar::new(Arc::new(hosted), sc.state_dir.clone(), required);
    let files = ModuleFiles::load(&sc.module_dir, "sign").map_err(|_| "cannot load sign.module_dir")?;
    let drafts = Arc::new(linchpin_app::sign_drafts::DraftStore::open(&sc.state_dir).map_err(|e| format!("sign.state_dir: {e}"))?);
    let records = Arc::new(linchpin_app::sign_records::RecordStore::new(drafts.records_dir(), Arc::clone(&drafts)));
    // Reads the SMTP password file now, so a missing secret refuses the start.
    if let Some(mail) = &mail {
        linchpin_app::sign_mail::check(mail)?;
    }
    Ok(Some(router::SignState {
        exchange: Arc::new(exchange),
        admission: Arc::new(admission),
        firm: Arc::new(firm),
        files: Arc::new(files),
        installation_id: installation_id.clone(),
        drafts: Some(drafts),
        mail: mail.map(|mail| mail as Arc<dyn linchpin_sendmail::MailTransport>),
        records: Some(records),
        registration: Some(Arc::new(registration)),
    }))
}

/// Auth admission clients for licence actions, on the plan credentials.
fn build_admission(
    pc: &linchpin_app::config::PlanConfig,
    ad: &linchpin_app::config::AdmissionConfig,
    server: &Server,
    issuer: &str,
    trust: &Trust,
) -> Result<(linchpin_auth_client::admission::PlanAdmission, linchpin_auth_client::admission::PlanAdmission), String> {
    use linchpin_auth_client::admission::{PlanAdmission, PlanProduct};
    let one = |file: &std::path::Path, installation: &str, product: PlanProduct, name: &str| {
        let cred = read_cred(file).map_err(|e| format!("cannot read {name}_credential_file: {e}"))?;
        PlanAdmission::new(server.clone(), trust, cred, issuer.to_owned(), installation.to_owned(), product)
            .map_err(|_| format!("plan.admission.{name}_installation_id must be lps_ followed by 32 lowercase hex characters"))
    };
    Ok((
        one(&pc.sign_credential_file, &ad.sign_installation_id, PlanProduct::Sign, "sign")?,
        one(&pc.share_credential_file, &ad.share_installation_id, PlanProduct::Share, "share")?,
    ))
}

fn load_auth_trust(path: Option<&std::path::Path>) -> std::io::Result<Trust> {
    match path {
        None => Ok(Trust::Platform),
        Some(path) => Trust::private_roots(read_bounded(path, 1024 * 1024)?)
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid Auth CA certificate bundle")),
    }
}

fn read_cred(path: &std::path::Path) -> std::io::Result<Secret> {
    let bytes = read_bounded(path, 256)?;
    let s = std::str::from_utf8(&bytes).map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "not valid UTF-8"))?.trim().to_owned();
    if !lower_hex(&s, 64) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "must be 64 lowercase hex characters"));
    }
    Ok(Secret::from_string(s))
}

fn fail(msg: &str) -> ExitCode {
    let _ = writeln!(std::io::stderr(), "error: {msg}");
    ExitCode::FAILURE
}

fn read_bounded(path: &std::path::Path, limit: u64) -> std::io::Result<Vec<u8>> {
    use std::io::Read as _;
    let f = std::fs::File::open(path)?;
    let mut buf = Vec::new();
    f.take(limit + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > limit {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "file too large"));
    }
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg_with(sign: Option<&str>, firm: Option<&str>) -> Config {
        let mut s = r#"{"listen":"127.0.0.1:7000","auth_origin":"https://localhost:8443","auth_installation_id":"lpa_test","audience":"linchpin:app:session","service_credential_file":"unused","expected_hostname":"localhost""#.to_owned();
        if let Some(d) = sign {
            s.push_str(&format!(r#","sign":{{"module_dir":"m","state_dir":"{d}"}}"#));
        }
        if let Some(d) = firm {
            s.push_str(&format!(r#","firm_settings":{{"state_dir":"{d}"}}"#));
        }
        s.push('}');
        serde_json::from_str(&s).unwrap()
    }

    #[test]
    fn firm_settings_resolution_fallback_and_explicit() {
        assert_eq!(resolve_firm_settings_dir(&cfg_with(None, None)).unwrap(), None);
        assert_eq!(resolve_firm_settings_dir(&cfg_with(Some("/sign"), None)).unwrap(), Some(PathBuf::from("/sign")));
        assert_eq!(resolve_firm_settings_dir(&cfg_with(None, Some("/firm"))).unwrap(), Some(PathBuf::from("/firm")));
        assert_eq!(resolve_firm_settings_dir(&cfg_with(Some("/sign"), Some("/sign"))).unwrap(), Some(PathBuf::from("/sign")));
    }

    #[test]
    fn firm_settings_open_without_sign_and_only_once() {
        let dir = std::env::temp_dir().join(format!("linchpin-firm-alone-{}", std::process::id()));
        let config = cfg_with(None, dir.to_str());
        let first = open_firm_settings(&config, false).unwrap();
        assert!(first.0.is_some());
        assert!(open_firm_settings(&config, false).is_err(), "a second process cannot use the folder");
        drop(first);
        assert!(open_firm_settings(&config, false).is_ok());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn firm_settings_relocation_with_existing_record_refuses() {
        let base = std::env::temp_dir().join(format!("linchpin-firm-reloc-{}", std::process::id()));
        let sign_dir = base.join("sign");
        let firm_dir = base.join("firm");
        std::fs::create_dir_all(&sign_dir).unwrap();
        std::fs::write(sign_dir.join("firm-settings.bin"), b"synthetic").unwrap();
        let err = resolve_firm_settings_dir(&cfg_with(Some(sign_dir.to_str().unwrap()), Some(firm_dir.to_str().unwrap()))).unwrap_err();
        assert!(err.contains("firm_settings.state_dir"), "{err}");
        // Once the record exists in the new directory too, startup proceeds.
        std::fs::create_dir_all(&firm_dir).unwrap();
        std::fs::write(firm_dir.join("firm-settings.bin"), b"synthetic").unwrap();
        assert_eq!(resolve_firm_settings_dir(&cfg_with(Some(sign_dir.to_str().unwrap()), Some(firm_dir.to_str().unwrap()))).unwrap(), Some(firm_dir));
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn legacy_sign_config_leaves_the_other_workspaces_available() {
        let config = serde_json::from_str(r#"{"module_dir":"unopened-module", "state_dir":"unopened-state"}"#).unwrap();
        let server = Server::parse("https://auth.example.invalid").unwrap();
        assert!(build_sign(&config, None, None, &server, "unused", &Trust::Platform).unwrap().is_none());
    }

    #[test]
    fn auth_ca_is_optional_and_invalid_roots_fail_closed() {
        let config = r#"{"listen":"127.0.0.1:7000","auth_origin":"https://localhost:8443","auth_installation_id":"lpa_test","audience":"linchpin:app:session","service_credential_file":"unused","expected_hostname":"localhost"}"#;
        let parsed: Config = serde_json::from_str(config).unwrap();
        assert!(parsed.auth_ca_file.is_none());
        assert!(matches!(load_auth_trust(None).unwrap(), Trust::Platform));
        let with_ca = config.replace("\"auth_origin\"", "\"auth_ca_file\":\"synthetic.pem\",\"auth_origin\"");
        let parsed: Config = serde_json::from_str(&with_ca).unwrap();
        assert_eq!(parsed.auth_ca_file.as_deref(), Some(std::path::Path::new("synthetic.pem")));
        assert!(Server::parse("http://127.0.0.1:8443").is_err());
        let server = Server::parse("https://localhost:8443").unwrap();
        for pem in [b"".as_slice(), b"not a certificate"] {
            let trust = Trust::Roots(Arc::new(pem.to_vec()));
            assert!(SessionBridge::new(server.clone(), &trust, Secret::from_string("0".repeat(64)), "linchpin:app:session", "lpa_test").is_err());
        }
    }

    #[test]
    fn auth_ca_file_read_is_bounded_and_missing_fails() {
        let dir = std::env::temp_dir().join(format!("linchpin-app-ca-test-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("ca.pem");
        assert!(load_auth_trust(Some(&file)).is_err());
        std::fs::write(&file, vec![b'x'; 1024 * 1024 + 1]).unwrap();
        assert!(load_auth_trust(Some(&file)).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
