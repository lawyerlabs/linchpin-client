//! Read-only prerequisite assessment. Unknown is not a pass.
//!
//! `probe` reads Windows metadata and the installed WSL container CLI version.
//! It does not start a WSL session, authenticate Tailscale, or establish that
//! storage and credentials are protected. Unverified properties remain unknown.

/// A status is evidence about one prerequisite, not an instruction to change it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Confirmed,
    Missing,
    Unsupported,
    Unknown,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Check {
    pub status: Status,
    /// Non-executing guidance, suitable for translation by the caller.
    pub guidance: &'static str,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Assessment {
    pub windows: Check,
    pub wsl2: Check,
    pub wslc: Check,
    pub tailscale: Check,
    pub storage: Check,
    pub permissions: Check,
    /// Free bytes on LOCALAPPDATA's volume, not a sufficiency determination.
    pub local_free_bytes: Option<u64>,
    /// Win32_LogicalDisk drive type for LOCALAPPDATA, not necessarily the chosen data location.
    pub local_data_drive_type: Option<u32>,
}

impl Assessment {
    /// Unsupported takes precedence over missing; unknown prevents a pass.
    pub fn overall(&self) -> Status {
        let checks = [&self.windows, &self.wsl2, &self.wslc, &self.tailscale, &self.storage, &self.permissions];
        for status in [Status::Unsupported, Status::Missing, Status::Unknown] {
            if checks.iter().any(|check| check.status == status) {
                return status;
            }
        }
        Status::Confirmed
    }
}

#[derive(Default)]
struct Observations {
    build: Option<u32>,
    edition: Option<String>,
    wsl_feature: Option<bool>,
    vm_feature: Option<bool>,
    wslc_version: Option<(u32, u32, u32)>,
    local_drive_type: Option<u32>,
    free_bytes: Option<u64>,
}

fn check(status: Status, guidance: &'static str) -> Check {
    Check { status, guidance }
}

fn classify(obs: Observations) -> Assessment {
    let windows = match (obs.build, obs.edition.as_deref()) {
        // Cap the known build range rather than treating future Windows releases as Windows 11.
        (Some(build), _) if build < 22000 => check(Status::Unsupported, "Use Windows 11 Pro or Enterprise."),
        (Some(22000..=26300), Some("Professional" | "Enterprise")) => check(Status::Confirmed, "Windows edition and build are supported."),
        (Some(22000..=26300), Some(_)) => check(Status::Unsupported, "Use Windows 11 Pro or Enterprise."),
        _ => check(Status::Unknown, "Check the Windows edition and version manually."),
    };
    let wslc = match obs.wslc_version {
        Some(version) if version >= (2, 9, 3) => check(Status::Confirmed, "WSL container CLI version is available."),
        Some(_) => check(Status::Missing, "Update WSL to version 2.9.3 or later."),
        None => check(Status::Unknown, "Check the WSL container CLI installation."),
    };
    let wsl2 = if obs.wsl_feature == Some(false) || obs.vm_feature == Some(false) {
        check(Status::Missing, "Ask an administrator to enable WSL and Virtual Machine Platform.")
    } else {
        check(Status::Unknown, "Verify that WSL can start a container.")
    };
    let tailscale = check(Status::Unknown, "Connect the Linchpin device to the firm's Tailnet during setup.");
    let storage = match obs.local_drive_type {
        Some(4) => check(Status::Unknown, "LOCALAPPDATA is on a network drive; choose and verify a local data location."),
        _ => check(Status::Unknown, "Check the intended local data location and required free space; no space requirement has been established."),
    };
    Assessment {
        windows,
        wsl2,
        wslc,
        tailscale,
        storage,
        permissions: check(Status::Unknown, "Verify write permissions for the intended data location; no test file was created."),
        local_free_bytes: obs.free_bytes,
        local_data_drive_type: obs.local_drive_type,
    }
}

// A duplicate key is ambiguous and invalid, including if one copy is malformed.
#[cfg(any(windows, test))]
fn field<'a>(input: &'a str, key: &str) -> Option<&'a str> {
    let mut values = input.lines().filter_map(|line| {
        let (name, value) = line.trim_end_matches('\r').split_once('=')?;
        (name == key).then_some(value)
    });
    let first = values.next()?;
    if values.next().is_some() { None } else { Some(first) }
}

#[cfg(any(windows, test))]
fn parse_observations(input: &str) -> Observations {
    let feature = |key| match field(input, key) {
        Some("enabled") => Some(true),
        Some("disabled") => Some(false),
        _ => None,
    };
    Observations {
        build: field(input, "build").and_then(|v| v.parse().ok()),
        edition: field(input, "edition")
            .filter(|v| !v.is_empty() && v.len() <= 80 && v.bytes().all(|b| b.is_ascii_alphanumeric()))
            .map(str::to_owned),
        wsl_feature: feature("wsl"),
        vm_feature: feature("vm"),
        wslc_version: field(input, "wslc").and_then(|version| {
            let mut parts = version.split('.');
            let result = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
            if let Some(patch) = parts.next() {
                patch.parse::<u32>().ok()?;
            }
            if parts.next().is_some() {
                return None;
            }
            Some(result)
        }),
        local_drive_type: field(input, "drive").and_then(|v| v.parse().ok()),
        free_bytes: field(input, "free").and_then(|v| v.parse().ok()),
    }
}

