//! The installation of an app that is a separate download, such as Finance: the review of the version that
//! the licensing service offers, one approval, and the progress. The installer on the server does the work.

use super::{
    APPS, AVAILABLE, Activation, Admin, AppPlugin, AppState, Arc, Button, Column, DefaultBodyLimit, Deserialize, HeaderMap, Icon, IntoResponse,
    Inventory, Message, Method, Mutex, OneToken, Op, PACKAGES, Page, Path, Redirect, Response, Router, SERVICE, SMALL_LIMIT, State, StatusCode, Stop,
    Submitted, Tone, alert, app_about, app_notice, approval, confirm_form, get, header, html_escape, list, post, state_html, table, valid_digest,
    words,
};
use crate::installer::{Installer, Step, approval_digest, refused_message};
use linchpin_app_package::{Connection, Package, PackageId, request};

const SEPARATE: &str = "/app/admin/plugins/apps";
const NOT_RUNNING: &str =
    "The installer does not run on this server. Ask the person who installed Linchpin to start it. Until then, an app cannot be installed here.";
/// The page loads itself again after this many seconds while an installation runs.
const LOOK_AGAIN: &str = "5";

pub(super) fn routes() -> Router<AppState> {
    let small = || DefaultBodyLimit::max(SMALL_LIMIT);
    Router::new()
        .route("/app/admin/plugins/apps/{app}", get(review))
        .route("/app/admin/plugins/apps/{app}/install", post(install).layer(small()))
        .route("/app/admin/plugins/apps/{app}/progress", get(progress))
}

/// The package of an app. `None`: the app is in the Linchpin release.
fn package_of(app: AppPlugin) -> PackageId {
    match app {
        AppPlugin::Draft => PackageId::Draft,
        AppPlugin::Assistant => PackageId::Assistant,
        AppPlugin::Finance => PackageId::Finance,
        AppPlugin::Time => PackageId::Time,
    }
}

pub(super) fn is_separate(app: AppPlugin) -> bool {
    app != AppPlugin::Draft
}

/// The way from another page to the installation. `present`: the server already has a version of the app.
pub(super) fn link(app: AppPlugin, present: bool) -> String {
    let (id, name) = (app.name(), words(app).name);
    if present {
        format!("<p><a href=\"{SEPARATE}/{id}\">Check for a new version of {name}</a></p>")
    } else {
        open(&format!("{SEPARATE}/{id}"), Button::soft(&format!("Review and install {name}")))
    }
}

/// A button that opens another page and changes nothing.
fn open(address: &str, button: Button) -> String {
    format!("<form method=\"get\" action=\"{address}\">{}</form>", button.submit())
}

/// An app of this list, its package and the installer, or the page that says why there is none.
fn parts<'a>(s: &'a AppState, admin: &Admin, name: &str) -> Result<(AppPlugin, PackageId, &'a Arc<Installer>), Stop> {
    let found = AppPlugin::ALL.into_iter().find(|app| app.name() == name).map(|app| (app, package_of(app)));
    let Some((app, package)) = found else { return Err(admin.stop(StatusCode::NOT_FOUND, "That app was not found.")) };
    let installer = s.licence.as_ref().and_then(|licence| licence.installer.as_ref());
    let installer = installer.ok_or_else(|| admin.stop(StatusCode::SERVICE_UNAVAILABLE, NOT_RUNNING))?;
    Ok((app, package, installer))
}

