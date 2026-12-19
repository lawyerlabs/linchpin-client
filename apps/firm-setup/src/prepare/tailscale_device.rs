//! Own the private staff and recipient Tailscale devices for the Windows pilot.
use std::{
    fs::{self, File, OpenOptions},
    io::{BufReader, Read, Seek, SeekFrom, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

use serde::Deserialize;

use super::{
    PilotError, PullError,
    tailscale_auth::{ApprovalLink, SavedIdentity, authenticated_hostname, parse_approval_line, read_output_line, unhealthy},
    wslc::{PreparedImages, run_wslc},
};

pub(super) const CLI: &str = "/opt/linchpin/bin/tailscale";
pub(super) const SOCKET: &str = "--socket=/var/lib/tailscale/tailscaled.sock";
const STATE: &str = "/var/lib/tailscale";
const LABEL: &str = "com.linchpin.windows-pilot";

pub struct StaffDevice {
    pub container_id: String,
    pub hostname: String,
    pub(super) token: String,
    pub(super) root: PathBuf,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Container {
    id: String,
    image: String,
    config: ContainerConfig,
    host_config: HostConfig,
    mounts: Vec<Mount>,
    state: State,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ContainerConfig {
    labels: std::collections::BTreeMap<String, String>,
    entrypoint: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct HostConfig {
    publish_all_ports: bool,
    port_bindings: Option<std::collections::BTreeMap<String, serde_json::Value>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Mount {
    #[serde(rename = "Type")]
    kind: String,
    name: String,
    destination: String,
    #[serde(rename = "RW")]
    writable: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct State {
    running: bool,
}

pub(super) fn wslc_path() -> Result<PathBuf, PullError> {
    let path = winsafe::SHGetKnownFolderPath(&winsafe::co::KNOWNFOLDERID::ProgramFiles, winsafe::co::KF::DEFAULT, None).map_err(|_| PullError)?;
    let path = Path::new(&path).join("WSL").join("wslc.exe");
    path.is_absolute().then_some(path).ok_or(PullError)
}

pub(super) fn capture(wslc: &Path, args: &[&str]) -> Result<Vec<u8>, PullError> {
    let mut file = tempfile::tempfile().map_err(|_| PullError)?;
    run_wslc(wslc, args, file.try_clone().map_err(|_| PullError)?.into(), Some(&file), 30)?;
    file.seek(SeekFrom::Start(0)).map_err(|_| PullError)?;
    let mut bytes = Vec::new();
    file.take(1024 * 1024 + 1).read_to_end(&mut bytes).map_err(|_| PullError)?;
    if bytes.len() > 1024 * 1024 {
        return Err(PullError);
    }
    Ok(bytes)
}

pub(super) fn full_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn inspect(wslc: &Path, id: &str, image: &str, token: &str, volume: &str) -> Result<Container, PullError> {
    let bytes = capture(wslc, &["container", "inspect", id])?;
    let records: Vec<Container> = serde_json::from_slice(&bytes).map_err(|_| PullError)?;
    let [record]: [Container; 1] = records.try_into().map_err(|_| PullError)?;
    let [mount] = record.mounts.as_slice() else { return Err(PullError) };
    if record.id != id
        || record.image != image
        || record.config.labels.get(LABEL).map(String::as_str) != Some(token)
        || record.config.entrypoint
            != ["/opt/linchpin/bin/tailscaled", "--tun=userspace-networking", "--state=/var/lib/tailscale/tailscaled.state", SOCKET]
        || record.host_config.publish_all_ports
        || record.host_config.port_bindings.as_ref().is_some_and(|bindings| !bindings.is_empty())
        || mount.kind != "volume"
        || mount.name != volume
        || mount.destination != STATE
        || !mount.writable
    {
        return Err(PullError);
    }
    Ok(record)
}

pub(super) fn persist(file: &mut File, value: &str) -> Result<(), PullError> {
    file.write_all(value.as_bytes()).and_then(|()| file.sync_all()).map_err(|_| PullError)
}

/// Connects the private staff device for the Windows pilot.
pub fn connect(images: &PreparedImages, approval: impl FnMut(ApprovalLink)) -> Result<StaffDevice, PilotError> {
    connect_device(images, approval, "staff-device", "staff")
}

/// Connects the firm recipient device on its own dedicated node (operator
/// decision #4). Only the persisted state file and container name differ from
/// [`connect`]; the flow itself is shared.
pub fn connect_recipient(images: &PreparedImages, approval: impl FnMut(ApprovalLink)) -> Result<StaffDevice, PilotError> {
    connect_device(images, approval, "recipient-device", "recipient")
}

/// Creates a device once, or resumes the exact saved container and identity.
/// A saved hostname pins reconnection to the same tailnet and node: a device
/// that reappears elsewhere fails closed as untrusted saved state. An
/// interrupted creation with no recorded container ID requires operator
/// recovery.
fn connect_device(
    images: &PreparedImages,
    mut approval: impl FnMut(ApprovalLink),
    state_file: &str,
    container_suffix: &str,
) -> Result<StaffDevice, PilotError> {
    let image = images.image_id("tailscale").ok_or(PullError)?;
    let wslc = wslc_path()?;
    let local = winsafe::SHGetKnownFolderPath(&winsafe::co::KNOWNFOLDERID::LocalAppData, winsafe::co::KF::DEFAULT, None).map_err(|_| PullError)?;
    let local = Path::new(&local);
    if !local.is_absolute() {
        return Err(PullError.into());
    }
    let root = local.join("LinchpinWindowsPilot");
    fs::create_dir_all(&root).map_err(|_| PullError)?;
    let mut intent = OpenOptions::new().read(true).append(true).create(true).open(root.join(state_file)).map_err(|_| PullError)?;
    intent.try_lock().map_err(|_| PullError)?;
    let mut raw = Vec::new();
    (&intent).take(1025).read_to_end(&mut raw).map_err(|_| PullError)?;
    let saved = String::from_utf8(raw).map_err(|_| PilotError::SavedState)?;
    let resuming = !saved.is_empty();
    let (token, id, saved_identity) = if saved.is_empty() {
        let random = tempfile::Builder::new().prefix("pilot-").rand_bytes(24).tempdir_in(&root).map_err(|_| PullError)?;
        let token = random.path().file_name().and_then(|name| name.to_str()).ok_or(PullError)?.to_owned();
        if !valid_token(&token) {
            return Err(PullError.into());
        }
        persist(&mut intent, &format!("{token}\n{image}\n"))?;
        let volume = format!("linchpin-{token}-tailscale");
        let label = format!("{LABEL}={token}");
        let mount = format!("type=volume,source={volume},target={STATE}");
        run_wslc(&wslc, &["volume", "create", "--label", &label, &volume], Stdio::null(), None, 30)?;
        let bytes = capture(
            &wslc,
            &[
                "create",
                "--pull",
                "never",
                "--name",
                &format!("linchpin-{token}-{container_suffix}"),
                "--restart",
                "always",
                "--label",
                &label,
                "--mount",
                &mount,
                image,
            ],
        )?;
        let id = std::str::from_utf8(&bytes).map_err(|_| PullError)?.trim().to_owned();
        if !full_id(&id) {
            return Err(PullError.into());
        }
        inspect(&wslc, &id, image, &token, &volume)?;
        persist(&mut intent, &format!("{id}\n"))?;
        (token, id, None)
    } else {
        let mut lines = saved.lines();
        let (token, saved_image, id, saved_hostname, extra) = (lines.next(), lines.next(), lines.next(), lines.next(), lines.next());
        let (Some(token), Some(saved_image), Some(id), None) = (token, saved_image, id, extra) else {
            return Err(PilotError::SavedState);
        };
        if saved.len() > 1024 || !saved.ends_with('\n') || !valid_token(token) || saved_image != image || !full_id(id) {
            return Err(PilotError::SavedState);
        }
        // A saved hostname pins reconnection to the enrolled tailnet and node.
        let identity = match saved_hostname {
            Some(hostname) => Some(SavedIdentity::parse(hostname).ok_or(PilotError::SavedState)?),
            None => None,
        };
        (token.to_owned(), id.to_owned(), identity)
    };
    let volume = format!("linchpin-{token}-tailscale");
    let running = match inspect(&wslc, &id, image, &token, &volume) {
        Ok(record) => record.state.running,
        Err(_) if resuming => return Err(PilotError::SavedState),
        Err(error) => return Err(error.into()),
    };
    if !running {
        run_wslc(&wslc, &["start", &id], Stdio::null(), None, 30)?;
    }
    let status = ["exec", &id, CLI, SOCKET, "status", "--json"];
    let mut status_bytes = None;
    for _ in 0..10 {
        if let Ok(bytes) = capture(&wslc, &status) {
            status_bytes = Some(bytes);
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    // A reachable but unauthenticated node (for example `NeedsLogin`) still needs approval.
    let status_bytes = match status_bytes {
        Some(bytes) if authenticated_hostname(&bytes).is_some() => bytes,
        _ => {
            request_approval(&wslc, &id, &mut approval)?;
            capture(&wslc, &status)?
        }
    };
    // A valid identity that still reports a health problem (for example a pending
    // TLS certificate) is not yet acceptable and usually clears during initial
    // provisioning, so keep polling within the same bound before failing closed.
    let status_bytes = if authenticated_hostname(&status_bytes).is_some() && unhealthy(&status_bytes) {
        let mut healthy = None;
        for _ in 0..10 {
            std::thread::sleep(Duration::from_millis(500));
            if let Ok(bytes) = capture(&wslc, &status)
                && authenticated_hostname(&bytes).is_some()
                && !unhealthy(&bytes)
            {
                healthy = Some(bytes);
                break;
            }
        }
        healthy.ok_or(PilotError::DeviceHealth)?
    } else {
        status_bytes
    };
    let hostname = match &saved_identity {
        // Reconnecting to another tailnet or hostname must not adopt it silently.
        Some(identity) if !identity.accepts(&status_bytes) => return Err(PilotError::SavedState),
        Some(identity) => identity.hostname().to_owned(),
        None => {
            let hostname = authenticated_hostname(&status_bytes).ok_or(PullError)?;
            persist(&mut intent, &format!("{hostname}\n"))?;
            hostname
        }
    };
    Ok(StaffDevice { container_id: id, hostname, token, root })
}

fn valid_token(token: &str) -> bool {
    token.strip_prefix("pilot-").is_some_and(|suffix| suffix.len() == 24 && suffix.bytes().all(|byte| byte.is_ascii_alphanumeric()))
}

fn request_approval(wslc: &Path, id: &str, approval: &mut impl FnMut(ApprovalLink)) -> Result<(), PullError> {
    let mut child = Command::new(wslc)
        .args(["exec", id, CLI, SOCKET, "up"])
        .env_remove(super::mail_init::OWNER_MAIL_ENV)
        .creation_flags(0x0800_0000)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| PullError)?;
    let result = (|| {
        let (tx, rx) = mpsc::sync_channel(8);
        for pipe in [Box::new(child.stdout.take().ok_or(PullError)?) as Box<dyn Read + Send>, Box::new(child.stderr.take().ok_or(PullError)?)] {
            let tx = tx.clone();
            std::thread::Builder::new()
                .spawn(move || {
                    let mut reader = BufReader::new(pipe);
                    let mut bytes = Vec::new();
                    while read_output_line(&mut reader, &mut bytes).unwrap_or(false) {
                        if let Ok(line) = std::str::from_utf8(&bytes)
                            && let Some(link) = parse_approval_line(line.strip_suffix('\n').unwrap_or(line))
                        {
                            let _ = tx.try_send(link);
                        }
                    }
                })
                .map_err(|_| PullError)?;
        }
        drop(tx);
        let deadline = Instant::now() + Duration::from_secs(300);
        loop {
            while let Ok(link) = rx.try_recv() {
                approval(link);
            }
            match child.try_wait() {
                Ok(Some(status)) if status.success() => return Ok(()),
                Ok(Some(_)) | Err(_) => return Err(PullError),
                Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(100)),
                Ok(None) => return Err(PullError),
            }
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}
