//! Synthetic Windows staff stack. No production enrolment or recipient ingress.
use std::{fs::OpenOptions, io::Read, path::Path, process::Stdio};

use serde_json::Value;
use zeroize::Zeroizing;

use super::{
    PullError,
    tailscale_device::{CLI, SOCKET, StaffDevice, capture, full_id, persist, wslc_path},
    wslc::{PreparedImages, run_wslc},
};

pub const ADMIN_EMAIL: &str = "admin@example.invalid";
const ROLES: [&str; 3] = ["auth", "linchpin-web", "share"];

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

fn create(wslc: &Path, name: &str, image: &str, network: &str, mounts: &[&str], args: &[&str], retain: bool) -> Result<String, PullError> {
    let mut command = vec!["create", "--pull", "never", "--name", name, "--network", network];
    if retain {
        command.extend(["--restart", "always"]);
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

fn once(wslc: &Path, name: &str, image: &str, network: &str, mounts: &[&str], args: &[&str]) -> Result<Vec<u8>, PullError> {
    let id = create(wslc, name, image, network, mounts, args, false)?;
    let output = capture(wslc, &["start", "--attach", &id]);
    let cleanup = run_wslc(wslc, &["remove", "--force", &id], Stdio::null(), None, 30);
    cleanup?;
    output
}

fn serve(wslc: &Path, device: &StaffDevice) -> Result<(), PullError> {
    let base = ["exec", &device.container_id, CLI, SOCKET, "serve"];
    let status_args = [&base[..], &["status", "--json"]].concat();
    let read = || {
        let bytes = capture(wslc, &status_args)?;
        serde_json::from_slice::<Value>(&bytes).map_err(|_| PullError)
    };
    let host = format!("{}:443", device.hostname);
    let route = |value: &Value, path: &str, target: &str| value["Web"][&host]["Handlers"][path]["Proxy"] == target;
    let current = read()?;
    if (!current.is_null() && !current.is_object())
        || current.get("AllowFunnel").is_some_and(|funnel| !funnel.as_object().is_some_and(|rules| rules.is_empty()))
        || current.get("Web").is_some_and(|web| !web.as_object().is_some_and(|sites| sites.keys().all(|key| key == &host)))
        || current["Web"][&host]["Handlers"].as_object().is_some_and(|handlers| {
            handlers.keys().any(|path| !matches!(path.as_str(), "/" | "/app/"))
                || handlers.contains_key("/") && !route(&current, "/", "http://127.0.0.1:8083")
                || handlers.contains_key("/app/") && !route(&current, "/app/", "http://127.0.0.1:7000/app/")
        })
    {
        return Err(PullError);
    }
    for (path, target) in [("/app/", "http://127.0.0.1:7000/app/"), ("/", "http://127.0.0.1:8083")] {
        if !route(&current, path, target) {
            let args = [&base[..], &["--bg", "--https=443", "--set-path", path, target]].concat();
            run_wslc(wslc, &args, Stdio::null(), None, 30)?;
        }
    }
    let configured = read()?;
    if configured.get("AllowFunnel").is_some_and(|funnel| !funnel.as_object().is_some_and(|rules| rules.is_empty()))
        || !route(&configured, "/", "http://127.0.0.1:8083")
        || !route(&configured, "/app/", "http://127.0.0.1:7000/app/")
    {
        return Err(PullError);
    }
    Ok(())
}

pub fn start(images: &PreparedImages, device: &StaffDevice, mut progress: impl FnMut(&'static str)) -> Result<RunningPilot, PullError> {
    let wslc = wslc_path()?;
    let helper = images.image_id("init").ok_or(PullError)?;
    let auth = images.image_id("auth").ok_or(PullError)?;
    let web = images.image_id("linchpin-web").ok_or(PullError)?;
    let share = images.image_id("share").ok_or(PullError)?;
    let prefix = format!("linchpin-{}", device.token);
    let fixture = format!("type=volume,source={prefix}-fixture,target=/fixture");
    let fixture_read = format!("{fixture},readonly");
    let auth_mount = format!("type=volume,source={prefix}-auth,target=/state");
    let auth_init = format!("type=volume,source={prefix}-auth,target=/auth");
    let share_mount = format!("type=volume,source={prefix}-share,target=/state");
    let share_init = format!("type=volume,source={prefix}-share,target=/share");
    let network = format!("container:{}", device.container_id);
    let stem = device.root.join("staff-stack");
    let mut journal = OpenOptions::new().read(true).append(true).create(true).open(stem).map_err(|_| PullError)?;
    journal.try_lock().map_err(|_| PullError)?;
    let mut saved = String::new();
    (&journal).take(1025).read_to_string(&mut saved).map_err(|_| PullError)?;
    let binding = format!("{}\n{}\n{helper}\n{auth}\n{web}\n{share}\n", device.container_id, device.hostname);
    let args: [&[&str]; 3] = [
        &["serve", "--config", "/fixture/auth.json", "--admission"],
        &["--config", "/fixture/web.json"],
        &[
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
            "https://recipient.example.invalid",
            "--viewer-dir",
            "/opt/linchpin/share-viewer",
        ],
    ];
    let mounts: [&[&str]; 3] = [&[&auth_mount, &fixture_read], &[&fixture_read], &[&share_mount]];
    let ids = if saved.is_empty() {
        persist(&mut journal, &binding)?;
        progress("Initializing synthetic firm state…");
        for suffix in ["fixture", "auth", "share"] {
            run_wslc(&wslc, &["volume", "create", &format!("{prefix}-{suffix}")], Stdio::null(), None, 30)?;
        }
        once(&wslc, &format!("{prefix}-prepare"), helper, "none", &[&fixture, &auth_init, &share_init], &["prepare", &device.hostname])?;
        let identity = once(
            &wslc,
            &format!("{prefix}-auth-init"),
            auth,
            "none",
            &[&auth_mount],
            &["fresh-init", "--data-dir", "/state/data", "--admin-email", ADMIN_EMAIL, "--admin-name", "Synthetic Admin"],
        )?;
        let identity = std::str::from_utf8(&identity).map_err(|_| PullError)?.trim().strip_prefix("auth installation id: ").ok_or(PullError)?;
        if !identity
            .strip_prefix("lpa_")
            .is_some_and(|id| !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
        {
            return Err(PullError);
        }
        once(
            &wslc,
            &format!("{prefix}-auth-credential"),
            auth,
            "none",
            &[&auth_mount, &fixture],
            &[
                "admission",
                "credential",
                "--data-dir",
                "/state/data",
                "--audience",
                "linchpin:web:session",
                "--product-installation-id",
                identity,
                "--out",
                "/fixture/web.credential",
            ],
        )?;
        once(&wslc, &format!("{prefix}-web-config"), helper, "none", &[&fixture], &["web", identity, &device.hostname])?;
        let mut ids = Vec::new();
        for (i, image) in [auth, web, share].into_iter().enumerate() {
            ids.push(create(&wslc, &format!("{prefix}-{}", ROLES[i]), image, &network, mounts[i], args[i], true)?);
        }
        persist(&mut journal, &format!("{}\n", ids.join("\n")))?;
        ids
    } else {
        let ids =
            saved.strip_prefix(&binding).filter(|suffix| suffix.ends_with('\n')).ok_or(PullError)?.lines().map(str::to_owned).collect::<Vec<_>>();
        if ids.len() != ROLES.len() || ids.iter().any(|id| !full_id(id)) {
            return Err(PullError);
        }
        ids
    };
    progress("Starting Auth, Web and Share…");
    for (i, (id, image)) in ids.iter().zip([auth, web, share]).enumerate() {
        if !inspect(&wslc, id, &format!("{prefix}-{}", ROLES[i]), image, &network, mounts[i], args[i], true)? {
            run_wslc(&wslc, &["start", id], Stdio::null(), None, 30)?;
        }
    }
    progress("Checking the private staff stack…");
    let scratch = tempfile::Builder::new().prefix("linchpin-health-").tempdir().map_err(|_| PullError)?;
    let health_name = scratch.path().file_name().and_then(|name| name.to_str()).ok_or(PullError)?;
    once(&wslc, health_name, helper, &network, &[&fixture_read], &["check", &device.hostname])?;
    serve(&wslc, device)?;
    let origin = format!("https://{}", device.hostname);
    for (path, expected) in [("/login", 200), ("/app/admin/onboarding", 401)] {
        let (url, client) = crate::enrolment::https::trusted_https(&origin, path).map_err(|_| PullError)?;
        if client.get(url).call().map_err(|_| PullError)?.status().as_u16() != expected {
            return Err(PullError);
        }
    }
    Ok(RunningPilot {
        onboarding_url: format!("https://{}/login?next=/app/admin/onboarding", device.hostname),
        helper: helper.to_owned(),
        auth_mount: auth_init,
    })
}

impl RunningPilot {
    /// Read the dummy mailbox without forwarding child output to setup logs.
    pub fn synthetic_code(&self) -> Result<Zeroizing<String>, PullError> {
        let wslc = wslc_path()?;
        let scratch = tempfile::Builder::new().prefix("linchpin-code-").tempdir().map_err(|_| PullError)?;
        let name = scratch.path().file_name().and_then(|name| name.to_str()).ok_or(PullError)?;
        let id = create(&wslc, name, &self.helper, "none", &[&self.auth_mount], &["code"], false)?;
        use std::{
            os::windows::process::CommandExt,
            process::Command,
            time::{Duration, Instant},
        };
        let mut child = Command::new(&wslc)
            .args(["start", "--attach", &id])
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
