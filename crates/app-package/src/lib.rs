//! The signed package of a Linchpin app. The contract is
//! `linchpin/contracts/firm-apps/app-package-v1.md`.
//!
//! A package names what to run, and never where or with which rights. The installer decides that.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Deserializer};
use serde_json::value::RawValue;
use sha2::{Digest as _, Sha256};

pub mod download;
pub mod request;

const DOMAIN: &[u8] = b"linchpin-app-package-v1\0";
pub const MAX_ENVELOPE_BYTES: usize = 64 * 1024;
const MAX_MANIFEST_BYTES: usize = 32 * 1024;
/// The largest image archive.
pub const MAX_ARCHIVE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_REVISION: u64 = (1 << 53) - 1;
/// What this Linchpin release gives to an app. A change that an installed app cannot work with
/// needs a new number. See the contract.
pub const HOST_CONTRACT: u64 = 1;

/// A key ID and an Ed25519 public key.
pub type Key = (&'static str, [u8; 32]);

/// The keys that this build trusts. The rules are in `docs/operations/release-signing-keys.md`.
#[cfg(not(feature = "synthetic"))]
pub const KEYS: &[Key] = &[(
    "app-package-20261230-facffbd6",
    [
        122, 232, 30, 158, 87, 149, 218, 108, 13, 176, 179, 112, 189, 197, 234, 175, 167, 209, 1, 80, 156, 134, 172, 123, 135, 50, 86, 37, 219, 48,
        84, 23,
    ],
)];
// The public test seed (32 bytes of 42) makes this key, so it protects nothing.
#[cfg(feature = "synthetic")]
pub const KEYS: &[Key] = &[(
    "synthetic-b600306c",
    [
        25, 127, 107, 35, 225, 108, 133, 50, 198, 171, 200, 56, 250, 205, 94, 167, 137, 190, 12, 118, 178, 146, 3, 52, 3, 155, 250, 139, 61, 54, 141,
        97,
    ],
)];

/// The packages that this Linchpin release knows. The list is closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PackageId {
    /// The shared contacts and matters. It starts before Finance and Time.
    Register,
    Finance,
    Time,
    Assistant,
    Draft,
}

impl PackageId {
    pub const ALL: [Self; 5] = [Self::Register, Self::Finance, Self::Time, Self::Assistant, Self::Draft];

    /// The ID in the signed file.
    pub fn id(self) -> &'static str {
        match self {
            Self::Register => "linchpin.register",
            Self::Finance => "linchpin.finance",
            Self::Time => "linchpin.time",
            Self::Draft => "linchpin.draft",
            Self::Assistant => "linchpin.assistant",
        }
    }

    /// The name of its folder and its containers.
    pub fn name(self) -> &'static str {
        match self {
            Self::Register => "register",
            Self::Finance => "finance",
            Self::Time => "time",
            Self::Draft => "draft",
            Self::Assistant => "assistant",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|known| known.id() == id)
    }

    /// The module of the licence that the package needs. A package without one comes with an app that needs it.
    pub fn module(self) -> Option<&'static str> {
        match self {
            Self::Register => None,
            Self::Draft => Some("draft"),
            Self::Assistant => Some("chat"),
            Self::Finance => Some("finance"),
            Self::Time => Some("time"),
        }
    }

    /// The services that the package can call. The package names the ones that it uses.
    pub fn connections(self) -> &'static [Connection] {
        match self {
            Self::Register | Self::Assistant => &[],
            Self::Draft => &[Connection::Auth, Connection::Plugins],
            Self::Finance | Self::Time => &[Connection::Auth, Connection::Plugins, Connection::Register],
        }
    }

    fn dependencies(self) -> &'static [(Self, u64)] {
        match self {
            Self::Register | Self::Assistant => &[],
            Self::Draft => &[],
            Self::Finance => &[(Self::Register, 1)],
            // Earlier Register packages cannot distinguish absent apps from unreachable ones.
            Self::Time => &[(Self::Register, 2)],
        }
    }

    /// The port where its service listens, on the loopback address of its own network.
    pub fn port(self) -> u16 {
        match self {
            Self::Draft => 8785,
            Self::Finance => 8786,
            Self::Register => 8787,
            Self::Assistant => 8788,
            Self::Time => 8790,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Connection {
    Auth,
    Plugins,
    Register,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    TooLarge,
    /// The file is not an envelope.
    Envelope,
    UnknownKey,
    Signature,
    /// The signature is good, but a value does not obey the contract.
    Package,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope<'a> {
    key_id: String,
    #[serde(borrow)]
    package: &'a RawValue,
    signature: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    schema: u64,
    id: String,
    version: String,
    revision: u64,
    state: State,
    host_contract: u64,
    #[serde(deserialize_with = "present")]
    module: Option<String>,
    #[serde(deserialize_with = "present")]
    app: Option<App>,
    requires: Vec<Requirement>,
    connections: Vec<Connection>,
    service: Service,
}

/// Without this, serde reads an absent member as `null`.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(deserializer: D) -> Result<Option<T>, D::Error> {
    Option::deserialize(deserializer)
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Active,
    Withdrawn,
}

/// The signed app manifest that the administrator approves. The plugin service checks its signature
/// with a different key.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct App {
    pub manifest: String,
    pub signature: String,
}