async fn review(State(s): State<AppState>, headers: HeaderMap, Path(name): Path<String>) -> Page {
    let admin = Admin::open(&s, headers, "Install an app", false).await?;
    let (app, id, installer) = parts(&s, &admin, &name)?;
    if installer.job(id).is_some_and(|job| job.step.is_running()) {
        return Ok(to_progress(app));
    }
    let inventory = admin.or_stop(admin.inventory().await)?;
    let licence = inventory.app(app);
    if licence != Some(Activation::Active) {
        let notice = licence.map_or_else(
            || Message::info(&format!("{} is not set up on this server. Ask the person who installed Linchpin.", words(app).name)).to_string(),
            |licence| app_notice(app, licence, inventory.installed(app.package_id()).is_some(), false),
        );
        return Ok(admin.show(&notice));
    }
    let Some(status) = installer.status() else {
        return Ok(admin.respond(StatusCode::SERVICE_UNAVAILABLE, admin.title, &Message::warn(NOT_RUNNING).to_string()));
    };
    if status.state == request::State::Installing {
        return Ok(to_progress(app));
    }
    let asked = installer.clone();
    let offer = tokio::task::spawn_blocking(move || asked.offer(id)).await.unwrap_or(Err(linchpin_app_package::download::Refused::Unavailable));
    let offer = offer.map_err(|refused| admin.stop(StatusCode::SERVICE_UNAVAILABLE, refused_message(refused)))?;
    let Some(package) = offer.app() else {
        return Err(admin.stop(StatusCode::BAD_GATEWAY, refused_message(linchpin_app_package::download::Refused::Package)));
    };
    let digest = approval_digest(&offer);
    let words = words(app);
    let present = status.installed(id);
    let facts = facts(&digest, package, &offer.packages, offer.bytes(), &status);
    let action = if present.is_some_and(|present| present.revision >= package.revision) {
        let next = match newest(&admin, app, &inventory).await {
            Some(address) => format!("<a href=\"{address}\">Review and approve {}</a>", words.name),
            None => format!("<a href=\"{PACKAGES}/{}\">Open {}</a>", app.package_id(), words.name),
        };
        format!("{}<p>{next}</p>", Message::good("The server has this version."))
    } else if !package.can_install() {
        Message::info("This version needs a newer Linchpin release. Ask the person who installed Linchpin to update Linchpin first.").to_string()
    } else if let Some(token) = admin.mint("app-install", &target(app, &digest)) {
        let stops = if present.is_some() {
            format!(
                "<p>Nobody can open {} during the update. If the new version does not start, the earlier version and its data come back.</p>",
                words.name
            )
        } else {
            String::new()
        };
        confirm_form(
            &format!("{SEPARATE}/{}/install", app.name()),
            &format!(
                "<input type=\"hidden\" name=\"digest\" value=\"{digest}\">\
                 <input type=\"hidden\" name=\"version\" value=\"{}\">{stops}\
                 <p class=\"muted\">You can use this form for 5 minutes. After that, load the page again.</p>",
                html_escape(&package.version)
            ),
            &token,
            "Approve and install",
            AVAILABLE,
        )
    } else {
        alert("The installation cannot start now. Load this page again.")
    };
    Ok(admin.show(&format!(
        "<section class=\"card\" aria-labelledby=\"h-review\"><h2 id=\"h-review\">{} {}</h2>\
         <p>Source: made and signed by Linchpin. It is a separate download for your licence. This is not an approval.</p>\
         <dl>{facts}{}{action}</section>",
        words.name,
        html_escape(&package.version),
        app_about(app)
    )))
}

/// What the administrator approves.
fn facts(digest: &str, package: &Package, packages: &[(String, Package)], bytes: u64, status: &request::Status) -> String {
    let state = status
        .installed(package.id)
        .map_or("Not installed.".to_owned(), |present| format!("Version {} is installed.", html_escape(&present.version)));
    // The package names it, and the installer adds it if it is absent or too old.
    let needed: String = package
        .requires
        .iter()
        .filter(|(id, lowest)| status.installed(*id).is_none_or(|present| present.revision < *lowest))
        .filter_map(|(id, _)| packages.iter().find(|(_, other)| other.id == *id))
        .map(|(_, other)| match other.id {
            PackageId::Register => {
                let pause = match package.id {
                    PackageId::Time if status.installed(PackageId::Finance).is_some() => " Finance stops while the Register updates.",
                    PackageId::Finance if status.installed(PackageId::Time).is_some() => " Time stops while the Register updates.",
                    _ => "",
                };
                format!(
                    "<dt>Also installs</dt><dd>The Register {}. It keeps the companies, contacts and matters.{pause}</dd>",
                    html_escape(&other.version)
                )
            }
            PackageId::Finance | PackageId::Assistant | PackageId::Time | PackageId::Draft => String::new(),
        })
        .collect();
    let network = network_facts(package.id, &package.connections);
    format!(
        "<dt>State</dt><dd>{state}</dd><dt>Runs on</dt><dd>This firm's server</dd><dt>Download</dt><dd>At most {} MB</dd>{needed}\
         {network}<dt>Package</dt><dd>{}</dd><dt>Digest</dt><dd><code>{digest}</code></dd>",
        bytes.div_ceil(1_000_000),
        package.id.id()
    )
}

