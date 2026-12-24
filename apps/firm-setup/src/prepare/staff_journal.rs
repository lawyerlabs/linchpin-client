//! Append-only staff-stack journal.
//!
//! The current format is bounded, append-only JSON Lines: an explicit
//! `format: 1` binding record followed by ordered event records, each written
//! and fsynced before the append returns. A journal resumes by reading it back;
//! a file that is incomplete, out of order or unrecognised fails closed rather
//! than being guessed at.
//!
//! The previous six-line `staff-stack` file is still read, as a classification
//! only: this module never writes it and performs no Docker or credential work.
//! `staff_pilot` drives preparation from [`next_step`] and records each step's
//! completion here, so this module is the single writer of the file.

use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use super::{full_id, resume::Artifact};
use crate::locked::Locked;

/// On-disk format version. A record with any other value is rejected.
pub const FORMAT: u32 = 1;

/// Upper bound on the whole file, so a corrupt or hostile file is never read without limit.
const MAX: usize = 64 * 1024;

/// Opaque, secret-free failure. `Io` may resolve on retry; `SavedState` means
/// the file cannot be trusted (malformed, unknown or conflicting) and needs
/// operator recovery.
#[derive(Debug, PartialEq, Eq)]
pub enum JournalError {
    Io,
    SavedState,
}

/// Exact identity of a prepared firm, stored so a retry can reuse the same
/// helper names. Contains no credentials or personal data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub device_container_id: String,
    pub hostname: String,
    pub init_image_id: String,
    pub auth_image_id: String,
    pub web_image_id: String,
    pub share_image_id: String,
    /// Caller-generated, reused verbatim on retry so helper names are deterministic.
    pub helper_suffix: String,
}

impl Binding {
    fn validate(&self) -> Result<(), JournalError> {
        if full_id(&self.device_container_id)
            && safe_text(&self.hostname, 253)
            && safe_text(&self.init_image_id, 256)
            && safe_text(&self.auth_image_id, 256)
            && safe_text(&self.web_image_id, 256)
            && safe_text(&self.share_image_id, 256)
            && safe_suffix(&self.helper_suffix)
        {
            Ok(())
        } else {
            Err(JournalError::SavedState)
        }
    }
}

/// One completed preparation step, in the fixed order [`ORDER`]. A `*Started`
/// event records a non-idempotent step before its side effect, so a retry can
/// tell "not begun" from "begun, outcome unknown".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    FixturePrepareStarted,
    FixturePrepared,
    AuthInitStarted,
    AuthInstallationId(String),
    WebCredentialStarted,
    WebCredentialPersisted,
    SignInstallationId(String),
    ShareInstallationId(String),
    SignCredentialStarted,
    SignCredentialPersisted,
    ShareCredentialStarted,
    ShareCredentialPersisted,
    WebConfigurationStarted,
    WebConfigurationPersisted,
    AuthServiceContainerId(String),
    WebServiceContainerId(String),
    ShareServiceContainerId(String),
    LicenceImported,
}

impl Event {
    fn name(&self) -> EventName {
        match self {
            Event::FixturePrepareStarted => EventName::FixturePrepareStarted,
            Event::FixturePrepared => EventName::FixturePrepared,
            Event::AuthInitStarted => EventName::AuthInitStarted,
            Event::AuthInstallationId(_) => EventName::AuthInstallationId,
            Event::WebCredentialStarted => EventName::WebCredentialStarted,
            Event::WebCredentialPersisted => EventName::WebCredentialPersisted,
            Event::SignInstallationId(_) => EventName::SignInstallationId,
            Event::ShareInstallationId(_) => EventName::ShareInstallationId,
            Event::SignCredentialStarted => EventName::SignCredentialStarted,
            Event::SignCredentialPersisted => EventName::SignCredentialPersisted,
            Event::ShareCredentialStarted => EventName::ShareCredentialStarted,
            Event::ShareCredentialPersisted => EventName::ShareCredentialPersisted,
            Event::WebConfigurationStarted => EventName::WebConfigurationStarted,
            Event::WebConfigurationPersisted => EventName::WebConfigurationPersisted,
            Event::AuthServiceContainerId(_) => EventName::AuthServiceContainerId,
            Event::WebServiceContainerId(_) => EventName::WebServiceContainerId,
            Event::ShareServiceContainerId(_) => EventName::ShareServiceContainerId,
            Event::LicenceImported => EventName::LicenceImported,
        }
    }

    fn id(&self) -> Option<&str> {
        match self {
            Event::AuthInstallationId(id)
            | Event::SignInstallationId(id)
            | Event::ShareInstallationId(id)
            | Event::AuthServiceContainerId(id)
            | Event::WebServiceContainerId(id)
            | Event::ShareServiceContainerId(id) => Some(id),
            _ => None,
        }
    }

    fn validate(&self) -> Result<(), JournalError> {
        let parsed = parse_event(EventRecord { format: FORMAT, event: self.name(), id: self.id().map(str::to_owned) })?;
        if &parsed == self { Ok(()) } else { Err(JournalError::SavedState) }
    }
}

