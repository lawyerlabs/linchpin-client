//! Firm release envelopes, defined by ADR 0015 and the licensing authority.
//! The authority signs the manifest JSON value verbatim, not a normalized copy.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::Deserialize;
use serde_json::value::RawValue;
use sha2::{Digest as _, Sha256};
use std::{fs::File, io::Read as _, path::Path};

#[cfg(test)]
pub(crate) mod tests;

const DOMAIN_V1: &[u8] = b"linchpin-release-v1\0";
const DOMAIN_V2: &[u8] = b"linchpin-release-v2\0";
pub(crate) const MAX_ENVELOPE_BYTES: usize = 16 * 1024;
const MAX_REVISION: u64 = (1 << 53) - 1;
const ROLES_V1: [&str; 4] = ["staff-web", "auth", "share", "signing"];
pub(crate) const ROLES_V2: [&str; 6] = ["linchpin-web", "auth", "share", "init", "backup", "tailscale"];
type Key = (&'static str, [u8; 32]);
// Public only. Changing trust roots requires an application update.
const KEYS: &[Key] = &[(
    "release-20261215-ab7028ec",
    [
        62, 6, 173, 202, 240, 75, 161, 116, 130, 109, 106, 65, 196, 183, 229, 127, 109, 137, 238, 137, 173, 213, 204, 170, 71, 173, 41, 83, 142, 181,
        71, 58,
    ],
)];

#[cfg(feature = "windows-pilot")]
const PILOT_KEYS: &[Key] = &[(
    "windows-pilot-5a362ce126c2",
    [
        109, 144, 44, 40, 143, 186, 146, 178, 19, 140, 148, 221, 143, 71, 138, 216, 178, 71, 250, 235, 9, 80, 133, 29, 158, 137, 236, 170, 77, 29,
        129, 142,
    ],
)];

#[derive(Debug, PartialEq, Eq)]
pub enum VerifyError {
    TooLarge,
    Envelope,
    UnknownKey,
    Signature,
    Manifest,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope<'a> {
    key_id: String,
    #[serde(borrow)]
    manifest: &'a RawValue,
    signature: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    schema: u64,
    product: String,
    pub release_id: String,
    pub revision: u64,
    pub release_type: ReleaseType,
    pub state: ReleaseState,
    pub images: Vec<Image>,
}

#[derive(Debug, Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum ReleaseType {
    Security,
    Feature,
}

#[derive(Debug, Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum ReleaseState {
    Published,
    Withdrawn,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Image {
    pub role: String,
    pub reference: String,
}

#[derive(Debug)]
pub struct VerifiedRelease {
    manifest: Manifest,
    manifest_hash: [u8; 32],
}

impl VerifiedRelease {
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// Whether this verified release describes a published v2 stack; not authorization to apply it.
    pub fn is_published_v2(&self) -> bool {
        self.manifest.schema == 2 && self.manifest.state == ReleaseState::Published
    }

    pub(crate) fn manifest_hash(&self) -> [u8; 32] {
        self.manifest_hash
    }
}

pub fn verify_envelope(raw: &[u8]) -> Result<VerifiedRelease, VerifyError> {
    verify_with_keys(raw, KEYS)
}

/// Verify an envelope with the release trust compiled into this build: the
/// dedicated synthetic pilot root under `windows-pilot`, otherwise the normal
/// firm-stack root. The two modes are mutually exclusive at compile time, so a
/// release trusted by the other mode is refused as an unknown signer.
#[cfg(feature = "windows-pilot")]
pub fn verify_configured(raw: &[u8]) -> Result<VerifiedRelease, VerifyError> {
    verify_windows_pilot(raw)
}

/// Verify an envelope with the release trust compiled into this build: the
/// dedicated synthetic pilot root under `windows-pilot`, otherwise the normal
/// firm-stack root.
#[cfg(not(feature = "windows-pilot"))]
pub fn verify_configured(raw: &[u8]) -> Result<VerifiedRelease, VerifyError> {
    verify_envelope(raw)
}

/// Verify only the dedicated synthetic Windows pilot release.
#[cfg(feature = "windows-pilot")]
pub fn verify_windows_pilot(raw: &[u8]) -> Result<VerifiedRelease, VerifyError> {
    verify_windows_pilot_with(raw, PILOT_KEYS)
}

