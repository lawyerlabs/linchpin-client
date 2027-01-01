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

const DOMAIN_V2: &[u8] = b"linchpin-release-v2\0";
const DOMAIN_V3: &[u8] = b"linchpin-release-v3\0";
const DOMAIN_V4: &[u8] = b"linchpin-release-v4\0";
const DOMAIN_V5: &[u8] = b"linchpin-release-v5\0";
pub(crate) const MAX_ENVELOPE_BYTES: usize = 16 * 1024;
const MAX_REVISION: u64 = (1 << 53) - 1;
// The normal firm-stack build accepts schemas 3, 4 and 5; retired schemas are rejected
// before release validation.
const MIN_SCHEMA: u64 = 3;
const CHANNEL: &str = "stable";
const REPOSITORY: &str = "ghcr.io/lawyerlabs/linchpin/";
/// The repository of the images that this build's trust mode may pull.
#[cfg(not(feature = "synthetic-release"))]
pub(crate) const PULL_REPOSITORY: &str = REPOSITORY;
#[cfg(feature = "synthetic-release")]
pub(crate) const PULL_REPOSITORY: &str = "127.0.0.1:5055/linchpin-synthetic/";
// The synthetic Windows pilot is a documented exception: its schema-2 fixture is
// still accepted under the pilot key/domain until the T05 pilot root replaces it.
#[cfg(feature = "windows-pilot")]
const ACCEPTED_SCHEMA: u64 = 2;
#[cfg(not(feature = "windows-pilot"))]
const ACCEPTED_SCHEMA: u64 = MIN_SCHEMA;
#[cfg(feature = "windows-pilot")]
const PILOT_REPOSITORY: &str = "ghcr.io/lawyerlabs/linchpin-pilot/";
pub(crate) const IMAGE_ROLES: [&str; 6] = ["app", "auth", "share", "init", "backup", "tailscale"];
pub(crate) const IMAGE_ROLES_V4: [&str; 9] = ["app", "auth", "share", "init", "backup", "tailscale", "plugins", "draft", "canlii"];
/// Schema 5 drops the bundled `draft` image: Draft is an optional package, not a
/// firm-stack image. `plugins` and `canlii` stay. This is a subset of schema 4's
/// roles, so schema-4 `.env` image lines remain recognised on update.
pub(crate) const IMAGE_ROLES_V5: [&str; 8] = ["app", "auth", "share", "init", "backup", "tailscale", "plugins", "canlii"];

fn image_roles_for_schema(schema: u64) -> Option<&'static [&'static str]> {
    match schema {
        2 | 3 => Some(&IMAGE_ROLES),
        4 => Some(&IMAGE_ROLES_V4),
        5 => Some(&IMAGE_ROLES_V5),
        _ => None,
    }
}
const PAYLOAD_ROLES_V3: [&str; 3] = ["setup", "docs-msi", "credential-store-provisioner"];
type Key = (&'static str, [u8; 32]);
// Public only. Changing trust roots requires an application update.
// Rotation: a release signed by the recovery key may ship a build that trusts a new release key.
const KEYS: &[Key] = &[
    (
        "release-20261218-b164cfbb",
        [
            43, 20, 142, 119, 172, 151, 131, 237, 20, 166, 147, 82, 159, 210, 51, 10, 24, 49, 34, 141, 191, 74, 93, 218, 71, 93, 200, 19, 207, 14,
            222, 197,
        ],
    ),
    (
        "recovery-20261218-82a1f218",
        [
            151, 59, 239, 151, 19, 29, 44, 205, 74, 62, 155, 233, 164, 62, 129, 59, 170, 50, 224, 147, 241, 200, 74, 241, 229, 14, 170, 135, 84, 10,
            9, 66,
        ],
    ),
];

#[cfg(feature = "windows-pilot")]
const PILOT_KEYS: &[Key] = &[(
    "windows-pilot-5a362ce126c2",
    [
        109, 144, 44, 40, 143, 186, 146, 178, 19, 140, 148, 221, 143, 71, 138, 216, 178, 71, 250, 235, 9, 80, 133, 29, 158, 137, 236, 170, 77, 29,
        129, 142,
    ],
)];

// The public test seed (32 bytes of 42) makes this key, so it protects nothing.
#[cfg(feature = "synthetic-release")]
const SYNTHETIC_KEYS: &[Key] = &[(
    "synthetic-b600306c",
    [
        25, 127, 107, 35, 225, 108, 133, 50, 198, 171, 200, 56, 250, 205, 94, 167, 137, 190, 12, 118, 178, 146, 3, 52, 3, 155, 250, 139, 61, 54, 141,
        97,
    ],
)];

#[derive(Debug, PartialEq, Eq)]
pub enum VerifyError {
    TooLarge,
    Envelope,
    UnknownKey,
    Signature,
    Manifest,
    /// The release is valid but signed for a different channel than this build accepts.
    Channel,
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
    /// Signed channel; schemas 3, 4 and 5, absent from schema 2.
    #[serde(default)]
    pub channel: Option<String>,
    pub images: Vec<Image>,
    /// A guarded bundle must use the guarded Compose topology. Older verifiers reject the field.
    #[serde(default)]
    pub recovery_guard: bool,
    /// Signed Windows update payloads; schema 3 only.
    #[serde(default)]
    pub payloads: Vec<Payload>,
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

/// A signed update payload beyond the fixed container images: the repository-free
/// file name and its lowercase-hex SHA-256 digest.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Payload {
    pub role: String,
    pub sha256: String,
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

    /// Whether this verified release is published under a schema this build's
    /// configured trust mode accepts; not authorization to apply it. Images and
    /// payloads were already validated against that schema at verification.
    pub fn is_published(&self) -> bool {
        self.manifest.state == ReleaseState::Published && self.manifest.schema >= ACCEPTED_SCHEMA
    }

    /// The exact ordered image roles of this release's schema.
    pub(crate) fn image_roles(&self) -> &'static [&'static str] {
        // Verification refuses a schema without a role list. An empty list matches no release.
        image_roles_for_schema(self.manifest.schema).unwrap_or_default()
    }

    /// Whether the Windows setup can start every service of this release. It cannot start the plugin
    /// service yet, so it must refuse schemas 4 and 5 before it changes anything.
    pub fn windows_can_start(&self) -> bool {
        self.image_roles() == IMAGE_ROLES
    }

    pub(crate) fn manifest_hash(&self) -> [u8; 32] {
        self.manifest_hash
    }
}