/// Another package that must be installed, and its lowest revision.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Requirement {
    id: String,
    revision: u64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Service {
    /// The digest of the linux/amd64 image manifest: `sha256:` and 64 characters.
    pub image: String,
    pub archive: Archive,
    /// The program and its arguments.
    pub command: Vec<String>,
    /// Folders that the installer makes in `/instance/state`.
    pub folders: Vec<String>,
    pub memory_mb: u32,
}

/// The file that `docker save` made of the image.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Archive {
    pub sha256: String,
    pub bytes: u64,
}

/// A package with a good signature that obeys the contract. That is not an approval, and it does not
/// say that this Linchpin release can run it.
#[derive(Clone, Debug)]
pub struct Package {
    pub id: PackageId,
    pub version: String,
    pub revision: u64,
    pub state: State,
    pub host_contract: u64,
    pub app: Option<App>,
    pub requires: Vec<(PackageId, u64)>,
    pub connections: Vec<Connection>,
    pub service: Service,
}

impl Package {
    /// The name that a person approves, for example `linchpin.finance 1.0.0`.
    pub fn title(&self) -> String {
        format!("{} {}", self.id.id(), self.version)
    }

    /// Active, and made for the host contract of this Linchpin release.
    pub fn can_install(&self) -> bool {
        self.state == State::Active && self.host_contract == HOST_CONTRACT
    }
}

/// Verify a package with the keys of this build.
pub fn verify(raw: &[u8]) -> Result<Package, Error> {
    verify_with(raw, KEYS)
}

/// Read a package that this computer verified when it accepted it, from a folder that nobody else can
/// change. A key that Linchpin removed later must not stop the removal or the update of an app.
pub fn read_accepted(raw: &[u8]) -> Result<Package, Error> {
    package(envelope(raw)?.package.get().as_bytes())
}

fn envelope(raw: &[u8]) -> Result<Envelope<'_>, Error> {
    if raw.len() > MAX_ENVELOPE_BYTES {
        return Err(Error::TooLarge);
    }
    serde_json::from_slice(raw).map_err(|_| Error::Envelope)
}

fn package(signed: &[u8]) -> Result<Package, Error> {
    let wire: Wire = serde_json::from_slice(signed).map_err(|_| Error::Package)?;
    wire.check().ok_or(Error::Package)
}