fn network_facts(id: PackageId, connections: &[Connection]) -> String {
    if id == PackageId::Assistant {
        return "<dt>Can reach</dt><dd>Only approved AI providers through the optional relay.</dd>\
                <dt>Internet</dt><dd>Off by default. If the operator enables the relay, Assistant can send questions and excerpts to approved providers over HTTPS on port 443.</dd>".to_owned();
    }
    let calls = connections.iter().map(|connection| {
        match connection {
            Connection::Auth => "Sign-in, to check who opens it",
            Connection::Plugins => "The plugin service, to check the access and the licence",
            Connection::Register => "The Register, for contacts and matters",
        }
        .to_owned()
    });
    format!("<dt>Can reach</dt><dd>{}</dd><dt>Internet</dt><dd>No access</dd>", list(calls))
}

#[test]
fn only_assistant_discloses_the_optional_provider_relay() {
    let assistant = network_facts(PackageId::Assistant, &[]);
    assert!(assistant.contains("Off by default") && assistant.contains("approved providers over HTTPS") && !assistant.contains("No access"));
    for app in [PackageId::Draft, PackageId::Finance, PackageId::Time, PackageId::Register] {
        let facts = network_facts(app, &[]);
        assert!(facts.contains("No access") && !facts.contains("relay"));
    }
}

/// The review page of a version that the server has, but that is not the installed one.
async fn newest(admin: &Admin, app: AppPlugin, inventory: &Inventory) -> Option<String> {
    admin.new_version(app, inventory).await.map(|(digest, _)| format!("{PACKAGES}/{}/versions/{digest}", app.package_id()))
}

fn target(app: AppPlugin, digest: &str) -> String {
    format!("{}:{digest}", app.name())
}

