//! Synthetic Windows staff stack. No production enrolment or recipient ingress.
//!
//! Preparation is driven by the append-only `staff_journal`, which is the single
//! owner of the `staff-stack` file. Each step is recorded before the next one
//! depends on it, so an interrupted run resumes from the first missing step.
use std::{io::Read, path::Path, process::Stdio};

use serde_json::Value;
use zeroize::Zeroizing;

use super::{
    PilotError, PullError, full_id,
    mail_init::{self, Provided},
    recipient, resume, serve_policy,
    staff_journal::{self, Binding, Event, JournalError, LegacyRecord, Opened, StaffJournal, Step},
    tailscale_device::{CLI, SOCKET, StaffDevice, capture, wslc_path},
    wslc::{PreparedImages, run_wslc, run_wslc_stdin},
};

pub const ADMIN_EMAIL: &str = "admin@example.invalid";

/// Post-login destination for the pilot admin: the Settings directory
/// (`/app/admin`), which links onward to the Get started checklist.
pub fn onboarding_url(hostname: &str) -> String {
    format!("https://{hostname}/login?next=/app/admin")
}

/// Unauthenticated readiness probes after the stack starts: the login page
/// must serve, and the admin directory must refuse anonymous access.
pub const READINESS_PROBES: [(&str, u16); 2] = [("/login", 200), ("/app/admin", 401)];
const ROLES: [&str; 3] = ["auth", "app", "share"];

pub struct RunningPilot {
    pub onboarding_url: String,
    helper: String,
    auth_mount: String,
}

fn inspect(wslc: &Path, id: &str, name: &str, image: &str, network: &str, mounts: &[&str], args: &[&str], retain: bool) -> Result<bool, PullError> {
    if !full_id(id) {
        return Err(PullError);
    }
    let bytes = capture(wslc, &["container", "inspect", id])?;
    let records: [Value; 1] = serde_json::from_slice(&bytes).map_err(|_| PullError)?;
    let [record] = records;
    let bindings = &record["HostConfig"]["PortBindings"];
    let actual_mounts = record["Mounts"].as_array().ok_or(PullError)?;
    let mounts_match = actual_mounts.len() == mounts.len()
        && mounts.iter().all(|spec| {
            let Some((name, target)) = spec.strip_prefix("type=volume,source=").and_then(|suffix| suffix.split_once(",target=")) else {
                return false;
            };
            let (target, writable) = target.strip_suffix(",readonly").map_or((target, true), |target| (target, false));
            actual_mounts
                .iter()
                .any(|mount| mount["Type"] == "volume" && mount["Name"] == name && mount["Destination"] == target && mount["RW"] == writable)
        });
    let expected_cmd = serde_json::to_value(args).map_err(|_| PullError)?;
    if !mounts_match
        || record["Name"].as_str().map(|value| value.trim_start_matches('/')) != Some(name)
        || record["Config"]["Cmd"] != expected_cmd
        || (retain && record["HostConfig"]["RestartPolicy"]["Name"] != "always")
        || record["Id"] != id
        || record["Image"] != image
        || record["HostConfig"]["NetworkMode"] != network
        || record["HostConfig"]["PublishAllPorts"] != false
        || !(bindings.is_null() || bindings.as_object().is_some_and(|ports| ports.is_empty()))
    {
        return Err(PullError);
    }
    record["State"]["Running"].as_bool().ok_or(PullError)
}

fn create(
    wslc: &Path,
    name: &str,
    image: &str,
    network: &str,
    mounts: &[&str],
    args: &[&str],
    retain: bool,
    interactive: bool,
) -> Result<String, PullError> {
    let mut command = vec!["create", "--pull", "never", "--name", name, "--network", network];
    if retain {
        command.extend(["--restart", "always"]);
    }
    if interactive {
        command.push("--interactive");
    }
    for mount in mounts {
        command.extend(["--mount", mount]);
    }
    command.push(image);
    command.extend_from_slice(args);
    let output = capture(wslc, &command)?;
    let id = std::str::from_utf8(&output).map_err(|_| PullError)?.trim();
    if inspect(wslc, id, name, image, network, mounts, args, retain)? {
        return Err(PullError);
    }
    Ok(id.to_owned())
}