/// A legacy six-line `staff-stack` record: the binding, and the three service
/// container IDs when it completed. Read-only in this slice.
#[derive(Debug, PartialEq, Eq)]
pub struct LegacyRecord {
    pub device_container_id: String,
    pub hostname: String,
    pub init_image_id: String,
    pub auth_image_id: String,
    pub web_image_id: String,
    pub share_image_id: String,
    /// Auth, Web and Share full container IDs, in that order, when present.
    pub container_ids: Option<[String; 3]>,
}

/// A locked, open current journal. Dropping it releases the file lock.
#[derive(Debug)]
pub struct StaffJournal {
    file: Locked,
    directory: PathBuf,
    binding: Option<Binding>,
    events: Vec<Event>,
}

/// The classification of an opened journal file.
#[derive(Debug)]
pub enum Opened {
    /// No existing record. Call [`StaffJournal::initialize`] to write the binding.
    New(StaffJournal),
    /// A current journal, with its stored binding and completed events.
    Current(StaffJournal),
    /// A legacy `staff-stack` record, read-only in this slice. The held [`Locked`]
    /// keeps the exclusive lock for the whole startup; the legacy bytes are
    /// never written.
    Legacy(LegacyRecord, Locked),
}

/// Open (creating if absent) and lock the journal, then classify its contents.
/// Never truncates or overwrites an existing record.
pub fn open(path: &Path) -> Result<Opened, JournalError> {
    let file = OpenOptions::new().read(true).append(true).create(true).open(path).map_err(|_| JournalError::Io)?;
    let mut file = Locked::exclusive(file).map_err(|_| JournalError::Io)?;
    let directory = path.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or(Path::new(".")).to_path_buf();
    let bytes = read(&mut file)?;
    Ok(match parse(&bytes)? {
        Parsed::Empty => Opened::New(StaffJournal { file, directory: directory.clone(), binding: None, events: Vec::new() }),
        Parsed::Current(binding, events) => Opened::Current(StaffJournal { file, directory, binding: Some(binding), events }),
        // Keep the locked file alive in the legacy variant, so a second opener
        // cannot take the lock while this startup is still running.
        Parsed::Legacy(record) => Opened::Legacy(record, file),
    })
}

impl StaffJournal {
    /// Write the binding record for a new journal and fsync it. Fails unless the
    /// journal is new.
    pub fn initialize(&mut self, binding: Binding) -> Result<(), JournalError> {
        if self.binding.is_some() {
            return Err(JournalError::SavedState);
        }
        binding.validate()?;
        let line = serde_json::to_string(&BindingRecord { format: FORMAT, binding: binding.clone() }).map_err(|_| JournalError::Io)?;
        write_line(&mut self.file, &line)?;
        self.binding = Some(binding);
        sync_directory(&self.directory)
    }

    /// Append the next event in the fixed order, fsynced before returning. An
    /// out-of-order, duplicate or trailing event is rejected.
    pub fn append(&mut self, event: Event) -> Result<(), JournalError> {
        if self.binding.is_none() || ORDER.get(self.events.len()).copied() != Some(event.name()) {
            return Err(JournalError::SavedState);
        }
        event.validate()?;
        let line = serde_json::to_string(&EventRecord { format: FORMAT, event: event.name(), id: event.id().map(str::to_owned) })
            .map_err(|_| JournalError::Io)?;
        write_line(&mut self.file, &line)?;
        self.events.push(event);
        Ok(())
    }

    /// Re-read and re-validate the journal from disk.
    pub fn reload(&mut self) -> Result<(), JournalError> {
        let bytes = read(&mut self.file)?;
        match parse(&bytes)? {
            Parsed::Empty => {
                self.binding = None;
                self.events.clear();
            }
            Parsed::Current(binding, events) => {
                self.binding = Some(binding);
                self.events = events;
            }
            Parsed::Legacy(_) => return Err(JournalError::SavedState),
        }
        Ok(())
    }

    /// The stored binding, present once the journal is initialized.
    pub fn binding(&self) -> Option<&Binding> {
        self.binding.as_ref()
    }

    /// The events completed so far, in order.
    pub fn events(&self) -> &[Event] {
        &self.events
    }

    /// The recorded Auth installation id, once the Auth step completed.
    pub fn auth_installation_id(&self) -> Option<&str> {
        installation_id(&self.events, |event| match event {
            Event::AuthInstallationId(id) => Some(id),
            _ => None,
        })
    }

    /// The recorded Sign installation id, once its step completed.
    pub fn sign_installation_id(&self) -> Option<&str> {
        installation_id(&self.events, |event| match event {
            Event::SignInstallationId(id) => Some(id),
            _ => None,
        })
    }

    /// The recorded Share installation id, once its step completed.
    pub fn share_installation_id(&self) -> Option<&str> {
        installation_id(&self.events, |event| match event {
            Event::ShareInstallationId(id) => Some(id),
            _ => None,
        })
    }
}