fn to_progress(app: AppPlugin) -> Response {
    Redirect::to(&format!("{SEPARATE}/{}/progress", app.name())).into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InstallApp {
    digest: String,
    version: String,
    confirm: String,
}

async fn install(State(s): State<AppState>, headers: HeaderMap, Path(name): Path<String>, form: Submitted<InstallApp>) -> Page {
    let admin = Admin::open(&s, headers, "Install an app", true).await?;
    let (app, id, installer) = parts(&s, &admin, &name)?;
    let form = admin.form(form)?;
    let version = form.version.len() <= 32 && form.version.bytes().all(|byte| byte.is_ascii_digit() || byte == b'.');
    if !valid_digest(&form.digest) || !version {
        return Err(admin.stop(StatusCode::BAD_REQUEST, "The form was not accepted. Nothing was changed."));
    }
    // The plugin service must accept this administrator before the server changes.
    let inventory = admin.or_stop(admin.inventory().await)?;
    if inventory.app(app) != Some(Activation::Active) {
        return Err(admin.stop(StatusCode::SERVICE_UNAVAILABLE, &format!("{} has no current licence. Nothing was changed.", words(app).name)));
    }
    admin.or_stop(admin.send(Op::Read, Method::Get, format!("{APPS}{}/receipt", app.name()), vec![]).await)?;
    admin.spend(Some(&form.confirm), "app-install", &target(app, &form.digest))?;
    if installer.start(id, form.version) {
        // The page of the administrator can close. The installation continues.
        tokio::spawn(run(admin, app, id, installer.clone(), form.digest));
    }
    Ok(to_progress(app))
}

/// Install the app, and then give the approval of this administrator to the plugin service.
async fn run(admin: Admin, app: AppPlugin, id: PackageId, installer: Arc<Installer>, digest: String) {
    let worker = installer.clone();
    let installed = tokio::task::spawn_blocking(move || worker.install(id, &digest)).await;
    let step = match installed.unwrap_or_else(|_| Err("The installation stopped. Check the app on the Available page.".to_owned())) {
        Err(message) => Step::Failed(message),
        Ok(manifest) => {
            installer.set(Step::Enabling);
            if enable_app(&admin, app, &manifest).await { Step::Ready } else { Step::NeedsApproval }
        }
    };
    installer.set(step);
}

/// The administrator approved this exact version. False: the session ended, or the plugin service refused.
async fn enable_app(admin: &Admin, app: AppPlugin, manifest: &str) -> bool {
    // The first token can be too old after a long download.
    let exchange = Arc::new(OneToken { exchange: admin.plugins.exchange.clone(), token: Mutex::default() });
    let package = app.package_id();
    let admin = Admin {
        title: admin.title,
        headers: HeaderMap::new(),
        session: admin.session.clone(),
        user_id: admin.user_id.clone(),
        shell: admin.shell.clone(),
        plugins: admin.plugins.clone(),
        exchange,
        members: None,
    };
    let Ok(detail) = admin.detail(package, manifest).await else { return false };
    if detail.app_opens() {
        return true;
    }
    if detail.uninstall_pending {
        return false;
    }
    let body = approval(&detail.manifest, manifest, "").to_string().into_bytes();
    admin.send(Op::Approve, Method::Put, format!("{SERVICE}/{package}/{manifest}/approval"), body).await.is_ok()
        && admin.send(Op::Enable, Method::Post, format!("{SERVICE}/{package}/{manifest}/enable"), vec![]).await.is_ok()
}

async fn progress(State(s): State<AppState>, headers: HeaderMap, Path(name): Path<String>) -> Page {
    let admin = Admin::open(&s, headers, "Install an app", false).await?;
    let (app, id, installer) = parts(&s, &admin, &name)?;
    let name = words(app).name;
    let status = installer.status();
    let job = installer.job(id);
    // This program can restart during an installation. The installer continues, and its status says so.
    let step = match (&job, &status) {
        (Some(job), _) => job.step.clone(),
        (None, Some(status)) if status.state == request::State::Installing => Step::Installing,
        _ => return Ok(Redirect::to(&format!("{SEPARATE}/{}", app.name())).into_response()),
    };
    let version = job.map_or(String::new(), |job| format!(" {}", html_escape(&job.version)));
    let running = step.is_running();
    let result = match &step {
        Step::Downloading { .. } | Step::Installing | Step::Enabling => {
            Message::info("The installation continues if you leave this page. This page shows the result.").to_string()
        }
        Step::Ready => {
            admin.plugins.not_activated.package_changed();
            format!(
                "{}{}",
                Message::good(&format!("{name} is ready.")),
                open(&format!("{PACKAGES}/{}", app.package_id()), Button::main(&format!("Choose who can use {name}")))
            )
        }
        Step::NeedsApproval => format!(
            "{}<p><a href=\"{AVAILABLE}\">Review and approve {name}</a></p>",
            Message::warn(&format!("{name} runs on the server, but its approval did not finish. Nobody can open it before you approve it."))
        ),
        Step::Failed(reason) => format!(
            "{}{}",
            Message::bad(&format!("{name} was not installed. {}", html_escape(reason))),
            open(&format!("{SEPARATE}/{}", app.name()), Button::soft("Try again"))
        ),
    };
    let again = if running { format!("<p><a href=\"{SEPARATE}/{}/progress\">Check again</a></p>", app.name()) } else { String::new() };
    let mut page = admin.show(&format!(
        "<section class=\"card\" aria-labelledby=\"h-progress\"><h2 id=\"h-progress\">{name}{version}</h2>{}{result}{again}</section>",
        steps(&step)
    ));
    if running {
        page.headers_mut().insert(header::REFRESH, header::HeaderValue::from_static(LOOK_AGAIN));
    }
    Ok(page)
}

/// The three steps, with a word for the state of each one. A failure already has its message.
fn steps(step: &Step) -> String {
    let at = match step {
        Step::Downloading { .. } => 0,
        Step::Installing => 1,
        Step::Enabling => 2,
        Step::Ready => 3,
        Step::NeedsApproval | Step::Failed(_) => return String::new(),
    };
    let download = match step {
        Step::Downloading { done, total } if *total > 0 => format!("Download, {} of {} MB", done / 1_000_000, total.div_ceil(1_000_000)),
        _ => "Download".to_owned(),
    };
    let rows = [download, "Start on the server".to_owned(), "Turn on".to_owned()].into_iter().enumerate().map(|(index, name)| {
        let state = match index.cmp(&at) {
            std::cmp::Ordering::Less => state_html("Done", Icon::Check, Tone::Good),
            std::cmp::Ordering::Equal => state_html("In progress", Icon::Info, Tone::Info),
            std::cmp::Ordering::Greater => state_html("Waiting", Icon::Info, Tone::Plain),
        };
        vec![name, state]
    });
    table("h-progress", &[Column::Name("Step"), Column::State("State")], rows)
}