pub fn verify_with(raw: &[u8], keys: &[Key]) -> Result<Package, Error> {
    let envelope = envelope(raw)?;
    let (_, key) = keys.iter().find(|(id, _)| *id == envelope.key_id).ok_or(Error::UnknownKey)?;
    let key = VerifyingKey::from_bytes(key).map_err(|_| Error::Signature)?;
    let signature = STANDARD.decode(envelope.signature).map_err(|_| Error::Signature)?;
    let signature = Signature::from_slice(&signature).map_err(|_| Error::Signature)?;
    // The exact bytes, not a normalized copy.
    let signed = envelope.package.get().as_bytes();
    key.verify_strict(&[DOMAIN, signed].concat(), &signature).map_err(|_| Error::Signature)?;
    package(signed)
}

impl Wire {
    fn check(self) -> Option<Package> {
        let id = PackageId::parse(&self.id)?;
        let requires: Vec<_> = self.requires.iter().map(|other| Some((PackageId::parse(&other.id)?, other.revision))).collect::<Option<_>>()?;
        // Each list is in order without repeats, so that one package has one form.
        let good = self.schema == 1
            && version(&self.version)
            && revision(self.revision)
            && (1..=MAX_REVISION).contains(&self.host_contract)
            && self.module.as_deref() == id.module()
            && self.app.is_some() == id.module().is_some()
            && self.app.as_ref().is_none_or(App::valid)
            && requires.is_sorted_by(|one, next| one.0 < next.0)
            && requires.iter().all(|(other, lowest)| *other != id && revision(*lowest))
            // The gates pass all connections of the ID, so the package must name all of them.
            && self.connections == id.connections()
            && id.dependencies().len() == requires.len()
            && id.dependencies().iter().zip(&requires).all(|((expected, minimum), (other, lowest))| expected == other && lowest >= minimum)
            && self.service.valid(id);
        good.then_some(Package {
            id,
            version: self.version,
            revision: self.revision,
            state: self.state,
            host_contract: self.host_contract,
            app: self.app,
            requires,
            connections: self.connections,
            service: self.service,
        })
    }
}

impl App {
    fn valid(&self) -> bool {
        let signature = self.signature.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte));
        (1..=MAX_MANIFEST_BYTES).contains(&self.manifest.len()) && self.signature.len() == 86 && signature
    }
}

impl Service {
    fn valid(&self, app: PackageId) -> bool {
        const ASSISTANT_COMMAND: [&str; 2] = ["/opt/linchpin/bin/linchpin-assistant-service", "/instance/config/assistant.json"];
        let folder = |name: &String| (1..=32).contains(&name.len()) && name.bytes().all(|byte| byte.is_ascii_lowercase() || byte == b'-');
        self.image.strip_prefix("sha256:").is_some_and(digest)
            && digest(&self.archive.sha256)
            && (1..=MAX_ARCHIVE_BYTES).contains(&self.archive.bytes)
            && (1..=16).contains(&self.command.len())
            && self.command[0].starts_with('/')
            && self.command.iter().all(|part| argument(part))
            && (app != PackageId::Assistant || self.command == ASSISTANT_COMMAND)
            && (app != PackageId::Draft
                || (self.command == ["/opt/linchpin/bin/linchpin-draft-service", "/instance/config/draft.json"] && self.folders.is_empty()))
            && self.folders.len() <= 8
            && self.folders.iter().all(folder)
            && self.folders.is_sorted_by(|one, next| one < next)
            && (64..=4096).contains(&self.memory_mb)
    }
}

/// Compose replaces `$`, and no program of Linchpin needs a space or a quote here.
fn argument(part: &str) -> bool {
    (1..=256).contains(&part.len())
        && part.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"/._=:-".contains(&byte))
        && !part.split('/').any(|step| step == "..")
}

fn revision(value: u64) -> bool {
    (1..=MAX_REVISION).contains(&value)
}

/// Three numbers, for example `1.0.0`.
fn version(text: &str) -> bool {
    let number =
        |part: &str| (1..=5).contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_digit()) && (part == "0" || !part.starts_with('0'));
    text.split('.').count() == 3 && text.split('.').all(number)
}

pub fn digest(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