/// Run a helper. A container left behind under the same deterministic name means
/// a previous run was interrupted mid-step, so its outcome is unknown: fail
/// closed rather than guess. A helper is removed (never forced) only after it
/// exited successfully; on attach failure or timeout it is left in place, so its
/// leftover name makes the interrupted step fail closed instead of re-running a
/// non-idempotent side effect. Callers record intent before any such step.
fn once(wslc: &Path, name: &str, image: &str, network: &str, mounts: &[&str], args: &[&str]) -> Result<Vec<u8>, PilotError> {
    if capture(wslc, &["container", "inspect", name]).is_ok() {
        return Err(PilotError::SavedState);
    }
    let id = create(wslc, name, image, network, mounts, args, false, false)?;
    let output = capture(wslc, &["start", "--attach", &id])?;
    remove_exited(wslc, &id);
    Ok(output)
}

fn once_stdin(wslc: &Path, name: &str, image: &str, mounts: &[&str], args: &[&str], input: &[u8]) -> Result<(), PilotError> {
    if capture(wslc, &["container", "inspect", name]).is_ok() {
        return Err(PilotError::SavedState);
    }
    let id = create(wslc, name, image, "none", mounts, args, false, true)?;
    run_wslc_stdin(wslc, &["start", "--attach", "--interactive", &id], input, 30)?;
    remove_exited(wslc, &id);
    Ok(())
}

/// Removes a helper that has already exited successfully. Not forced, so a
/// container still running is never killed. A failed removal leaves a stopped
/// helper whose step is already complete; it is ignored rather than turning a
/// finished step into a failure.
fn remove_exited(wslc: &Path, id: &str) {
    let _ = run_wslc(wslc, &["remove", id], Stdio::null(), None, 30);
}

/// Create a named service container, or adopt the identical one a previous
/// interrupted run left behind before its ID was recorded. A container present
/// but not exactly what this run would create fails closed; nothing is removed.
fn create_service(wslc: &Path, name: &str, image: &str, network: &str, mounts: &[&str], args: &[&str]) -> Result<String, PilotError> {
    if let Ok(bytes) = capture(wslc, &["container", "inspect", name]) {
        let records: [Value; 1] = serde_json::from_slice(&bytes).map_err(|_| PilotError::SavedState)?;
        let id = records[0]["Id"].as_str().ok_or(PilotError::SavedState)?.to_owned();
        inspect(wslc, &id, name, image, network, mounts, args, true).map_err(|_| PilotError::SavedState)?;
        return Ok(id);
    }
    create(wslc, name, image, network, mounts, args, true, false).map_err(PilotError::from)
}

fn serve(wslc: &Path, device: &StaffDevice) -> Result<(), PullError> {
    let base = ["exec", &device.container_id, CLI, SOCKET, "serve"];
    let status_args = [&base[..], &["status", "--json"]].concat();
    let read = || {
        let bytes = capture(wslc, &status_args)?;
        serde_json::from_slice::<Value>(&bytes).map_err(|_| PullError)
    };
    let host = format!("{}:443", device.hostname);
    let current = read()?;
    if !serve_policy::current_status_acceptable(&current, &host) {
        return Err(PullError);
    }
    for (path, target) in [("/app/", "http://127.0.0.1:7000/app/"), ("/", "http://127.0.0.1:8083")] {
        if current["Web"][&host]["Handlers"][path]["Proxy"] != target {
            let args = [&base[..], &["--bg", "--https=443", "--set-path", path, target]].concat();
            run_wslc(wslc, &args, Stdio::null(), None, 30)?;
        }
    }
    let configured = read()?;
    if !serve_policy::configured_status_acceptable(&configured, &host) {
        return Err(PullError);
    }
    Ok(())
}

fn journal_error(error: JournalError) -> PilotError {
    match error {
        JournalError::Io => PilotError::Operation,
        JournalError::SavedState => PilotError::SavedState,
    }
}