/// Perform a read-only assessment. Run off the UI thread: Windows queries can
/// take up to 20 seconds. Failure or timeout is represented as unknown.
pub fn probe() -> Assessment {
    #[cfg(windows)]
    {
        classify(run_windows_probe().as_deref().map(parse_observations).unwrap_or_default())
    }
    #[cfg(not(windows))]
    {
        let mut result = classify(Observations::default());
        result.windows = check(Status::Unsupported, "Use Windows 11 Pro or Enterprise.");
        result
    }
}

// System PowerShell runs fixed WSL status commands and reads Windows metadata.
// WSL commands use fixed arguments and do not interpolate observed output.
#[cfg(windows)]
const WINDOWS_SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
try {
  $os = Get-ItemProperty -LiteralPath 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion'
  'build=' + $os.CurrentBuildNumber
  'edition=' + $os.EditionID
} catch {}
try {
  $s = (Get-WindowsOptionalFeature -Online -FeatureName Microsoft-Windows-Subsystem-Linux).State
  if ($s -eq 'Enabled') { 'wsl=enabled' } elseif ($s -eq 'Disabled') { 'wsl=disabled' }
} catch {}
try {
  $s = (Get-WindowsOptionalFeature -Online -FeatureName VirtualMachinePlatform).State
  if ($s -eq 'Enabled') { 'vm=enabled' } elseif ($s -eq 'Disabled') { 'vm=disabled' }
} catch {}
try {
  $exe = Join-Path ([Environment]::GetFolderPath([Environment+SpecialFolder]::ProgramFiles)) 'WSL\wslc.exe'
  if (Test-Path -LiteralPath $exe -PathType Leaf) {
    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.FileName = $exe
    $info.Arguments = 'version'
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $false
    $proc = [Diagnostics.Process]::new()
    $proc.StartInfo = $info
    if ($proc.Start()) {
      $buffer = [char[]]::new(256)
      $read = $proc.StandardOutput.ReadBlockAsync($buffer, 0, $buffer.Length)
      if (-not $read.Wait(5000) -or $read.Result -eq $buffer.Length -or -not $proc.WaitForExit(1000)) {
        if (-not $proc.HasExited) { $proc.Kill(); $proc.WaitForExit() }
      } elseif ($proc.ExitCode -eq 0) {
        $version = [string]::new($buffer, 0, $read.Result).Trim()
        if ($version -match '^wslc\s+(\d+\.\d+\.\d+(?:\.\d+)?)$') { 'wslc=' + $Matches[1] }
      }
      $proc.Dispose()
    }
  }
} catch {}
try {
  $p = $env:LOCALAPPDATA
  if ($p -match '^\\\\') { 'drive=4' }
  elseif ($p -match '^[a-zA-Z]:\\') {
    $drive = $p.Substring(0, 2)
    $disk = @(Get-CimInstance -ClassName Win32_LogicalDisk | Where-Object { $_.DeviceID -eq $drive })
    if ($disk.Count -eq 1) { 'drive=' + $disk[0].DriveType; 'free=' + $disk[0].FreeSpace }
  }
} catch {}
"#;

#[cfg(windows)]
fn run_windows_probe() -> Option<String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    let executable = powershell_executable()?;
    let modules = executable.parent()?.join("Modules");
    let mut child = Command::new(executable)
        .env("PSModulePath", modules)
        .env_remove(crate::prepare::mail_init::OWNER_MAIL_ENV)
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", WINDOWS_SCRIPT])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let (tx, rx) = mpsc::sync_channel(1);
    let reader = child.stdout.take().and_then(|stdout| {
        std::thread::Builder::new()
            .name("firm-setup-powershell-output".into())
            .spawn(move || {
                let mut output = Vec::new();
                let result = stdout.take(65537).read_to_end(&mut output);
                let _ = tx.send((result, output));
            })
            .ok()
    });
    if reader.is_none() {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    }
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let (read, output) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())).ok()?;
                if !status.success() || read.is_err() || output.len() > 65536 {
                    return None;
                }
                return String::from_utf8(output).ok();
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

#[cfg(windows)]
fn powershell_executable() -> Option<std::path::PathBuf> {
    // Ask Windows, not the caller's PATH, SystemRoot, or current directory.
    let system = std::path::PathBuf::from(winsafe::GetSystemDirectory().ok()?);
    system.is_absolute().then(|| system.join("WindowsPowerShell").join("v1.0").join("powershell.exe"))
}

#[cfg(test)]
#[path = "host/tests.rs"]
mod tests;
