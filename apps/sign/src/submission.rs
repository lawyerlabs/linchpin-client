//! Immutable confirmed snapshots and a local intent journal. Only `client` performs IO
//! with the development adapter. Reopening an intent never resumes a POST.
mod client;
pub use client::DevelopmentService;

use crate::package::{ServiceField, service_fields};
use crate::preparation::{DraftLock, FieldKind, Preparation, write_replace};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::{
    fmt, fs,
    io::Read as _,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

pub const MAX_PDF_BYTES: usize = 10 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Invalid(&'static str),
    Local,
    Protocol,
    Connection,
    Unauthorized,
    Account,
    AlreadySubmitted,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Invalid(message) => message,
            Self::Local => "The submission could not be safely recorded on this device. Sending is blocked.",
            Self::Protocol => "The submission status could not be verified. Do not send again; check its status.",
            Self::Connection => "The signing service could not be reached. The outcome is unverified; check its status before taking further action.",
            Self::Unauthorized => "Sign-in was refused. The submission outcome is unverified; restore access and check its status.",
            Self::Account => "This submission belongs to another connection or account. Restore that connection to check its status.",
            Self::AlreadySubmitted => "A submission already exists for this draft. Check its status; do not send again.",
        })
    }
}
impl std::error::Error for Error {}
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Serialize)]
pub struct Contact {
    pub name: String,
    pub email: String,
}
#[derive(Serialize)]
struct Package {
    sha256: String,
    title: String,
    message: String,
    signing_order: &'static str,
    recipients: Vec<Contact>,
    fields: Vec<ServiceField>,
}
#[derive(Serialize)]
struct Payload<'a> {
    pdf: String,
    package: Package,
    destination_id: &'a str,
    destination_note: &'a str,
}

