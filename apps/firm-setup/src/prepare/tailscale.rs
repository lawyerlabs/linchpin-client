//! Discover the latest stable Tailscale release from its official package index.
//! This does not pull an image, connect to a Tailnet, or authorize a release.

use std::io::Read;

use serde::Deserialize;

use crate::enrolment::https::trusted_https;

const MAX_INDEX_BYTES: usize = 512 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    major: u32,
    minor: u32,
    patch: u32,
}

impl Version {
    /// A fixed registry and canonical numeric tag prevent redirecting image pulls.
    pub fn image_reference(self) -> String {
        format!("docker.io/tailscale/tailscale:v{}.{}.{}", self.major, self.minor, self.patch)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct DiscoveryError;

fn parse_version(value: &str) -> Option<Version> {
    let mut parts = value.split('.');
    let parse = |part: &str| {
        if part.is_empty() || part.len() > 1 && part.starts_with('0') || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        part.parse::<u32>().ok()
    };
    let version = Version { major: parse(parts.next()?)?, minor: parse(parts.next()?)?, patch: parse(parts.next()?)? };
    if parts.next().is_some() || version.major == 0 || !version.minor.is_multiple_of(2) { None } else { Some(version) }
}

#[derive(Deserialize)]
struct StableIndex {
    #[serde(rename = "TarballsVersion")]
    version: String,
    #[serde(rename = "Tarballs")]
    tarballs: StableTarballs,
}

#[derive(Deserialize)]
struct StableTarballs {
    amd64: String,
}

fn latest_from_index(index: &[u8]) -> Result<Version, DiscoveryError> {
    if index.len() > MAX_INDEX_BYTES {
        return Err(DiscoveryError);
    }
    let index: StableIndex = serde_json::from_slice(index).map_err(|_| DiscoveryError)?;
    let version = parse_version(&index.version).ok_or(DiscoveryError)?;
    if index.tarballs.amd64 != format!("tailscale_{}_amd64.tgz", index.version) {
        return Err(DiscoveryError);
    }
    Ok(version)
}

/// Fetch Tailscale's stable package index using bundled trust roots.
/// A failed or ambiguous lookup blocks this stage.
pub fn latest_stable() -> Result<Version, DiscoveryError> {
    let (endpoint, agent) = trusted_https("https://pkgs.tailscale.com", "/stable/?mode=json").map_err(|_| DiscoveryError)?;
    let mut response = agent.get(endpoint).header("User-Agent", "Linchpin-Setup").call().map_err(|_| DiscoveryError)?;
    if response.status().as_u16() != 200 {
        return Err(DiscoveryError);
    }
    let mut index = Vec::new();
    response.body_mut().as_reader().take(MAX_INDEX_BYTES as u64 + 1).read_to_end(&mut index).map_err(|_| DiscoveryError)?;
    latest_from_index(&index)
}

/// Version and immutable Linux image reference from the official image registry.
/// This metadata has not yet been compared with the image present in WSLC.
pub struct ResolvedRelease {
    pub version: Version,
    pub image_reference: String,
}

#[derive(Deserialize)]
struct TagMetadata {
    images: Vec<TagImage>,
}

#[derive(Deserialize)]
struct TagImage {
    os: String,
    architecture: String,
    digest: String,
}

fn resolve_tag(version: Version, bytes: &[u8]) -> Result<ResolvedRelease, DiscoveryError> {
    if bytes.len() > MAX_INDEX_BYTES {
        return Err(DiscoveryError);
    }
    let metadata: TagMetadata = serde_json::from_slice(bytes).map_err(|_| DiscoveryError)?;
    let mut matches = metadata.images.iter().filter(|image| image.os == "linux" && image.architecture == "amd64");
    let selected = matches.next().ok_or(DiscoveryError)?;
    if matches.next().is_some()
        || !selected
            .digest
            .strip_prefix("sha256:")
            .is_some_and(|value| value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)))
    {
        return Err(DiscoveryError);
    }
    Ok(ResolvedRelease { version, image_reference: format!("docker.io/tailscale/tailscale@{}", selected.digest) })
}