/// The next step, or the fail-closed outcome for a gap the planner refuses to
/// guess at. [`staff_journal::next_step`] treats a `*Started` with no matching
/// `*Persisted`, and an interrupted fixture prepare, as `SavedState`; where the
/// gap names a durable artifact, the verified-resume seam decides whether it may
/// be reused instead.
fn next_or_gap(events: &[Event]) -> Result<Step, PilotError> {
    match staff_journal::next_step(events) {
        Ok(step) => Ok(step),
        Err(JournalError::SavedState) => Err(gap_error(events)),
        Err(error) => Err(journal_error(error)),
    }
}

/// Resolve a gap the planner fails closed at. An interrupted fixture prepare
/// names no artifact and stays `SavedState`. A named credential or the Web
/// configuration is offered to the verified-resume seam: with no live verifier
/// the pilot seam observes `Conflict`, so the artifact is preserved and the run
/// stops with [`PilotError::Conflict`] instead of re-creating it.
fn gap_error(events: &[Event]) -> PilotError {
    let Some(artifact) = staff_journal::gap(events) else {
        return PilotError::SavedState;
    };
    match resume::resume(&resume::PilotSeam, artifact, || Err(resume::Error::Operation)) {
        Err(resume::Error::Conflict(_)) => PilotError::Conflict(artifact),
        Err(resume::Error::Operation) => PilotError::Operation,
        // Unreachable with the fail-closed pilot seam: reuse is permitted only
        // after a `Verified` observation, which the seam never reports. Keep the
        // planner's stop if a real verifier is ever wired in.
        Ok(()) => PilotError::SavedState,
    }
}

fn binding_matches(binding: &Binding, device: &StaffDevice, images: [&str; 4]) -> bool {
    binding.device_container_id == device.container_id
        && binding.hostname == device.hostname
        && binding.init_image_id == images[0]
        && binding.auth_image_id == images[1]
        && binding.web_image_id == images[2]
        && binding.share_image_id == images[3]
}

fn legacy_matches(record: &LegacyRecord, device: &StaffDevice, images: [&str; 4]) -> bool {
    record.device_container_id == device.container_id
        && record.hostname == device.hostname
        && record.init_image_id == images[0]
        && record.auth_image_id == images[1]
        && record.web_image_id == images[2]
        && record.share_image_id == images[3]
}

/// The Auth installation id from `fresh-init`/`resume-init` output. The journal
/// stores it verbatim, so it must already satisfy the journal's own rule.
fn auth_identity(output: &[u8]) -> Result<String, PullError> {
    let identity = std::str::from_utf8(output).map_err(|_| PullError)?.trim().strip_prefix("auth installation id: ").ok_or(PullError)?;
    let hex = identity.strip_prefix("lpa_").ok_or(PullError)?;
    (hex.len() == 32 && hex.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))).then(|| identity.to_owned()).ok_or(PullError)
}

/// Owner mail before an Auth init step: validate the owner, gate it, write or
/// adopt the password file and send the confirmation. A build with no provided
/// owner keeps its synthetic admin and does no mail work.
fn prepare_owner_mail(owner_mail: Option<&Provided>) -> Result<Option<mail_init::Owner>, mail_init::MailInitError> {
    match owner_mail {
        Some(provided) => mail_init::write_and_confirm(provided).map(Some),
        None => Ok(None),
    }
}

/// The admin identity for the Auth init arguments: the provided owner, or the
/// synthetic fixture in a build that has none.
fn admin_identity(owner: Option<&mail_init::Owner>) -> (&str, &str) {
    match owner {
        Some(owner) => (&owner.email, &owner.display_name),
        None => (ADMIN_EMAIL, mail_init::FIXTURE_OWNER_NAME),
    }
}

fn product_id(wslc: &Path, name: &str, helper: &str) -> Result<String, PilotError> {
    let output = once(wslc, name, helper, "none", &[], &["product-id"])?;
    let id = std::str::from_utf8(&output).map_err(|_| PilotError::Operation)?.trim();
    let hex = id.strip_prefix("lps_").ok_or(PilotError::Operation)?;
    (hex.len() == 32 && hex.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))).then(|| id.to_owned()).ok_or(PilotError::Operation)
}