/// No mutable preparation or token is shared with the dispatch worker.
#[derive(Clone)]
pub struct Snapshot {
    body: Arc<Vec<u8>>,
    digest: String,
    pdf_digest: String,
    title: String,
    recipients: Vec<Contact>,
    destination: String,
    message: String,
    destination_note: String,
    fields: Vec<ServiceField>,
}
impl Snapshot {
    pub fn reviewed(preparation: &Preparation, destination_id: &str) -> Result<Self> {
        let review = preparation.review_snapshot().ok_or(Error::Invalid("Review the draft before Send."))?;
        if preparation.autosave_error().is_some() {
            return Err(Error::Invalid("Save the local draft successfully before Send."));
        }
        let title = review.name.trim().to_owned();
        if title.is_empty() || title.chars().count() > 255 || review.message.chars().count() > 5000 || review.destination.chars().count() > 500 {
            return Err(Error::Invalid("The request title, message or destination note is too long or missing."));
        }
        if preparation.pdf().size() > MAX_PDF_BYTES {
            return Err(Error::Invalid("This development signing service accepts PDFs up to 10 MiB."));
        }
        if !valid_destination(destination_id) {
            return Err(Error::Invalid("An approved filing destination is required before Send."));
        }
        if review.recipients.is_empty() || review.recipients.len() > 10 || review.fields.len() > 50 {
            return Err(Error::Invalid("This development service accepts one to ten recipients and up to fifty fields."));
        }
        let mut recipients = Vec::new();
        for recipient in &review.recipients {
            if recipient.email.is_empty() || recipient.email.len() > 254 || recipient.email.chars().any(char::is_control) {
                return Err(Error::Invalid("Enter an email address for every recipient before Send."));
            }
            if !review.fields.iter().any(|field| field.recipient == Some(recipient.id) && field.kind == FieldKind::Signature) {
                return Err(Error::Invalid("Place a signature field for every recipient before Send."));
            }
            recipients.push(Contact { name: recipient.name.clone(), email: recipient.email.clone() });
        }
        let fields = service_fields(preparation).map_err(|_| Error::Invalid("Check the field placements and review again before Send."))?;
        if fields.iter().any(|field| field.page > 1000) {
            return Err(Error::Invalid("This development service accepts fields on pages 1 to 1000."));
        }
        let pdf_digest = hex(&review.digest);
        let package = Package {
            sha256: pdf_digest.clone(),
            title: title.clone(),
            message: review.message.clone(),
            signing_order: "sequential",
            recipients: recipients.clone(),
            fields: fields.clone(),
        };
        let payload = Payload {
            pdf: base64::engine::general_purpose::STANDARD.encode(preparation.pdf().bytes().as_slice()),
            package,
            destination_id,
            destination_note: &review.destination,
        };
        let body = serde_json::to_vec(&payload).map_err(|_| Error::Invalid("The reviewed request could not be prepared."))?;
        Ok(Self {
            digest: digest(&body),
            body: Arc::new(body),
            pdf_digest,
            title,
            recipients,
            destination: destination_id.to_owned(),
            message: review.message.clone(),
            destination_note: review.destination.clone(),
            fields,
        })
    }
    pub fn digest(&self) -> &str {
        &self.digest
    }
    pub fn pdf_digest(&self) -> &str {
        &self.pdf_digest
    }
    pub fn title(&self) -> &str {
        &self.title
    }
    pub fn recipients(&self) -> &[Contact] {
        &self.recipients
    }
    pub fn destination(&self) -> &str {
        &self.destination
    }
    pub fn message(&self) -> &str {
        &self.message
    }
    pub fn destination_note(&self) -> &str {
        &self.destination_note
    }
    pub fn fields(&self) -> &[ServiceField] {
        &self.fields
    }
    pub fn body(&self) -> &[u8] {
        &self.body
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Pending,
    Accepted,
    Rejected,
    #[serde(other)]
    #[default]
    Unknown,
}

/// Contains correlation metadata only: no document bytes, recipient addresses or credentials.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Intent {
    #[serde(skip)]
    path: Option<PathBuf>,
    #[serde(skip)]
    lease: Option<Arc<DraftLock>>,
    #[serde(skip)]
    dispatch: Option<Arc<AtomicBool>>,
    version: u32,
    request_id: String,
    snapshot_sha256: String,
    sha256: String,
    connection: String,
    #[serde(default)]
    state: State,
    #[serde(default)]
    reference: Option<String>,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    accepted_recorded: bool,
}
impl Intent {
    /// Must finish durably before the caller may dispatch this intent.
    pub fn begin(path: &Path, snapshot: &Snapshot, service: &DevelopmentService) -> Result<Self> {
        if snapshot.destination() != service.destination() {
            return Err(Error::Invalid("The filing destination does not match the approved connection."));
        }
        let lease = Arc::new(DraftLock::acquire(path).map_err(|_| Error::Local)?);
        if let Some(previous) = Self::read(path)? {
            if previous.connection != service.identity() {
                return Err(Error::Account);
            }
            if previous.state != State::Rejected || previous.accepted_recorded {
                return Err(Error::AlreadySubmitted);
            }
        }
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(|_| Error::Local)?;
        let intent = Self {
            path: Some(path.to_owned()),
            lease: Some(lease),
            dispatch: Some(Arc::new(AtomicBool::new(true))),
            version: 1,
            request_id: hex(&random),
            snapshot_sha256: snapshot.digest.clone(),
            sha256: snapshot.pdf_digest.clone(),
            connection: service.identity().to_owned(),
            state: State::Pending,
            reference: None,
            reason: None,
            accepted_recorded: false,
        };
        intent.write(path)?;
        Ok(intent)
    }
    pub fn load(path: &Path) -> Result<Option<Self>> {
        let lease = Arc::new(DraftLock::acquire(path).map_err(|_| Error::Local)?);
        let mut intent = Self::read(path)?;
        if let Some(record) = intent.as_mut() {
            record.lease = Some(lease);
            if record.state != State::Rejected {
                // A new process verifies acceptance from the service, never from a local flag alone.
                record.state = State::Unknown;
            }
        }
        Ok(intent)
    }
    fn read(path: &Path) -> Result<Option<Self>> {
        let file = match fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(Error::Local),
        };
        let mut bytes = Vec::new();
        file.take(8193).read_to_end(&mut bytes).map_err(|_| Error::Local)?;
        if bytes.len() > 8192 {
            return Err(Error::Local);
        }
        let mut record: Self = serde_json::from_slice(&bytes).map_err(|_| Error::Local)?;
        if record.version != 1
            || !is_hex(&record.request_id, 32)
            || !is_hex(&record.snapshot_sha256, 64)
            || !is_hex(&record.sha256, 64)
            || !is_hex(&record.connection, 64)
            || record.reference.as_deref().is_some_and(|reference| !valid_reference(reference))
            || (record.state == State::Rejected && !record.reason.as_deref().is_some_and(known_rejection))
            || (record.state == State::Accepted && record.reference.is_none())
        {
            return Err(Error::Local);
        }
        if record.state == State::Accepted {
            record.accepted_recorded = true;
        }
        if record.state == State::Rejected && record.accepted_recorded {
            return Err(Error::Local);
        }
        record.path = Some(path.to_owned());
        Ok(Some(record))
    }
    fn write(&self, path: &Path) -> Result<()> {
        if self.path.as_deref() != Some(path) || self.lease.is_none() {
            return Err(Error::Local);
        }
        // Do not overwrite unreadable or future records, including on a late worker result.
        if let Some(previous) = Self::read(path)?
            && ((previous.request_id != self.request_id && previous.state != State::Rejected)
                || (previous.request_id == self.request_id
                    && (previous.snapshot_sha256 != self.snapshot_sha256
                        || previous.sha256 != self.sha256
                        || previous.connection != self.connection
                        || (previous.accepted_recorded && !self.accepted_recorded)
                        || (previous.reference.is_some() && previous.reference != self.reference))))
        {
            return Err(Error::AlreadySubmitted);
        }
        let bytes = serde_json::to_vec(self).map_err(|_| Error::Local)?;
        write_replace(path, &bytes).map_err(|_| Error::Local)
    }
    fn check_pending(&self) -> Result<()> {
        let path = self.path.as_deref().ok_or(Error::Local)?;
        let saved = Self::read(path)?.ok_or(Error::Local)?;
        if self.state != State::Pending
            || saved.state != State::Pending
            || saved.request_id != self.request_id
            || saved.snapshot_sha256 != self.snapshot_sha256
            || saved.sha256 != self.sha256
            || saved.connection != self.connection
        {
            return Err(Error::AlreadySubmitted);
        }
        Ok(())
    }
    // Pending worker/UI copies share one transport permission. A deserialized
    // intent has none and may only recover with GET.
    fn take_dispatch(&self) -> Result<()> {
        self.dispatch
            .as_ref()
            .ok_or(Error::AlreadySubmitted)?
            .compare_exchange(true, false, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| ())
            .map_err(|_| Error::AlreadySubmitted)
    }
    pub fn apply(&mut self, path: &Path, answer: Result<VerifiedReply>) -> Result<()> {
        let answer = answer.and_then(|reply| {
            if reply.request_id == self.request_id
                && reply.snapshot == self.snapshot_sha256
                && reply.pdf == self.sha256
                && !(self.accepted_recorded && reply.state == State::Rejected)
            {
                Ok(reply)
            } else {
                Err(Error::Protocol)
            }
        });
        let mut next = self.clone();
        next.state = State::Unknown;
        next.reference = self.reference.clone();
        next.reason = None;
        if let Ok(reply) = &answer {
            next.state = reply.state;
            next.reference = reply.reference.clone();
            next.reason = reply.reason.clone();
            next.accepted_recorded |= reply.state == State::Accepted;
        }
        if let Err(error) = next.write(path) {
            self.state = State::Unknown;
            return Err(error);
        }
        *self = next;
        answer.map(|_| ())
    }
    pub fn check_service(&self, service: &DevelopmentService) -> Result<()> {
        if self.lease.is_none() {
            return Err(Error::Local);
        }
        if self.connection != service.identity() {
            return Err(Error::Account);
        }
        Ok(())
    }
    pub fn state(&self) -> State {
        self.state
    }
    pub fn request_id(&self) -> &str {
        &self.request_id
    }
    pub fn pdf_digest(&self) -> &str {
        &self.sha256
    }
    pub fn snapshot_digest(&self) -> &str {
        &self.snapshot_sha256
    }
    pub fn reference(&self) -> Option<&str> {
        self.reference.as_deref()
    }
    pub fn reason(&self) -> Option<&str> {
        self.reason.as_deref()
    }
}

