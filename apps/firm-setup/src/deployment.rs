//! Local, unverified stack proposal. This module cannot apply a deployment.
//! Only authenticated, published metadata can construct a proposal outside this module.

use crate::release::VerifiedRelease;

#[cfg(test)]
#[path = "deployment/tests.rs"]
mod tests;

#[derive(Clone)]
struct ImageInput<'a> {
    pub role: &'a str,
    pub reference: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    NotPublished,
    Images,
    Paths,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Health {
    /// This checks the existing app endpoint only, not the rest of the stack.
    LoopbackHttp { port: u16, path: &'static str, timeout_seconds: u8, deadline_seconds: u8 },
    /// No qualified probe is available; this is not a successful health check.
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Network {
    StaffSidecar,
    StaffNamespace,
    RecipientSidecar,
    None,
}

#[derive(Debug)]
pub struct Service {
    name: &'static str,
    role: &'static str,
    image: String,
    network: Network,
    health: Health,
}

impl Service {
    pub fn name(&self) -> &'static str {
        self.name
    }
    pub fn role(&self) -> &'static str {
        self.role
    }
    pub fn image(&self) -> &str {
        &self.image
    }
    pub fn network(&self) -> Network {
        self.network
    }
    pub fn health(&self) -> Health {
        self.health
    }
}

#[derive(Debug)]
pub struct Mount {
    service: &'static str,
    host: String,
    container: &'static str,
    read_only: bool,
}

impl Mount {
    pub fn service(&self) -> &'static str {
        self.service
    }
    pub fn host(&self) -> &str {
        &self.host
    }
    pub fn container(&self) -> &'static str {
        self.container
    }
    pub fn read_only(&self) -> bool {
        self.read_only
    }
}

/// An inert typed proposal, not Compose, an authorization, or a readiness result.
#[derive(Debug)]
pub struct Artifact {
    services: Vec<Service>,
    mounts: Vec<Mount>,
}

impl Artifact {
    pub fn services(&self) -> &[Service] {
        &self.services
    }
    pub fn mounts(&self) -> &[Mount] {
        &self.mounts
    }
    pub fn is_ready_to_apply(&self) -> bool {
        false
    }
}

/// Bind the inert proposal to a verified, published manifest. A v1 or
/// withdrawn manifest is never eligible, even if its image set were compatible.
pub fn propose_verified(release: &VerifiedRelease, data: &str, backup: &str) -> Result<Artifact, Error> {
    let manifest = release.manifest();
    if !release.is_published() {
        return Err(Error::NotPublished);
    }
    let images: Vec<_> = manifest.images.iter().map(|image| ImageInput { role: &image.role, reference: image.reference.clone() }).collect();
    propose(&images, release.image_roles(), data, backup)
}

/// Construct an inert proposal from an exact ordered role set and local Windows roots.
/// This performs no signature verification or filesystem access.
fn propose(images: &[ImageInput<'_>], roles: &[&'static str], data: &str, backup: &str) -> Result<Artifact, Error> {
    if images.len() != roles.len()
        || !images.iter().zip(roles).all(|(image, role)| {
            image.role == *role
                && image
                    .reference
                    .strip_prefix(&format!("ghcr.io/lawyerlabs/linchpin/{role}@sha256:"))
                    .is_some_and(|digest| digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
        })
    {
        return Err(Error::Images);
    }
    if !valid_root(data) || !valid_root(backup) || overlaps(data, backup) {
        return Err(Error::Paths);
    }
    let mut specs = vec![
        ("app", 0, Network::StaffNamespace, Health::LoopbackHttp { port: 7000, path: "/health", timeout_seconds: 2, deadline_seconds: 30 }),
        ("auth", 1, Network::StaffNamespace, Health::Unavailable),
        ("share", 2, Network::StaffNamespace, Health::Unavailable),
        ("tailscale-staff", 5, Network::StaffSidecar, Health::Unavailable),
        ("tailscale-recipient", 5, Network::RecipientSidecar, Health::Unavailable),
        ("init", 3, Network::None, Health::Unavailable),
        ("backup", 4, Network::None, Health::Unavailable),
    ];
    // Schema 4 only. Each of these services gets its own data folder and no container engine access.
    let added: Vec<_> = [("plugins", "/var/lib/linchpin/plugins"), ("draft", "/var/lib/linchpin/draft")]
        .into_iter()
        .filter_map(|(name, folder)| Some((name, roles.iter().position(|role| *role == name)?, folder)))
        .collect();
    specs.extend(added.iter().map(|&(name, index, _)| (name, index, Network::StaffNamespace, Health::Unavailable)));
    let services = specs
        .into_iter()
        .map(|(name, index, network, health)| Service { name, role: roles[index], image: images[index].reference.clone(), network, health })
        .collect();
    let mut mount_specs = vec![
        ("auth", "auth", "/var/lib/linchpin/auth", false),
        ("share", "share", "/var/lib/linchpin/share", false),
        ("app", "app", "/var/lib/linchpin/app", false),
        ("tailscale-staff", "tailscale-staff", "/var/lib/tailscale", false),
        ("tailscale-recipient", "tailscale-recipient", "/var/lib/tailscale", false),
        ("init", "", "/var/lib/linchpin", false),
        ("backup", "", "/source", true),
    ];
    mount_specs.extend(added.iter().map(|&(name, _, folder)| (name, name, folder, false)));
    let mounts = mount_specs
        .into_iter()
        .map(|(service, suffix, container, read_only)| Mount {
            service,
            host: if suffix.is_empty() { data.to_owned() } else { format!("{data}\\{suffix}") },
            container,
            read_only,
        })
        .chain(std::iter::once(Mount { service: "backup", host: backup.to_owned(), container: "/backup", read_only: false }))
        .collect();
    Ok(Artifact { services, mounts })
}

// Restrict to a conservative, absolute local Windows directory syntax. Actual filesystem
// identity, junctions, symlinks and Docker Desktop sharing require later host checks.
fn valid_root(path: &str) -> bool {
    let bytes = path.as_bytes();
    if bytes.len() < 4 || !bytes[0].is_ascii_alphabetic() || &bytes[1..3] != b":\\" || !path.is_ascii() || path.len() > 240 {
        return false;
    }
    path[3..].split('\\').all(|part| {
        if part.is_empty() || part.ends_with(['.', ' ']) || !part.bytes().all(|b| b.is_ascii_alphanumeric() || b" _-.".contains(&b)) {
            return false;
        }
        let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
        !matches!(
            stem.as_str(),
            "CON"
                | "PRN"
                | "AUX"
                | "NUL"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        )
    })
}

fn overlaps(a: &str, b: &str) -> bool {
    let a = a.to_ascii_lowercase();
    let b = b.to_ascii_lowercase();
    a == b || a.strip_prefix(&b).is_some_and(|s| s.starts_with('\\')) || b.strip_prefix(&a).is_some_and(|s| s.starts_with('\\'))
}