fn issue_credential(wslc: &Path, name: &str, image: &str, mounts: &[&str], audience: &str, product: &str, out: &str) -> Result<(), PilotError> {
    once(
        wslc,
        name,
        image,
        "none",
        mounts,
        &["admission", "credential", "--data-dir", "/state/data", "--audience", audience, "--product-installation-id", product, "--out", out],
    )
    .map(|_| ())
}

fn import_licence(wslc: &Path, helper: &str, fixture: &str, deployment: &str, licence_origin: &str, credential: &str) -> Result<(), PilotError> {
    let scratch = tempfile::Builder::new().prefix("linchpin-licence-").tempdir().map_err(|_| PilotError::Operation)?;
    let name = scratch.path().file_name().and_then(|name| name.to_str()).ok_or(PilotError::Operation)?;
    once_stdin(wslc, name, helper, &[fixture], &["licence", deployment, licence_origin], credential.as_bytes())
}

pub fn start(
    images: &PreparedImages,
    device: &StaffDevice,
    deployment: &str,
    licence_origin: &str,
    credential: &str,
    owner_mail: Option<mail_init::Provided>,
    mut progress: impl FnMut(&'static str),
) -> Result<RunningPilot, PilotError> {
    // A production build requires real owner mail; it never falls back to the
    // synthetic fixture admin. A pilot build keeps the fixture path.
    if owner_mail.is_none() && mail_init::PRODUCTION {
        return Err(PilotError::OwnerMail(mail_init::MailInitError::OwnerMailInput));
    }
    // A production build requires the real firm recipient URL; it never announces
    // the synthetic fixture. A supplied URL is validated either build. The staff
    // node's own hostname is never accepted (operator decision #4). Read here,
    // not threaded through the launcher: the URL is not a secret, and a
    // parameter would exceed the denied `too_many_arguments` bound.
    let recipient = match recipient::from_env().map_err(PilotError::Recipient)? {
        Some(text) => recipient::public_url(&text, &device.hostname).map_err(PilotError::Recipient)?.into_string(),
        None if mail_init::PRODUCTION => return Err(PilotError::Recipient(recipient::RecipientError::Missing)),
        None => recipient::FIXTURE_RECIPIENT_URL.to_owned(),
    };
    let wslc = wslc_path()?;
    let helper = images.image_id("init").ok_or(PullError)?;
    let auth = images.image_id("auth").ok_or(PullError)?;
    let web = images.image_id("app").ok_or(PullError)?;
    let share = images.image_id("share").ok_or(PullError)?;
    let prefix = format!("linchpin-{}", device.token);
    let fixture = format!("type=volume,source={prefix}-fixture,target=/fixture");
    let fixture_read = format!("{fixture},readonly");
    let auth_mount = format!("type=volume,source={prefix}-auth,target=/state");
    let auth_init = format!("type=volume,source={prefix}-auth,target=/auth");
    let share_mount = format!("type=volume,source={prefix}-share,target=/state");
    let share_init = format!("type=volume,source={prefix}-share,target=/share");
    let network = format!("container:{}", device.container_id);
    let share_args: [&str; 13] = [
        "serve",
        "--db",
        "/state/data/share.sqlite",
        "--blobs",
        "/state/data/blobs",
        "--listen",
        "127.0.0.1:8081",
        "--recipient-listen",
        "127.0.0.1:8082",
        "--public-url",
        recipient.as_str(),
        "--viewer-dir",
        "/opt/linchpin/share-viewer",
    ];
    let args: [&[&str]; 3] = [&["serve", "--config", "/fixture/auth.json", "--admission"], &["--config", "/fixture/web.json"], &share_args];
    let mounts: [&[&str]; 3] = [&[&auth_mount, &fixture_read], &[&fixture_read], &[&share_mount]];
    let stem = device.root.join("staff-stack");

    // The journal owns `staff-stack`. A new file is bound to this device and
    // release; a current file must match them; a legacy file is adopted
    // read-only, and only when it recorded all three service containers.
    // `_legacy_lock` holds the legacy journal's exclusive lock for the whole
    // startup; the legacy bytes are never written.
    let (mut journal, legacy_ids, _legacy_lock) = match staff_journal::open(&stem).map_err(journal_error)? {
        Opened::New(journal) => {
            let mut journal = journal;
            let binding = Binding {
                device_container_id: device.container_id.clone(),
                hostname: device.hostname.clone(),
                init_image_id: helper.to_owned(),
                auth_image_id: auth.to_owned(),
                web_image_id: web.to_owned(),
                share_image_id: share.to_owned(),
                helper_suffix: staff_journal::new_helper_suffix().map_err(journal_error)?,
            };
            journal.initialize(binding).map_err(journal_error)?;
            (Some(journal), None, None)
        }
        Opened::Current(journal) => {
            let binding = journal.binding().ok_or(PilotError::SavedState)?;
            if !binding_matches(binding, device, [helper, auth, web, share]) {
                return Err(PilotError::SavedState);
            }
            (Some(journal), None, None)
        }
        Opened::Legacy(record, lock) => {
            if !legacy_matches(&record, device, [helper, auth, web, share]) {
                return Err(PilotError::SavedState);
            }
            (None, Some(record.container_ids.ok_or(PilotError::SavedState)?), Some(lock))
        }
    };
    let suffix = journal.as_ref().and_then(StaffJournal::binding).map(|binding| binding.helper_suffix.clone());

    let mut ids = legacy_ids;
    let mut licence_validated = false;
    if let Some(journal) = journal.as_mut() {
        progress("Preparing the synthetic firm…");
        loop {
            let suffix = suffix.as_deref().ok_or(PilotError::SavedState)?;
            match next_or_gap(journal.events())? {
                Step::Done => break,
                Step::PrepareFixture => {
                    // The prepare helper regenerates the CA and keys, so record the
                    // intent first: a crash leaves `FixturePrepareStarted` without
                    // `FixturePrepared` and the planner then fails closed.
                    journal.append(Event::FixturePrepareStarted).map_err(journal_error)?;
                    for volume in ["fixture", "auth", "share"] {
                        run_wslc(&wslc, &["volume", "create", &format!("{prefix}-{volume}")], Stdio::null(), None, 30)?;
                    }
                    once(
                        &wslc,
                        &format!("{prefix}-{suffix}-prepare"),
                        helper,
                        "none",
                        &[&fixture, &auth_init, &share_init],
                        &["prepare", &device.hostname],
                    )?;
                    journal.append(Event::FixturePrepared).map_err(journal_error)?;
                }
                Step::StartAuthInit => {
                    let owner = prepare_owner_mail(owner_mail.as_ref()).map_err(PilotError::OwnerMail)?;
                    let (email, name) = admin_identity(owner.as_ref());
                    journal.append(Event::AuthInitStarted).map_err(journal_error)?;
                    let output = once(
                        &wslc,
                        &format!("{prefix}-{suffix}-auth-init"),
                        auth,
                        "none",
                        &[&auth_mount],
                        &["fresh-init", "--data-dir", "/state/data", "--admin-email", email, "--admin-name", name],
                    )?;
                    journal.append(Event::AuthInstallationId(auth_identity(&output)?)).map_err(journal_error)?;
                }
                Step::ResumeAuthInit => {
                    let owner = prepare_owner_mail(owner_mail.as_ref()).map_err(PilotError::OwnerMail)?;
                    let (email, name) = admin_identity(owner.as_ref());
                    let output = once(
                        &wslc,
                        &format!("{prefix}-{suffix}-auth-resume"),
                        auth,
                        "none",
                        &[&auth_mount],
                        &["resume-init", "--data-dir", "/state/data", "--admin-email", email, "--admin-name", name],
                    )?;
                    journal.append(Event::AuthInstallationId(auth_identity(&output)?)).map_err(journal_error)?;
                }
                Step::IssueWebCredential => {
                    let identity = journal.auth_installation_id().ok_or(PilotError::SavedState)?.to_owned();
                    journal.append(Event::WebCredentialStarted).map_err(journal_error)?;
                    issue_credential(
                        &wslc,
                        &format!("{prefix}-{suffix}-web-credential"),
                        auth,
                        &[&auth_mount, &fixture],
                        "linchpin:app:session",
                        &identity,
                        "/fixture/web.credential",
                    )?;
                    journal.append(Event::WebCredentialPersisted).map_err(journal_error)?;
                }
                Step::SignInstallationId => {
                    let id = product_id(&wslc, &format!("{prefix}-{suffix}-sign-installation"), helper)?;
                    journal.append(Event::SignInstallationId(id)).map_err(journal_error)?;
                }
                Step::ShareInstallationId => {
                    let id = product_id(&wslc, &format!("{prefix}-{suffix}-share-installation"), helper)?;
                    journal.append(Event::ShareInstallationId(id)).map_err(journal_error)?;
                }
                Step::IssueSignCredential => {
                    let product = journal.sign_installation_id().ok_or(PilotError::SavedState)?.to_owned();
                    journal.append(Event::SignCredentialStarted).map_err(journal_error)?;
                    issue_credential(
                        &wslc,
                        &format!("{prefix}-{suffix}-sign-credential"),
                        auth,
                        &[&auth_mount, &fixture],
                        "linchpin:sign:management",
                        &product,
                        "/fixture/sign.credential",
                    )?;
                    journal.append(Event::SignCredentialPersisted).map_err(journal_error)?;
                }
                Step::IssueShareCredential => {
                    let product = journal.share_installation_id().ok_or(PilotError::SavedState)?.to_owned();
                    journal.append(Event::ShareCredentialStarted).map_err(journal_error)?;
                    issue_credential(
                        &wslc,
                        &format!("{prefix}-{suffix}-share-credential"),
                        auth,
                        &[&auth_mount, &fixture],
                        "linchpin:share:management",
                        &product,
                        "/fixture/share.credential",
                    )?;
                    journal.append(Event::ShareCredentialPersisted).map_err(journal_error)?;
                }
                Step::WriteWebConfiguration => {
                    let identity = journal.auth_installation_id().ok_or(PilotError::SavedState)?.to_owned();
                    let sign = journal.sign_installation_id().ok_or(PilotError::SavedState)?.to_owned();
                    let share = journal.share_installation_id().ok_or(PilotError::SavedState)?.to_owned();
                    journal.append(Event::WebConfigurationStarted).map_err(journal_error)?;
                    once(
                        &wslc,
                        &format!("{prefix}-{suffix}-web-config"),
                        helper,
                        "none",
                        &[&fixture],
                        &["web", &identity, &device.hostname, deployment, licence_origin, &sign, &share],
                    )?;
                    journal.append(Event::WebConfigurationPersisted).map_err(journal_error)?;
                }
                Step::CreateAuthContainer => {
                    let id = create_service(&wslc, &format!("{prefix}-auth"), auth, &network, mounts[0], args[0])?;
                    journal.append(Event::AuthServiceContainerId(id)).map_err(journal_error)?;
                }
                Step::CreateWebContainer => {
                    let id = create_service(&wslc, &format!("{prefix}-app"), web, &network, mounts[1], args[1])?;
                    journal.append(Event::WebServiceContainerId(id)).map_err(journal_error)?;
                }
                Step::CreateShareContainer => {
                    let id = create_service(&wslc, &format!("{prefix}-share"), share, &network, mounts[2], args[2])?;
                    journal.append(Event::ShareServiceContainerId(id)).map_err(journal_error)?;
                }
                Step::ImportLicence => {
                    import_licence(&wslc, helper, &fixture, deployment, licence_origin, credential)?;
                    journal.append(Event::LicenceImported).map_err(journal_error)?;
                    licence_validated = true;
                }
            }
        }
        ids = staff_journal::service_ids(journal.events());
    }
    let ids = ids.ok_or(PilotError::SavedState)?;

    // The licence is validated on every start before services begin, including
    // when the journal is already complete (`Step::Done`) or legacy and the
    // preparation loop did not run. The helper is non-overwriting on a match and
    // refuses a mismatch, so re-running it is safe.
    if !licence_validated {
        import_licence(&wslc, helper, &fixture, deployment, licence_origin, credential)?;
    }

    progress("Starting Auth, Web and Share…");
    for (i, (id, image)) in ids.iter().zip([auth, web, share]).enumerate() {
        // A container that does not exactly match what this run recorded cannot
        // be adopted; never remove or overwrite it.
        let running =
            inspect(&wslc, id, &format!("{prefix}-{}", ROLES[i]), image, &network, mounts[i], args[i], true).map_err(|_| PilotError::SavedState)?;
        if !running {
            run_wslc(&wslc, &["start", id], Stdio::null(), None, 30)?;
        }
    }
    progress("Checking the private staff stack…");
    let scratch = tempfile::Builder::new().prefix("linchpin-health-").tempdir().map_err(|_| PullError)?;
    let health_name = scratch.path().file_name().and_then(|name| name.to_str()).ok_or(PullError)?;
    once(&wslc, health_name, helper, &network, &[&fixture_read], &["check", &device.hostname])?;
    serve(&wslc, device)?;
    let origin = format!("https://{}", device.hostname);
    for (path, expected) in READINESS_PROBES {
        let (url, client) = crate::enrolment::https::trusted_https(&origin, path).map_err(|_| PullError)?;
        if client.get(url).call().map_err(|_| PullError)?.status().as_u16() != expected {
            return Err(PullError.into());
        }
    }
    Ok(RunningPilot { onboarding_url: onboarding_url(&device.hostname), helper: helper.to_owned(), auth_mount: auth_init })
}

impl RunningPilot {
    /// Read the dummy mailbox without forwarding child output to setup logs.
    pub fn synthetic_code(&self) -> Result<Zeroizing<String>, PullError> {
        let wslc = wslc_path()?;
        let scratch = tempfile::Builder::new().prefix("linchpin-code-").tempdir().map_err(|_| PullError)?;
        let name = scratch.path().file_name().and_then(|name| name.to_str()).ok_or(PullError)?;
        let id = create(&wslc, name, &self.helper, "none", &[&self.auth_mount], &["code"], false, false)?;
        use std::{
            os::windows::process::CommandExt,
            process::Command,
            time::{Duration, Instant},
        };
        let mut child = Command::new(&wslc)
            .args(["start", "--attach", &id])
            .env_remove(mail_init::OWNER_MAIL_ENV)
            .creation_flags(0x0800_0000)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| PullError)?;
        let stdout = child.stdout.take().ok_or(PullError)?;
        let reader = std::thread::Builder::new().spawn(move || {
            let mut bytes = Zeroizing::new(Vec::new());
            stdout.take(32).read_to_end(&mut bytes).map(|_| bytes).map_err(|_| PullError)
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        let success = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status.success(),
                Ok(None) if reader.is_ok() && Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break false;
                }
            }
        };
        run_wslc(&wslc, &["remove", &id], Stdio::null(), None, 30)?;
        if !success {
            return Err(PullError);
        }
        let bytes = reader.map_err(|_| PullError)?.join().map_err(|_| PullError)??;
        let code = std::str::from_utf8(&bytes).map_err(|_| PullError)?.trim();
        if code.len() != 8 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(PullError);
        }
        Ok(Zeroizing::new(code.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handoff_lands_on_settings_directory_not_onboarding() {
        let url = onboarding_url("firm.example.ts.net");
        assert_eq!(url, "https://firm.example.ts.net/login?next=/app/admin");
        assert!(!url.contains("onboarding"));
    }

    #[test]
    fn readiness_probes_cover_login_and_admin_directory() {
        assert_eq!(READINESS_PROBES, [("/login", 200), ("/app/admin", 401)]);
    }
}