/// Constructed only after wire correlation and block-state checks.
#[derive(Clone)]
pub struct VerifiedReply {
    request_id: String,
    snapshot: String,
    pdf: String,
    state: State,
    reference: Option<String>,
    reason: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    request_id: String,
    snapshot_sha256: String,
    sha256: String,
    #[serde(default)]
    package_digest: Option<String>,
    #[serde(default)]
    draft_reference: Option<String>,
    status: String,
    send_block: Option<String>,
    #[serde(default)]
    reason: Option<String>,
}
impl Reply {
    fn verify(bytes: &[u8], intent: &Intent) -> Result<VerifiedReply> {
        let object: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| Error::Protocol)?;
        if object.get("send_block").is_none() {
            return Err(Error::Protocol);
        }
        let mut reply: Self = serde_json::from_slice(bytes).map_err(|_| Error::Protocol)?;
        reply.draft_reference = reply.draft_reference.filter(|value| !value.is_empty());
        reply.package_digest = reply.package_digest.filter(|value| !value.is_empty());
        reply.reason = reply.reason.filter(|value| !value.is_empty());
        if reply.request_id != intent.request_id
            || reply.snapshot_sha256 != intent.snapshot_sha256
            || reply.sha256 != intent.sha256
            || intent.reference.as_ref().is_some_and(|known| reply.draft_reference.as_ref() != Some(known))
            || reply.draft_reference.as_deref().is_some_and(|reference| !valid_reference(reference))
            || reply.package_digest.as_deref().is_some_and(|value| !is_hex(value, 64))
        {
            return Err(Error::Protocol);
        }
        let state = match (reply.status.as_str(), reply.send_block.as_deref()) {
            ("send_accepted", None) if reply.draft_reference.is_some() && reply.package_digest.is_some() && reply.reason.is_none() => State::Accepted,
            ("outcome_unknown", Some("outcome_unknown")) => State::Unknown,
            ("rejected", None)
                if reply.reason.as_deref().is_some_and(known_rejection) && reply.draft_reference.is_none() && reply.package_digest.is_none() =>
            {
                State::Rejected
            }
            _ => return Err(Error::Protocol),
        };
        Ok(VerifiedReply {
            request_id: reply.request_id,
            snapshot: reply.snapshot_sha256,
            pdf: reply.sha256,
            state,
            reference: reply.draft_reference,
            reason: if state == State::Rejected { reply.reason } else { None },
        })
    }
}

fn known_rejection(reason: &str) -> bool {
    matches!(
        reason,
        "invalid_package"
            | "invalid_pdf"
            | "destination_mismatch"
            | "destination_unavailable"
            | "state_unavailable"
            | "allowance_exhausted"
            | "not_canonical"
            | "pdf_too_large"
            | "pdf_hash_mismatch"
            | "invalid_request"
            | "unsupported_media_type"
            | "snapshot_mismatch"
    )
}
pub fn journal_path(draft: &Path) -> PathBuf {
    let mut path = draft.as_os_str().to_owned();
    path.push(".submission.json");
    PathBuf::from(path)
}
fn valid_destination(value: &str) -> bool {
    !value.is_empty() && value.len() <= 128 && value.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}
fn valid_reference(value: &str) -> bool {
    !value.is_empty() && value.len() <= 128 && value.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
}
fn is_hex(value: &str, size: usize) -> bool {
    value.len() == size && value.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
fn digest(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}