/// Verify the normal firm-stack release: schema 3, 4 or 5 on the configured channel. Older schemas and other channels fail closed.
pub fn verify_envelope(raw: &[u8]) -> Result<VerifiedRelease, VerifyError> {
    require_configured(verify_with_keys(raw, KEYS)?, CHANNEL)
}

/// Enforce the minimum accepted schema and the build's expected channel on an
/// already signature-verified release.
fn require_configured(release: VerifiedRelease, channel: &str) -> Result<VerifiedRelease, VerifyError> {
    if release.manifest.schema < MIN_SCHEMA {
        return Err(VerifyError::Manifest);
    }
    if release.manifest.channel.as_deref() != Some(channel) {
        return Err(VerifyError::Channel);
    }
    Ok(release)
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
#[cfg(feature = "synthetic-release")]
pub fn verify_configured(raw: &[u8]) -> Result<VerifiedRelease, VerifyError> {
    require_configured(verify_with_keys_at(raw, SYNTHETIC_KEYS, PULL_REPOSITORY)?, CHANNEL)
}

/// Verify an envelope with the release trust compiled into this build: the
/// dedicated synthetic pilot root under `windows-pilot`, otherwise the normal
/// firm-stack root.
#[cfg(not(any(feature = "windows-pilot", feature = "synthetic-release")))]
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
    let release = verify_with_keys_at(raw, keys, PILOT_REPOSITORY)?;
    // Pilot exception is schema-2 only; schema 3 must go through the channel-checked path.
    if release.manifest.schema != 2 || release.manifest.release_id != "synthetic-windows-pilot-d30e51910" || !release.is_published() {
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
    verify_with_keys_at(raw, keys, REPOSITORY)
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
        2 => DOMAIN_V2,
        3 => DOMAIN_V3,
        4 => DOMAIN_V4,
        5 => DOMAIN_V5,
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
        let Some(roles) = image_roles_for_schema(self.schema) else { return false };
        self.product == "linchpin"
            && valid_id(&self.release_id)
            && (1..=MAX_REVISION).contains(&self.revision)
            && (!self.recovery_guard || self.schema == 5)
            && self.images.len() == roles.len()
            && self.images.iter().zip(roles).all(|(image, role)| image.valid_for(role, repository))
            && self.attachments_valid()
    }

    /// Schemas 3, 4 and 5 carry a signed channel. Only schema 3 carries payloads, as an exact,
    /// ordered allowlist: Linchpin has no Windows program (ADR 0015). Schema 2 has neither.
    /// Schema 5 is schema 4 without the bundled `draft` image; its strictness is unchanged.
    fn attachments_valid(&self) -> bool {
        match self.schema {
            3 => {
                self.channel.as_deref().is_some_and(valid_id)
                    && self.payloads.len() == PAYLOAD_ROLES_V3.len()
                    && self.payloads.iter().zip(PAYLOAD_ROLES_V3).all(|(payload, role)| payload.valid_for(role))
            }
            4 | 5 => self.channel.as_deref().is_some_and(valid_id) && self.payloads.is_empty(),
            _ => self.channel.is_none() && self.payloads.is_empty(),
        }
    }
}

impl Payload {
    fn valid_for(&self, role: &str) -> bool {
        self.role == role && self.sha256.len() == 64 && self.sha256.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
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