/// Resolve the latest stable version to the exact Linux/amd64 image digest.
/// WSLC must still prove the content it executes matches this reference.
pub fn resolve_latest_stable() -> Result<ResolvedRelease, DiscoveryError> {
    let version = latest_stable()?;
    let tag = format!("v{}.{}.{}", version.major, version.minor, version.patch);
    let path = format!("/v2/repositories/tailscale/tailscale/tags/{tag}");
    let (endpoint, agent) = trusted_https("https://hub.docker.com", &path).map_err(|_| DiscoveryError)?;
    let mut response = agent.get(endpoint).header("User-Agent", "Linchpin-Setup").call().map_err(|_| DiscoveryError)?;
    if response.status().as_u16() != 200 {
        return Err(DiscoveryError);
    }
    let mut bytes = Vec::new();
    response.body_mut().as_reader().take(MAX_INDEX_BYTES as u64 + 1).read_to_end(&mut bytes).map_err(|_| DiscoveryError)?;
    resolve_tag(version, &bytes)
}

/// Pull the latest resolved Tailscale image into WSLC's cache.
/// A successful pull is preparation only; it does not verify execution or sign in.
#[cfg(windows)]
pub fn pull_latest_stable() -> Result<ResolvedRelease, DiscoveryError> {
    use std::{
        os::windows::process::CommandExt,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    let release = resolve_latest_stable()?;
    let folder =
        winsafe::SHGetKnownFolderPath(&winsafe::co::KNOWNFOLDERID::ProgramFiles, winsafe::co::KF::DEFAULT, None).map_err(|_| DiscoveryError)?;
    let executable = std::path::Path::new(&folder).join("WSL").join("wslc.exe");
    if !executable.is_absolute() {
        return Err(DiscoveryError);
    }
    let mut child = Command::new(executable)
        .args(["pull", &release.image_reference])
        .env_remove(super::mail_init::OWNER_MAIL_ENV)
        .creation_flags(0x0800_0000)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| DiscoveryError)?;
    let deadline = Instant::now() + Duration::from_secs(300);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(release),
            Ok(Some(_)) => return Err(DiscoveryError),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(100)),
            _ => {
                let _ = child.kill();
                let _ = child.try_wait();
                return Err(DiscoveryError);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_one_valid_linux_amd64_digest() {
        let version = Version { major: 1, minor: 106, patch: 6 };
        let digest = format!("sha256:{}", "a".repeat(64));
        let metadata = serde_json::json!({"images":[{"os":"linux","architecture":"amd64","digest":digest}]}).to_string();
        let resolved = resolve_tag(version, metadata.as_bytes()).unwrap();
        assert!(resolved.image_reference.ends_with(&digest));
        let ambiguous = serde_json::json!({"images":[
            {"os":"linux","architecture":"amd64","digest":digest},
            {"os":"linux","architecture":"amd64","digest":digest}
        ]})
        .to_string();
        assert!(resolve_tag(version, ambiguous.as_bytes()).is_err());
        assert!(resolve_tag(version, br#"{"images":[{"os":"linux","architecture":"amd64","digest":"sha256:bad"}]}"#).is_err());
    }

    #[test]
    fn selects_highest_stable_canonical_amd64_release() {
        let index = br#"{"TarballsVersion":"1.106.6","Tarballs":{"amd64":"tailscale_1.106.6_amd64.tgz"}}"#;
        assert_eq!(latest_from_index(index).unwrap().image_reference(), "docker.io/tailscale/tailscale:v1.106.6");
        assert_eq!(latest_from_index(br#"{"TarballsVersion":"1.03.4","Tarballs":{"amd64":"tailscale_1.03.4_amd64.tgz"}}"#), Err(DiscoveryError));
        assert_eq!(latest_from_index(br#"{"TarballsVersion":"1.106.6","Tarballs":{"amd64":"tailscale_1.106.5_amd64.tgz"}}"#), Err(DiscoveryError));
        assert_eq!(latest_from_index(&vec![0; MAX_INDEX_BYTES + 1]), Err(DiscoveryError));
    }
}