fn installation_id<'a>(events: &'a [Event], pick: impl Fn(&'a Event) -> Option<&'a String>) -> Option<&'a str> {
    events.iter().find_map(|event| pick(event).map(String::as_str))
}

/// The next preparation action, in the fixed order [`ORDER`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    PrepareFixture,
    StartAuthInit,
    ResumeAuthInit,
    IssueWebCredential,
    SignInstallationId,
    ShareInstallationId,
    IssueSignCredential,
    IssueShareCredential,
    WriteWebConfiguration,
    CreateAuthContainer,
    CreateWebContainer,
    CreateShareContainer,
    ImportLicence,
    Done,
}

/// The next action to run, given the events already completed. The events must
/// be a valid prefix of [`ORDER`]; anything else fails closed. When the next
/// pending event completes a non-idempotent step whose start was already
/// recorded — a credential that may already exist on disk — this fails closed
/// rather than guessing, so an operator recovers. Auth is the exception: a
/// recorded start without its id means the init may have committed, so it
/// resumes read-only instead of re-running `fresh-init`.
pub fn next_step(events: &[Event]) -> Result<Step, JournalError> {
    for (index, event) in events.iter().enumerate() {
        if ORDER.get(index).copied() != Some(event.name()) {
            return Err(JournalError::SavedState);
        }
        // Validate the payload with the same rules as the disk parser, so a
        // malformed id in an otherwise well-ordered history fails closed here
        // too rather than being trusted by the planner.
        event.validate()?;
    }
    match ORDER.get(events.len()).copied() {
        None => Ok(Step::Done),
        Some(EventName::FixturePrepareStarted) => Ok(Step::PrepareFixture),
        // The fixture prepare began but never completed: re-running it would
        // regenerate the CA and keys, so fail closed instead.
        Some(EventName::FixturePrepared) => Err(JournalError::SavedState),
        Some(EventName::AuthInitStarted) => Ok(Step::StartAuthInit),
        Some(EventName::AuthInstallationId) => Ok(Step::ResumeAuthInit),
        Some(EventName::WebCredentialStarted) => Ok(Step::IssueWebCredential),
        Some(EventName::WebCredentialPersisted) => Err(JournalError::SavedState),
        Some(EventName::SignInstallationId) => Ok(Step::SignInstallationId),
        Some(EventName::ShareInstallationId) => Ok(Step::ShareInstallationId),
        Some(EventName::SignCredentialStarted) => Ok(Step::IssueSignCredential),
        Some(EventName::SignCredentialPersisted) => Err(JournalError::SavedState),
        Some(EventName::ShareCredentialStarted) => Ok(Step::IssueShareCredential),
        Some(EventName::ShareCredentialPersisted) => Err(JournalError::SavedState),
        Some(EventName::WebConfigurationStarted) => Ok(Step::WriteWebConfiguration),
        // The web helper rewrites `/fixture/web.json`; a recorded start with an
        // unknown outcome is never re-run with possibly different inputs.
        Some(EventName::WebConfigurationPersisted) => Err(JournalError::SavedState),
        Some(EventName::AuthServiceContainerId) => Ok(Step::CreateAuthContainer),
        Some(EventName::WebServiceContainerId) => Ok(Step::CreateWebContainer),
        Some(EventName::ShareServiceContainerId) => Ok(Step::CreateShareContainer),
        Some(EventName::LicenceImported) => Ok(Step::ImportLicence),
    }
}

/// The durable artifact a fail-closed gap names, if any. [`next_step`] refuses
/// to guess at a `*Started` whose matching `*Persisted` is the next event; where
/// that gap is a credential or the Web configuration, this returns the artifact
/// the operator must resolve, so the decision can be offered to the
/// verified-resume seam. An interrupted fixture prepare names no artifact, and a
/// history that is not a valid [`ORDER`] prefix (or a malformed payload) returns
/// `None`, so a mismatch is never mistaken for a resumable boundary.
pub fn gap(events: &[Event]) -> Option<Artifact> {
    for (index, event) in events.iter().enumerate() {
        if ORDER.get(index).copied() != Some(event.name()) || event.validate().is_err() {
            return None;
        }
    }
    match ORDER.get(events.len()).copied()? {
        EventName::WebCredentialPersisted => Some(Artifact::WebCredential),
        EventName::SignCredentialPersisted => Some(Artifact::SignCredential),
        EventName::ShareCredentialPersisted => Some(Artifact::ShareCredential),
        EventName::WebConfigurationPersisted => Some(Artifact::WebConfiguration),
        // The fixture prepare gap and every non-gap boundary name no durable
        // artifact the resume policy can act on.
        _ => None,
    }
}

/// The Auth, Web and Share service container IDs, once all three are recorded.
pub fn service_ids(events: &[Event]) -> Option<[String; 3]> {
    let mut ids: [Option<String>; 3] = [None, None, None];
    for event in events {
        match event {
            Event::AuthServiceContainerId(id) => ids[0] = Some(id.clone()),
            Event::WebServiceContainerId(id) => ids[1] = Some(id.clone()),
            Event::ShareServiceContainerId(id) => ids[2] = Some(id.clone()),
            _ => {}
        }
    }
    match ids {
        [Some(auth), Some(web), Some(share)] => Some([auth, web, share]),
        _ => None,
    }
}