#[cfg(feature = "windows-pilot")]
fn verify_windows_pilot_with(raw: &[u8], keys: &[Key]) -> Result<VerifiedRelease, VerifyError> {
    let release = verify_with_keys_at(raw, keys, "ghcr.io/lawyerlabs/linchpin-pilot/")?;
    if release.manifest.release_id != "synthetic-windows-pilot-d30e51910" || !release.is_published_v2() {
        return Err(VerifyError::Manifest);
    }
    Ok(release)
}

/// Read only the explicitly selected, bounded envelope file; no feed is contacted.
pub fn read_candidate(path: &Path) -> std::io::Result<Result<VerifiedRelease, VerifyError>> {
    read_with(path, verify_envelope)
}

/// Read a candidate for the explicitly selected synthetic pilot launcher.
#[cfg(feature = "windows-pilot")]
pub fn read_windows_pilot(path: &Path) -> std::io::Result<Result<VerifiedRelease, VerifyError>> {
    read_with(path, verify_windows_pilot)
}

fn read_with(path: &Path, verify: fn(&[u8]) -> Result<VerifiedRelease, VerifyError>) -> std::io::Result<Result<VerifiedRelease, VerifyError>> {
    if !path.metadata()?.is_file() {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    let mut raw = Vec::new();
    File::open(path)?.take((MAX_ENVELOPE_BYTES + 1) as u64).read_to_end(&mut raw)?;
    Ok(verify(&raw))
}

fn verify_with_keys(raw: &[u8], keys: &[Key]) -> Result<VerifiedRelease, VerifyError> {
    verify_with_keys_at(raw, keys, "ghcr.io/lawyerlabs/linchpin/")
}

fn verify_with_keys_at(raw: &[u8], keys: &[Key], repository: &str) -> Result<VerifiedRelease, VerifyError> {
    if raw.len() > MAX_ENVELOPE_BYTES {
        return Err(VerifyError::TooLarge);
    }
    let envelope: Envelope<'_> = serde_json::from_slice(raw).map_err(|_| VerifyError::Envelope)?;
    let (_, key) = keys.iter().find(|(id, _)| *id == envelope.key_id).ok_or(VerifyError::UnknownKey)?;
    let key = VerifyingKey::from_bytes(key).map_err(|_| VerifyError::Signature)?;
    let signature = STANDARD.decode(envelope.signature).map_err(|_| VerifyError::Signature)?;
    let signature = Signature::from_slice(&signature).map_err(|_| VerifyError::Signature)?;
    let manifest = envelope.manifest.get().as_bytes();
    // Decode only to select the context; no fields are trusted until verification succeeds.
    let decoded: Manifest = serde_json::from_slice(manifest).map_err(|_| VerifyError::Manifest)?;
    let domain = match decoded.schema {
        1 => DOMAIN_V1,
        2 => DOMAIN_V2,
        _ => return Err(VerifyError::Manifest),
    };
    let mut message = Vec::with_capacity(domain.len() + manifest.len());
    message.extend_from_slice(domain);
    message.extend_from_slice(manifest);
    key.verify_strict(&message, &signature).map_err(|_| VerifyError::Signature)?;
    let manifest_hash = Sha256::digest(manifest).into();
    let manifest = decoded;
    if !manifest.valid(repository) {
        return Err(VerifyError::Manifest);
    }
    Ok(VerifiedRelease { manifest, manifest_hash })
}

impl Manifest {
    fn valid(&self, repository: &str) -> bool {
        let roles: &[&str] = match self.schema {
            1 => &ROLES_V1,
            2 => &ROLES_V2,
            _ => return false,
        };
        self.product == "linchpin"
            && valid_id(&self.release_id)
            && (1..=MAX_REVISION).contains(&self.revision)
            && self.images.len() == roles.len()
            && self.images.iter().zip(roles).all(|(image, role)| image.valid_for(role, repository))
    }
}

impl Image {
    fn valid_for(&self, role: &str, repository: &str) -> bool {
        self.role == role
            && self
                .reference
                .strip_prefix(repository)
                .and_then(|reference| reference.strip_prefix(role))
                .and_then(|reference| reference.strip_prefix("@sha256:"))
                .is_some_and(|digest| digest.len() == 64 && digest.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')))
    }
}

fn valid_id(id: &str) -> bool {
    let mut bytes = id.bytes();
    id.len() <= 64
        && bytes.next().is_some_and(|byte| byte.is_ascii_alphanumeric())
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || b"._+-".contains(&byte))
}