/// A fresh, [`safe_suffix`]-valid helper-name suffix. Stored in the binding so a
/// retry reuses the same helper container names instead of colliding.
pub fn new_helper_suffix() -> Result<String, JournalError> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| JournalError::Io)?;
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut suffix = String::with_capacity(32);
    for byte in bytes {
        suffix.push(HEX[(byte >> 4) as usize] as char);
        suffix.push(HEX[(byte & 0x0f) as usize] as char);
    }
    Ok(suffix)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BindingRecord {
    format: u32,
    binding: Binding,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EventRecord {
    format: u32,
    event: EventName,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum EventName {
    FixturePrepareStarted,
    FixturePrepared,
    AuthInitStarted,
    AuthInstallationId,
    WebCredentialStarted,
    WebCredentialPersisted,
    SignInstallationId,
    ShareInstallationId,
    SignCredentialStarted,
    SignCredentialPersisted,
    ShareCredentialStarted,
    ShareCredentialPersisted,
    WebConfigurationStarted,
    WebConfigurationPersisted,
    AuthServiceContainerId,
    WebServiceContainerId,
    ShareServiceContainerId,
    LicenceImported,
}

const ORDER: [EventName; 18] = [
    EventName::FixturePrepareStarted,
    EventName::FixturePrepared,
    EventName::AuthInitStarted,
    EventName::AuthInstallationId,
    EventName::WebCredentialStarted,
    EventName::WebCredentialPersisted,
    EventName::SignInstallationId,
    EventName::ShareInstallationId,
    EventName::SignCredentialStarted,
    EventName::SignCredentialPersisted,
    EventName::ShareCredentialStarted,
    EventName::ShareCredentialPersisted,
    EventName::WebConfigurationStarted,
    EventName::WebConfigurationPersisted,
    EventName::AuthServiceContainerId,
    EventName::WebServiceContainerId,
    EventName::ShareServiceContainerId,
    EventName::LicenceImported,
];

enum Parsed {
    Empty,
    Legacy(LegacyRecord),
    Current(Binding, Vec<Event>),
}

fn read(file: &mut File) -> Result<Vec<u8>, JournalError> {
    file.seek(SeekFrom::Start(0)).map_err(|_| JournalError::Io)?;
    let mut bytes = Vec::new();
    Read::by_ref(file).take((MAX + 1) as u64).read_to_end(&mut bytes).map_err(|_| JournalError::Io)?;
    if bytes.len() > MAX {
        return Err(JournalError::SavedState);
    }
    Ok(bytes)
}

fn write_line(file: &mut File, line: &str) -> Result<(), JournalError> {
    let line = format!("{line}\n");
    file.write_all(line.as_bytes()).and_then(|()| file.sync_all()).map_err(|_| JournalError::Io)
}

#[cfg(unix)]
fn sync_directory(directory: &Path) -> Result<(), JournalError> {
    File::open(directory).and_then(|file| file.sync_all()).map_err(|_| JournalError::Io)
}

#[cfg(windows)]
fn sync_directory(_directory: &Path) -> Result<(), JournalError> {
    // Windows has no Unix-style directory fsync; the file itself was synced above.
    Ok(())
}

fn parse(bytes: &[u8]) -> Result<Parsed, JournalError> {
    if bytes.is_empty() {
        return Ok(Parsed::Empty);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| JournalError::SavedState)?;
    if text.starts_with('{') { parse_current(text) } else { parse_legacy(text).map(Parsed::Legacy) }
}

fn parse_current(text: &str) -> Result<Parsed, JournalError> {
    let mut lines = text.strip_suffix('\n').ok_or(JournalError::SavedState)?.split('\n');
    let binding: BindingRecord = serde_json::from_str(lines.next().ok_or(JournalError::SavedState)?).map_err(|_| JournalError::SavedState)?;
    if binding.format != FORMAT {
        return Err(JournalError::SavedState);
    }
    binding.binding.validate()?;
    let mut events = Vec::new();
    for line in lines {
        let record: EventRecord = serde_json::from_str(line).map_err(|_| JournalError::SavedState)?;
        if record.format != FORMAT {
            return Err(JournalError::SavedState);
        }
        let event = parse_event(record)?;
        if ORDER.get(events.len()).copied() != Some(event.name()) {
            return Err(JournalError::SavedState);
        }
        events.push(event);
    }
    Ok(Parsed::Current(binding.binding, events))
}

fn parse_legacy(text: &str) -> Result<LegacyRecord, JournalError> {
    let body = text.strip_suffix('\n').ok_or(JournalError::SavedState)?;
    let lines: Vec<&str> = body.split('\n').collect();
    let [device, hostname, init, auth, web, share, rest @ ..] = lines.as_slice() else {
        return Err(JournalError::SavedState);
    };
    if !full_id(device)
        || !safe_text(hostname, 253)
        || !safe_text(init, 256)
        || !safe_text(auth, 256)
        || !safe_text(web, 256)
        || !safe_text(share, 256)
    {
        return Err(JournalError::SavedState);
    }
    let container_ids = match rest {
        [] => None,
        [a, b, c] if full_id(a) && full_id(b) && full_id(c) => Some([(*a).to_owned(), (*b).to_owned(), (*c).to_owned()]),
        _ => return Err(JournalError::SavedState),
    };
    Ok(LegacyRecord {
        device_container_id: (*device).to_owned(),
        hostname: (*hostname).to_owned(),
        init_image_id: (*init).to_owned(),
        auth_image_id: (*auth).to_owned(),
        web_image_id: (*web).to_owned(),
        share_image_id: (*share).to_owned(),
        container_ids,
    })
}

fn parse_event(record: EventRecord) -> Result<Event, JournalError> {
    let id = record.id.as_deref();
    let event = match record.event {
        EventName::FixturePrepareStarted => Event::FixturePrepareStarted,
        EventName::FixturePrepared => Event::FixturePrepared,
        EventName::AuthInitStarted => Event::AuthInitStarted,
        EventName::WebCredentialStarted => Event::WebCredentialStarted,
        EventName::WebCredentialPersisted => Event::WebCredentialPersisted,
        EventName::SignCredentialStarted => Event::SignCredentialStarted,
        EventName::SignCredentialPersisted => Event::SignCredentialPersisted,
        EventName::ShareCredentialStarted => Event::ShareCredentialStarted,
        EventName::ShareCredentialPersisted => Event::ShareCredentialPersisted,
        EventName::WebConfigurationStarted => Event::WebConfigurationStarted,
        EventName::WebConfigurationPersisted => Event::WebConfigurationPersisted,
        EventName::LicenceImported => Event::LicenceImported,
        EventName::AuthInstallationId => Event::AuthInstallationId(identity_id("lpa_", id)?),
        EventName::SignInstallationId => Event::SignInstallationId(identity_id("lps_", id)?),
        EventName::ShareInstallationId => Event::ShareInstallationId(identity_id("lps_", id)?),
        EventName::AuthServiceContainerId => Event::AuthServiceContainerId(service_id(id)?),
        EventName::WebServiceContainerId => Event::WebServiceContainerId(service_id(id)?),
        EventName::ShareServiceContainerId => Event::ShareServiceContainerId(service_id(id)?),
    };
    // A completion marker must not carry an ID.
    if event.id().is_none() && id.is_some() {
        return Err(JournalError::SavedState);
    }
    Ok(event)
}

fn identity_id(prefix: &str, id: Option<&str>) -> Result<String, JournalError> {
    let value = id.ok_or(JournalError::SavedState)?;
    value
        .strip_prefix(prefix)
        .filter(|hex| hex.len() == 32 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
        .map(|_| value.to_owned())
        .ok_or(JournalError::SavedState)
}

fn service_id(id: Option<&str>) -> Result<String, JournalError> {
    let value = id.ok_or(JournalError::SavedState)?;
    full_id(value).then(|| value.to_owned()).ok_or(JournalError::SavedState)
}

/// Bounded printable ASCII with no whitespace or control bytes.
fn safe_text(value: &str, max: usize) -> bool {
    !value.is_empty() && value.len() <= max && value.bytes().all(|b| b.is_ascii_graphic())
}

fn safe_suffix(value: &str) -> bool {
    !value.is_empty() && value.len() <= 64 && value.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full(byte: char) -> String {
        std::iter::repeat_n(byte, 64).collect()
    }

    fn hex32(seed: u8) -> String {
        (0..32u32).map(|i| char::from_digit((u32::from(seed) + i) % 16, 16).unwrap()).collect()
    }

    fn image(byte: char) -> String {
        format!("sha256:{}", full(byte))
    }

    fn binding() -> Binding {
        Binding {
            device_container_id: full('a'),
            hostname: "device.tailnet.ts.net".to_owned(),
            init_image_id: image('b'),
            auth_image_id: image('c'),
            web_image_id: image('d'),
            share_image_id: image('e'),
            helper_suffix: "pilot-abc123".to_owned(),
        }
    }

    fn complete_events() -> Vec<Event> {
        vec![
            Event::FixturePrepareStarted,
            Event::FixturePrepared,
            Event::AuthInitStarted,
            Event::AuthInstallationId(format!("lpa_{}", hex32(1))),
            Event::WebCredentialStarted,
            Event::WebCredentialPersisted,
            Event::SignInstallationId(format!("lps_{}", hex32(2))),
            Event::ShareInstallationId(format!("lps_{}", hex32(3))),
            Event::SignCredentialStarted,
            Event::SignCredentialPersisted,
            Event::ShareCredentialStarted,
            Event::ShareCredentialPersisted,
            Event::WebConfigurationStarted,
            Event::WebConfigurationPersisted,
            Event::AuthServiceContainerId(full('1')),
            Event::WebServiceContainerId(full('2')),
            Event::ShareServiceContainerId(full('3')),
            Event::LicenceImported,
        ]
    }

    fn path(dir: &tempfile::TempDir) -> std::path::PathBuf {
        dir.path().join("staff-stack")
    }

    fn new_journal(path: &Path) -> StaffJournal {
        match open(path).unwrap() {
            Opened::New(journal) => journal,
            other => panic!("expected new journal, got {other:?}"),
        }
    }

    fn current(path: &Path) -> StaffJournal {
        match open(path).unwrap() {
            Opened::Current(journal) => journal,
            other => panic!("expected current journal, got {other:?}"),
        }
    }

    fn saved_state(path: &Path) {
        assert!(matches!(open(path), Err(JournalError::SavedState)), "expected SavedState for {}", path.display());
    }

    fn legacy_binding() -> String {
        format!("{}\n{}\n{}\n{}\n{}\n{}\n", full('a'), "device.tailnet.ts.net", image('b'), image('c'), image('d'), image('e'))
    }

    #[test]
    fn empty_file_is_new_and_initialize_persists_the_binding() {
        let dir = tempfile::tempdir().unwrap();
        let path = path(&dir);
        let mut journal = new_journal(&path);
        assert_eq!(journal.binding(), None);
        assert!(journal.events().is_empty());
        journal.initialize(binding()).unwrap();
        assert_eq!(journal.binding(), Some(&binding()));
        drop(journal);
        let reopened = current(&path);
        assert_eq!(reopened.binding(), Some(&binding()));
        assert!(reopened.events().is_empty());
    }

    #[test]
    fn events_append_in_order_and_reload_and_reopen_are_stable() {
        let dir = tempfile::tempdir().unwrap();
        let path = path(&dir);
        let mut journal = new_journal(&path);
        journal.initialize(binding()).unwrap();
        let events = complete_events();
        for (i, event) in events.iter().enumerate() {
            journal.append(event.clone()).unwrap();
            journal.reload().unwrap();
            assert_eq!(journal.events(), &events[..=i]);
        }
        drop(journal);
        let mut reopened = current(&path);
        assert_eq!(reopened.events(), events.as_slice());
        reopened.reload().unwrap();
        assert_eq!(reopened.events(), events.as_slice());
    }

    #[test]
    fn out_of_order_duplicate_and_unbound_appends_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = path(&dir);
        let mut journal = new_journal(&path);
        assert_eq!(journal.append(Event::FixturePrepareStarted), Err(JournalError::SavedState));
        journal.initialize(binding()).unwrap();
        journal.append(Event::FixturePrepareStarted).unwrap();
        assert_eq!(journal.append(Event::FixturePrepareStarted), Err(JournalError::SavedState));
        assert_eq!(journal.append(Event::WebCredentialPersisted), Err(JournalError::SavedState));
        assert_eq!(journal.events(), [Event::FixturePrepareStarted]);
    }

    #[test]
    fn append_rejects_an_invalid_id_without_persisting_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = path(&dir);
        let mut journal = new_journal(&path);
        journal.initialize(binding()).unwrap();
        // Record the valid preceding intents so the malformed id is the next
        // expected event: only payload validation can reject it, not ordering.
        journal.append(Event::FixturePrepareStarted).unwrap();
        journal.append(Event::FixturePrepared).unwrap();
        journal.append(Event::AuthInitStarted).unwrap();
        drop(journal);
        // Windows locks reads too, so read the file only while no journal holds it.
        let before = std::fs::read(&path).unwrap();
        let mut journal = current(&path);

        assert_eq!(journal.append(Event::AuthInstallationId("bad".to_owned())), Err(JournalError::SavedState));
        assert_eq!(journal.events(), [Event::FixturePrepareStarted, Event::FixturePrepared, Event::AuthInitStarted]);
        drop(journal);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(current(&path).events(), [Event::FixturePrepareStarted, Event::FixturePrepared, Event::AuthInitStarted]);
    }

    #[test]
    fn legacy_binding_only_and_complete_records_classify() {
        let dir = tempfile::tempdir().unwrap();
        let path = path(&dir);
        std::fs::write(&path, legacy_binding()).unwrap();
        {
            let Opened::Legacy(record, _lock) = open(&path).unwrap() else { panic!("expected legacy") };
            assert_eq!(record.device_container_id, full('a'));
            assert_eq!(record.hostname, "device.tailnet.ts.net");
            assert_eq!(record.init_image_id, image('b'));
            assert_eq!(record.container_ids, None);
        }

        std::fs::write(&path, format!("{}{}\n{}\n{}\n", legacy_binding(), full('1'), full('2'), full('3'))).unwrap();
        let Opened::Legacy(record, _lock) = open(&path).unwrap() else { panic!("expected legacy") };
        assert_eq!(record.container_ids, Some([full('1'), full('2'), full('3')]));
    }

    #[test]
    fn legacy_open_holds_the_lock_until_the_handle_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let path = path(&dir);
        std::fs::write(&path, legacy_binding()).unwrap();
        let Opened::Legacy(_, lock) = open(&path).unwrap() else { panic!("expected legacy") };
        // The first handle still holds the lock, so a second opener is refused.
        assert_eq!(open(&path).unwrap_err(), JournalError::Io);
        drop(lock);
        assert!(matches!(open(&path), Ok(Opened::Legacy(..))));
    }

    #[test]
    fn legacy_partial_and_excess_service_ids_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = path(&dir);
        let ids = [full('1'), full('2'), full('3'), full('4')];
        for count in [1, 2, 4] {
            let mut record = legacy_binding();
            for id in &ids[..count] {
                record.push_str(id);
                record.push('\n');
            }
            std::fs::write(&path, &record).unwrap();
            saved_state(&path);
        }
    }

    #[test]
    fn unknown_fields_versions_and_events_fail_closed() {
        let dir = tempfile::tempdir().unwrap();
        let path = path(&dir);
        let mut journal = new_journal(&path);
        journal.initialize(binding()).unwrap();
        journal.append(Event::FixturePrepareStarted).unwrap();
        journal.append(Event::FixturePrepared).unwrap();
        drop(journal);
        let valid = std::fs::read_to_string(&path).unwrap();

        // A secret-like or otherwise unknown field is refused.
        std::fs::write(&path, valid.replace("\"format\":1", "\"format\":1,\"token\":\"secret\"")).unwrap();
        saved_state(&path);
        std::fs::write(&path, valid.replace("\"format\":1", "\"format\":2")).unwrap();
        saved_state(&path);
        std::fs::write(&path, valid.replace("fixture_prepared", "upload_credential")).unwrap();
        saved_state(&path);
        // Trailing partial record: the final newline is missing.
        std::fs::write(&path, valid.trim_end_matches('\n')).unwrap();
        saved_state(&path);
    }

    #[test]
    fn invalid_identity_service_and_marker_ids_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = path(&dir);
        let mut journal = new_journal(&path);
        journal.initialize(binding()).unwrap();
        journal.append(Event::FixturePrepareStarted).unwrap();
        journal.append(Event::FixturePrepared).unwrap();
        drop(journal);
        let prefix = std::fs::read_to_string(&path).unwrap();

        let cases = [
            r#"{"format":1,"event":"auth_installation_id","id":"lpa_short"}"#,
            r#"{"format":1,"event":"auth_installation_id","id":"lpa_ABCDEF0123456789ABCDEF0123456789"}"#,
            r#"{"format":1,"event":"auth_installation_id","id":"lps_0123456789abcdef0123456789abcdef"}"#,
            r#"{"format":1,"event":"auth_installation_id"}"#,
            r#"{"format":1,"event":"auth_service_container_id","id":"deadbeef"}"#,
        ];
        for case in cases {
            std::fs::write(&path, format!("{prefix}{case}\n")).unwrap();
            saved_state(&path);
        }
        // A completion marker carrying an ID is refused.
        let uppercase = full('A');
        std::fs::write(&path, format!("{prefix}{{\"format\":1,\"event\":\"auth_service_container_id\",\"id\":\"{uppercase}\"}}\n")).unwrap();
        saved_state(&path);
        std::fs::write(&path, format!("{prefix}{{\"format\":1,\"event\":\"fixture_prepared\",\"id\":\"lpa_{}\"}}\n", hex32(1))).unwrap();
        saved_state(&path);
    }

    #[test]
    fn oversized_and_non_utf8_inputs_fail_closed() {
        let dir = tempfile::tempdir().unwrap();
        let path = path(&dir);
        std::fs::write(&path, vec![b'x'; MAX + 1]).unwrap();
        saved_state(&path);
        std::fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
        saved_state(&path);
    }

    #[test]
    fn malformed_legacy_records_fail_closed() {
        let dir = tempfile::tempdir().unwrap();
        let path = path(&dir);
        let good = legacy_binding();
        std::fs::write(&path, good.replacen(full('a').as_str(), "not-an-id", 1)).unwrap();
        saved_state(&path);
        std::fs::write(&path, good.trim_end_matches('\n')).unwrap();
        saved_state(&path);
        std::fs::write(&path, format!("{good}extra\n")).unwrap();
        saved_state(&path);
        std::fs::write(&path, good.replacen('\n', "\n\n", 1)).unwrap();
        saved_state(&path);
        std::fs::write(&path, format!("{}\n", full('a'))).unwrap();
        saved_state(&path);
    }

    #[test]
    fn next_step_walks_every_prefix_and_blocks_non_idempotent_gaps() {
        let events = complete_events();
        // One outcome per prefix length. `None` is a fail-closed gap: a fixture
        // prepare or credential whose start was recorded but whose outcome is
        // unknown. A recorded Auth start without its id resumes read-only
        // (`ResumeAuthInit`), never `fresh-init`.
        let expected: [Option<Step>; 19] = [
            Some(Step::PrepareFixture),
            None,
            Some(Step::StartAuthInit),
            Some(Step::ResumeAuthInit),
            Some(Step::IssueWebCredential),
            None,
            Some(Step::SignInstallationId),
            Some(Step::ShareInstallationId),
            Some(Step::IssueSignCredential),
            None,
            Some(Step::IssueShareCredential),
            None,
            Some(Step::WriteWebConfiguration),
            None,
            Some(Step::CreateAuthContainer),
            Some(Step::CreateWebContainer),
            Some(Step::CreateShareContainer),
            Some(Step::ImportLicence),
            Some(Step::Done),
        ];
        assert_eq!(expected.len(), events.len() + 1);
        for (count, want) in expected.iter().enumerate() {
            let got = next_step(&events[..count]);
            match want {
                Some(step) => assert_eq!(got, Ok(*step), "at prefix {count}"),
                None => assert_eq!(got, Err(JournalError::SavedState), "at gap {count}"),
            }
        }
    }

    #[test]
    fn gap_names_the_artifact_only_at_a_durable_fail_closed_boundary() {
        let events = complete_events();
        // Each prefix length `next_step` fails closed at, and the artifact it
        // names. A fixture prepare gap names none.
        let named = [
            (1, None),
            (5, Some(Artifact::WebCredential)),
            (9, Some(Artifact::SignCredential)),
            (11, Some(Artifact::ShareCredential)),
            (13, Some(Artifact::WebConfiguration)),
        ];
        for (count, want) in named {
            assert_eq!(gap(&events[..count]), want, "at prefix {count}");
        }
        // A valid prefix whose next event is idempotent, and the full history,
        // name no gap.
        assert_eq!(gap(&events[..0]), None);
        assert_eq!(gap(&events), None);
        // A history that is not a valid prefix, or a malformed payload, is never
        // treated as a resumable boundary.
        let mut out_of_order = events[..1].to_vec();
        out_of_order.push(events[2].clone());
        assert_eq!(gap(&out_of_order), None);
        let mut malformed = events[..3].to_vec();
        malformed.push(Event::AuthInstallationId("bad".to_owned()));
        assert_eq!(gap(&malformed), None);
    }

    #[test]
    fn next_step_rejects_events_that_are_not_a_prefix() {
        let events = complete_events();
        let mut duplicate = events[..2].to_vec();
        duplicate.push(events[1].clone());
        assert_eq!(next_step(&duplicate), Err(JournalError::SavedState));
        let mut out_of_order = events[..1].to_vec();
        out_of_order.push(events[2].clone());
        assert_eq!(next_step(&out_of_order), Err(JournalError::SavedState));
    }

    #[test]
    fn next_step_rejects_a_malformed_payload() {
        let events = complete_events();
        // A well-ordered history whose payload is malformed fails closed, exactly
        // as the disk parser would, rather than being trusted by the planner.
        let mut bad_identity = events[..3].to_vec();
        bad_identity.push(Event::AuthInstallationId("bad".to_owned()));
        assert_eq!(next_step(&bad_identity), Err(JournalError::SavedState));
        let mut bad_container = events[..14].to_vec();
        bad_container.push(Event::AuthServiceContainerId("deadbeef".to_owned()));
        assert_eq!(next_step(&bad_container), Err(JournalError::SavedState));
    }

    #[test]
    fn next_step_never_reruns_an_interrupted_fixture_prepare() {
        let events = complete_events();
        // `FixturePrepareStarted` recorded without `FixturePrepared`: the prepare
        // helper may have regenerated the CA and keys, so fail closed rather than
        // run it again.
        assert_eq!(next_step(&events[..1]), Err(JournalError::SavedState));
        // A `FixturePrepared` with no recorded start is not a valid history either.
        assert_eq!(next_step(&events[1..2]), Err(JournalError::SavedState));
    }

    #[test]
    fn service_ids_are_reported_only_when_all_three_are_present() {
        let events = complete_events();
        assert_eq!(service_ids(&events[..14]), None);
        assert_eq!(service_ids(&events[..16]), None);
        assert_eq!(service_ids(&events), Some([full('1'), full('2'), full('3')]));
    }

    #[test]
    fn helper_suffixes_are_valid_and_distinct() {
        let first = new_helper_suffix().unwrap();
        let second = new_helper_suffix().unwrap();
        assert!(safe_suffix(&first) && safe_suffix(&second));
        assert_ne!(first, second);
    }

    #[test]
    fn an_interrupted_run_resumes_from_the_first_missing_step() {
        let dir = tempfile::tempdir().unwrap();
        let path = path(&dir);
        let mut journal = new_journal(&path);
        journal.initialize(binding()).unwrap();
        let events = complete_events();
        // Stop just after the Auth intent was recorded but before its id.
        for event in &events[..3] {
            journal.append(event.clone()).unwrap();
        }
        drop(journal);
        let reopened = current(&path);
        assert_eq!(next_step(reopened.events()), Ok(Step::ResumeAuthInit));
    }
}
