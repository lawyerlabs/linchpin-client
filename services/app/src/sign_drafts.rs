//! Firm-side Sign draft store (ADR 0017 Decision 1).
//!
//! Each draft is one encrypted file under `<state_dir>/drafts/<id>.bin`.
//! The key is 32 random bytes in `<state_dir>/draft.key` (mode 0600, written
//! atomically). Record format: `version(1) ‖ nonce(12) ‖ AES-256-GCM(JSON)`,
//! with the draft ID as AAD. Saves are atomic (temp file, fsync, rename).
//! Unsent drafts expire 30 days after `saved_at`; expired drafts read as not
//! found even before `sweep_expired` removes them.
//!
//! Concurrency model:
//! - One process at a time holds exclusive ownership of `<state_dir>/lock`.
//! - One `Mutex<()>` serialises `create`, `save`, `delete`, and each
//!   check-then-remove in `sweep_expired`. Reads are lock-free.
//! - A summary of each draft stays in memory, so a list opens no PDF. The state
//!   lock makes this process the only writer. `open` and each sweep rebuild it.
//!
//! Guided format 6 backups preserve these encrypted files with their key (ADR 0017).

use crate::firm_sign::PdfRejection;
use linchpin_sealed_store::{
    Cipher, StateLock, StoreError, acquire_state_lock, atomic_write, check_id, ensure_private_dir, load_or_create_key, new_id, read_capped,
    remove_leftovers, sync_dir,
};
use sha2::{Digest as _, Sha256};
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use zeroize::{Zeroize as _, Zeroizing};

const PDF_LIMIT: usize = 10 * 1024 * 1024;
const PACKAGE_LIMIT: usize = 16 * 1024 * 1024;
/// Live drafts of one owner, as stored. A new draft is refused at this size; a saved draft can still grow.
const OWNER_LIMIT: u64 = 500 * 1024 * 1024;
const RETENTION_SECS: i64 = 30 * 24 * 60 * 60;
/// The longest title that the Sign page accepts.
const TITLE_CHARS: usize = 255;
const KEY_FILE: &str = "draft.key";
const DRAFTS_DIR: &str = "drafts";

// MAX_RECORD: version(1) + nonce(12) + GCM-tag(16) + base64-of-10MiB-PDF + 16MiB-package + small JSON.
// base64 of 10 MiB = ceil(10*1024*1024 * 4/3) = 13_981_016.
// Total headroom: 1 + 12 + 16 + 13_981_016 + 16*1024*1024 + 65_536 = 30_822_373.
// Round up to 32 MiB for a clean constant with margin.
const MAX_RECORD: usize = 32 * 1024 * 1024;

/// Typed store errors. Messages never include key or draft content.
#[derive(Debug, PartialEq, Eq)]
pub enum DraftError {
    /// Draft ID is not 32 lowercase hex characters.
    InvalidId,
    /// No live draft with this ID (absent or expired).
    NotFound,
    /// PDF exceeds 10 MiB.
    PdfTooLarge,
    /// Package JSON exceeds 16 MiB.
    PackageTooLarge,
    /// Key file missing, wrong type/permissions/length, or symlink.
    BadKey(&'static str),
    /// Stored record is corrupt, truncated, or not decryptable.
    Corrupt,
    /// Encrypted record on disk or about to be written exceeds MAX_RECORD bytes.
    RecordTooLarge,
    /// The owner's live drafts already use `OWNER_LIMIT`.
    StorageFull,
    /// `owner` or `actor` is empty, exceeds 64 bytes, or contains invalid characters.
    OwnerActorInvalid,
    /// A pending or accepted submission prevents this operation.
    SubmissionLocked,
    /// The revision, request, or acceptance evidence does not match current state.
    SubmissionConflict,
    /// Invitation slot is outside the bounded 0..10 range.
    InvitationSlotInvalid,
    /// State directory already held by another process.
    StateDirInUse,
    /// Filesystem or random-source failure.
    Io(String),
}

impl fmt::Display for DraftError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidId => f.write_str("invalid draft id"),
            Self::NotFound => f.write_str("draft not found"),
            Self::PdfTooLarge => f.write_str("draft PDF exceeds 10 MiB"),
            Self::PackageTooLarge => f.write_str("draft package exceeds 16 MiB"),
            Self::BadKey(why) => write!(f, "draft key: {why}"),
            Self::Corrupt => f.write_str("draft record is corrupt"),
            Self::RecordTooLarge => f.write_str("encrypted draft record exceeds maximum allowed size"),
            Self::StorageFull => f.write_str("draft storage of this owner is full"),
            Self::OwnerActorInvalid => f.write_str("owner or actor is empty, too long, or contains invalid characters"),
            Self::SubmissionLocked => f.write_str("draft has a pending or accepted submission"),
            Self::SubmissionConflict => f.write_str("draft revision or submission does not match"),
            Self::InvitationSlotInvalid => f.write_str("invalid invitation slot"),
            Self::StateDirInUse => f.write_str("sign state directory already in use"),
            Self::Io(e) => write!(f, "draft store I/O: {e}"),
        }
    }
}

impl std::error::Error for DraftError {}

impl From<StoreError> for DraftError {
    fn from(e: StoreError) -> Self {
        match e {
            StoreError::InvalidId => Self::InvalidId,
            StoreError::NotFound => Self::NotFound,
            StoreError::BadKey(why) => Self::BadKey(why),
            StoreError::Corrupt => Self::Corrupt,
            StoreError::TooLarge => Self::RecordTooLarge,
            StoreError::InUse => Self::StateDirInUse,
            StoreError::Io(e) => Self::Io(e),
        }
    }
}

/// Full draft, including the PDF. Only returned by `read`.
// No Clone: Draft includes the PDF and must not be duplicated accidentally.
#[derive(PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Draft {
    pub id: String,
    pub owner: String,
    pub last_actor: String,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub saved_at: chrono::DateTime<chrono::Utc>,
    /// Changes on each edit; empty only for records written by older versions.
    #[serde(default)]
    pub revision: String,
    #[serde(default)]
    pub submission: Option<Submission>,
    /// Opaque package; canonical validation belongs to the caller (ticket 05).
    pub package: serde_json::Value,
    #[serde(with = "pdf_base64")]
    pub pdf: Zeroizing<Vec<u8>>,
}

impl fmt::Debug for Draft {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Draft")
            .field("id", &self.id)
            .field("owner", &self.owner)
            .field("last_actor", &self.last_actor)
            .field("created_at", &self.created_at)
            .field("saved_at", &self.saved_at)
            .field("pdf", &format_args!("<{} bytes>", self.pdf.len()))
            .finish_non_exhaustive()
    }
}

/// Keeps the PDF compact inside the encrypted JSON (base64, not a number array).
mod pdf_base64 {
    use base64::Engine as _;
    pub fn serialize<S: serde::Serializer>(v: &[u8], s: S) -> Result<S::Ok, S::Error> {
        // Zeroizing<String> wipes the base64 text from the heap before the serializer returns.
        let b64 = zeroize::Zeroizing::new(base64::engine::general_purpose::STANDARD.encode(v));
        s.serialize_str(&b64)
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<zeroize::Zeroizing<Vec<u8>>, D::Error> {
        use serde::de::Error as _;
        let s = zeroize::Zeroizing::new(<String as serde::Deserialize>::deserialize(d)?);
        base64::engine::general_purpose::STANDARD.decode(s.as_bytes()).map(zeroize::Zeroizing::new).map_err(D::Error::custom)
    }
}

/// Only these fields are retained from a submission; no upstream response or links.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Submission {
    pub request_id: String,
    pub revision: String,
    pub body_hash: [u8; 32],
    pub status: SubmissionStatus,
    /// Only the two recognized PDF refusal reasons. Older records omit this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pdf_rejection: Option<PdfRejection>,
    /// Legacy slot-indexed markers; read-only for old records, rebuilt from `ledger` on read.
    #[serde(default, skip_serializing)]
    pub invitations: [Option<InvitationStatus>; 10],
    #[serde(default)]
    pub ledger: Vec<LedgerEntry>,
    #[serde(default)]
    pub closed_at: Option<chrono::DateTime<chrono::Utc>>,
    #[serde(default)]
    pub snapshot: Option<SendSnapshot>,
    #[serde(default)]
    pub signer_progress: Vec<SignerProgress>,
    #[serde(default)]
    pub last_checked_at: Option<chrono::DateTime<chrono::Utc>>,
    /// Why the background work cannot go on; cleared when the cause is gone.
    #[serde(default)]
    pub fault: Option<PollFault>,
    /// Filing attempts that failed in a row.
    #[serde(default)]
    pub filing_failures: u8,
    /// Filed, and the background work has not yet tried every completed copy. Set in the
    /// same write as `Filed`, so a stop loses no copy. A request filed by an older version
    /// does not have it, so it never sends mail by itself.
    #[serde(default)]
    pub copies_pending: bool,
    /// A terminal notice still needs its first delivery attempt.
    #[serde(default)]
    pub owner_notice_pending: bool,
    /// Filed, and the Sign service has not yet accepted that it can delete its copy.
    #[serde(default)]
    pub confirm_pending: bool,
    /// Confirmations in a row that found a saved file damaged or different from the service's.
    #[serde(default)]
    pub confirm_failures: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PollFault {
    /// The hosted recipient list differs from the Send snapshot. Nothing is sent or filed.
    RecipientsMismatch,
    /// Signed, but the record could not be filed several times in a row.
    FilingFailed,
    /// Signed, but the service erased the documents before this server had them all.
    HostedErased,
    /// Filed, but the saved signed file and the service's file differ several times in a row.
    CopyDiffers,
}

/// One failed attempt can be a short outage; this many in a row is a fault.
const FILING_FAILURES_SHOWN: u8 = 3;

impl Submission {
    fn needs_polling(&self) -> bool {
        match self.status {
            SubmissionStatus::OutcomeUnknown | SubmissionStatus::Accepted | SubmissionStatus::InProgress => true,
            SubmissionStatus::Completed => self.fault != Some(PollFault::HostedErased),
            SubmissionStatus::Filed => self.copies_pending || self.confirm_pending,
            SubmissionStatus::Declined | SubmissionStatus::Expired | SubmissionStatus::Cancelled => self.owner_notice_pending,
            _ => false,
        }
    }

    /// The people of a filed request whose completed copy is not confirmed, and will not be
    /// sent again by the background work. A copy with no result may have gone out.
    pub fn unsent_copies(&self) -> Vec<CopyTarget<'_>> {
        let Some(snapshot) = self.snapshot.as_ref().filter(|_| self.status == SubmissionStatus::Filed) else { return Vec::new() };
        let unsent = |t: &CopyTarget<'_>| match self.completed_copy(t.slot).map(|e| e.outcome) {
            Some(Some(LedgerOutcome::Accepted)) => false,
            Some(Some(LedgerOutcome::Failed | LedgerOutcome::Uncertain | LedgerOutcome::Incomplete)) => true,
            Some(None) | None => !self.copies_pending,
        };
        snapshot.copy_targets().into_iter().filter(unsent).collect()
    }

    pub fn completed_copy(&self, slot: LedgerSlot) -> Option<&LedgerEntry> {
        self.ledger.iter().find(|e| e.kind == LedgerKind::CompletedCopy && e.slot == slot)
    }

    /// The name for the owner notice of a closed request: the signer who declined, or whose link expired.
    pub fn closing_signer(&self) -> &str {
        let signers = self.snapshot.as_ref().map_or(&[][..], |s| &s.signers);
        let state = match self.status {
            SubmissionStatus::Declined => SignerState::Declined,
            SubmissionStatus::Expired => SignerState::Expired,
            // No signer closes a cancelled request.
            _ => return signers.first().map_or("A signer", |s| &s.name),
        };
        let closing = self.signer_progress.iter().find(|p| p.state == state);
        closing.and_then(|p| signers.get(usize::from(p.slot))).map_or("A signer", |s| &s.name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SendSnapshot {
    pub owner_name: String,
    pub owner_mailbox: String,
    pub sender_user_id: String,
    pub sender_name: String,
    pub sender_mailbox: String,
    /// The document title: the filed record, completed copies and owner notices use it.
    pub title: String,
    /// The firm name at Send, for completed copies. Empty when the firm has none, or when an
    /// older version sent the request.
    #[serde(default)]
    pub firm_name: String,
    pub invitation_subject: String,
    pub invitation_message: String,
    pub signing_order: String,
    pub signers: Vec<SnapshotSigner>,
}

/// One person who gets a completed copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CopyTarget<'a> {
    pub slot: LedgerSlot,
    pub name: &'a str,
    pub mailbox: &'a str,
}

impl SendSnapshot {
    pub fn sender_copy_slot(&self) -> LedgerSlot {
        if self.sender_mailbox.eq_ignore_ascii_case(&self.owner_mailbox) { LedgerSlot::Owner } else { LedgerSlot::Sender }
    }

    /// Each signer gets a copy, and the sender gets the staff record.
    pub fn copy_targets(&self) -> Vec<CopyTarget<'_>> {
        let target = |slot, name, mailbox| CopyTarget { slot, name, mailbox };
        let mut targets: Vec<_> = self.signers.iter().enumerate().map(|(i, s)| target(LedgerSlot::Index(i as u8), &s.name, &s.mailbox)).collect();
        targets.push(target(self.sender_copy_slot(), &self.sender_name, &self.sender_mailbox));
        targets
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SnapshotSigner {
    pub name: String,
    pub mailbox: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SignerProgress {
    pub slot: u8,
    pub state: SignerState,
    pub signed_at: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignerState {
    Waiting,
    Pending,
    Signed,
    Declined,
    Expired,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LedgerEntry {
    pub kind: LedgerKind,
    pub slot: LedgerSlot,
    pub reserved_at: chrono::DateTime<chrono::Utc>,
    pub attempts: u32,
    pub outcome: Option<LedgerOutcome>,
    pub finished_at: Option<chrono::DateTime<chrono::Utc>>,
}

impl LedgerEntry {
    /// The background work tries a refused message again after 5, 15 and 60 minutes, then stops.
    /// An uncertain message may have gone out, so only a person may repeat it.
    pub fn retry_due(&self, now: chrono::DateTime<chrono::Utc>) -> bool {
        let wait = match self.attempts {
            1 => 5,
            2 => 15,
            3 => 60,
            _ => return false,
        };
        self.outcome == Some(LedgerOutcome::Failed) && self.finished_at.is_some_and(|t| t + chrono::Duration::minutes(wait) <= now)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LedgerKind {
    Invitation,
    CompletedCopy,
    OwnerNotice,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LedgerSlot {
    Index(u8),
    Owner,
    Sender,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LedgerOutcome {
    Accepted,
    Failed,
    Uncertain,
    Incomplete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum InvitationStatus {
    Uncertain,
    Accepted,
    Failed,
}

/// Only definitive MTA results may be finished; timeouts must stay uncertain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvitationOutcome {
    Accepted,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SubmissionStatus {
    OutcomeUnknown,
    NotSent,
    Rejected,
    Accepted,
    InProgress,
    Completed,
    Filed,
    Declined,
    Expired,
    Cancelled,
}

/// Only use these outcomes after the caller has validated authoritative evidence.
/// A missing upstream record is not evidence of NotSent.
#[derive(Debug)]
pub enum SubmissionOutcome {
    NotSent,
    Rejected(Option<PdfRejection>),
    Accepted { request_id: String, body_hash: [u8; 32] },
}

/// The body is returned only once, after the reservation has been durably written.
/// Never log it or call the builder to send it: the caller posts only after success.
pub struct SubmissionStart {
    pub submission: Submission,
    pub body: Zeroizing<Vec<u8>>,
}

impl fmt::Debug for SubmissionStart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SubmissionStart").field("submission", &self.submission).finish_non_exhaustive()
    }
}

/// Draft metadata without the PDF, for listings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftSummary {
    pub id: String,
    pub owner: String,
    pub last_actor: String,
    pub saved_at: chrono::DateTime<chrono::Utc>,
    pub revision: String,
    pub submission: Option<Submission>,
    /// The request title the person entered; `None` when the package has none.
    pub title: Option<String>,
    /// Size of the encrypted record.
    pub stored_bytes: u64,
}

/// Draft store rooted at a state directory. Clock is injectable for tests.
// Debug intentionally omits the cipher key and lock file.
pub struct DraftStore {
    dir: PathBuf,
    state_dir: PathBuf,
    cipher: Cipher,
    clock: fn() -> chrono::DateTime<chrono::Utc>,
    /// Exclusive advisory lock on `<state_dir>/lock`. Held for store lifetime.
    _lock: StateLock,
    /// Serialises mutations: create, save, delete, sweep check-then-remove.
    mu: Mutex<()>,
    /// What `list` shows, by draft ID. Taken only for a moment, never during file access.
    index: Mutex<BTreeMap<String, DraftSummary>>,
}

impl fmt::Debug for DraftStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DraftStore").field("dir", &self.dir).finish_non_exhaustive()
    }
}

impl DraftStore {
    /// Opens (creating if needed) the store, acquires the state-dir lock,
    /// loads or creates the key, cleans up leftover temps, and sweeps expired drafts.
    pub fn open(state_dir: &Path) -> Result<Self, DraftError> {
        Self::open_with_clock(state_dir, system_now)
    }

    /// As `open`, with an injected clock (tests).
    pub fn open_with_clock(state_dir: &Path, clock: fn() -> chrono::DateTime<chrono::Utc>) -> Result<Self, DraftError> {
        // Create state_dir and drafts/ at 0700; refuse if any g/o bits are set.
        ensure_private_dir(state_dir)?;
        let drafts_dir = state_dir.join(DRAFTS_DIR);
        ensure_private_dir(&drafts_dir)?;

        // Acquire exclusive advisory lock (non-blocking). Held for store lifetime.
        let lock = acquire_state_lock(state_dir)?;

        // Key: load or create under the state-dir file lock.
        let key = load_or_create_key(&state_dir.join(KEY_FILE), state_dir)?;
        let cipher = Cipher::new(&key);

        let store =
            Self { dir: drafts_dir, state_dir: state_dir.to_owned(), cipher, clock, _lock: lock, mu: Mutex::new(()), index: Mutex::default() };

        // Clean up leftover temp files from previous crashed writes.
        remove_leftovers(&store.state_dir, ".tmp-key-")?;
        remove_leftovers(&store.dir, ".tmp-")?;
        store.sweep_expired()?;
        Ok(store)
    }

    /// Creates a draft owned by `owner`, last touched by `actor`.
    pub fn create(&self, owner: &str, actor: &str, pdf: Vec<u8>, package: serde_json::Value) -> Result<Draft, DraftError> {
        // Wrap immediately so the buffer is wiped on any early return.
        let pdf = Zeroizing::new(pdf);
        validate_principal(owner)?;
        validate_principal(actor)?;
        check_limits(&pdf, &package)?;
        let _guard = self.lock();
        if self.list(&[owner])?.iter().map(|d| d.stored_bytes).sum::<u64>() >= OWNER_LIMIT {
            return Err(DraftError::StorageFull);
        }
        let id = new_id()?;
        let now = (self.clock)();
        let draft = Draft {
            id,
            owner: owner.to_owned(),
            last_actor: actor.to_owned(),
            created_at: now,
            saved_at: now,
            revision: new_id()?,
            submission: None,
            package,
            pdf,
        };
        self.write(&draft)?;
        Ok(draft)
    }

    /// Replaces the PDF and package of a live draft and records `actor` as last actor.
    /// Returns `NotFound` if the draft is absent or expired — never recreates it.
    pub fn save(&self, id: &str, actor: &str, pdf: Vec<u8>, package: serde_json::Value) -> Result<Draft, DraftError> {
        self.save_inner(id, actor, None, pdf, package)
    }

    /// Optimistic save for browser edits; caller must separately authorize actor access.
    pub fn save_if_revision(&self, id: &str, actor: &str, revision: &str, pdf: Vec<u8>, package: serde_json::Value) -> Result<Draft, DraftError> {
        self.save_inner(id, actor, Some(revision), pdf, package)
    }

    fn save_inner(&self, id: &str, actor: &str, revision: Option<&str>, pdf: Vec<u8>, package: serde_json::Value) -> Result<Draft, DraftError> {
        let pdf = Zeroizing::new(pdf);
        check_id(id)?;
        validate_principal(actor)?;
        check_limits(&pdf, &package)?;
        let _guard = self.lock();
        let mut draft = self.read_raw_locked(id)?;
        if self.is_expired(&draft) {
            return Err(DraftError::NotFound);
        }
        ensure_editable(&draft)?;
        if revision.is_some_and(|r| r != draft.revision) {
            return Err(DraftError::SubmissionConflict);
        }
        draft.last_actor = actor.to_owned();
        draft.saved_at = (self.clock)();
        draft.revision = new_id()?;
        draft.submission = None;
        draft.pdf = pdf;
        draft.package = package;
        self.write(&draft)?;
        Ok(draft)
    }

    /// Allocate a submission ID before asking Auth to admit the operation. No record is written.
    pub fn new_submission_id() -> Result<String, DraftError> {
        Ok(new_id()?)
    }

    /// Reserve one explicit send of a specific revision. The builder must only
    /// construct bytes, never perform I/O or send; it runs under the store lock.
    /// A failure after rename may leave a reservation even when this returns an error;
    /// callers must recover by status and must never post on an error.
    pub fn start_submission<F>(&self, id: &str, owner: &str, revision: &str, build: F) -> Result<SubmissionStart, DraftError>
    where
        F: FnOnce(&str, &Draft) -> Result<Vec<u8>, DraftError>,
    {
        self.start_submission_for(id, owner, revision, Self::new_submission_id()?, build)
    }

    /// Reserve the exact ID that was admitted. Only a successful reservation permits a POST.
    pub fn start_submission_for<F>(&self, id: &str, owner: &str, revision: &str, request_id: String, build: F) -> Result<SubmissionStart, DraftError>
    where
        F: FnOnce(&str, &Draft) -> Result<Vec<u8>, DraftError>,
    {
        check_id(id)?;
        check_id(&request_id)?;
        validate_principal(owner)?;
        let _guard = self.lock();
        let mut draft = self.owned_live(id, owner)?;
        ensure_editable(&draft)?;
        // A rejected request needs an explicit edit before a corrected attempt.
        if draft.submission.as_ref().is_some_and(|s| s.status == SubmissionStatus::Rejected) {
            return Err(DraftError::SubmissionConflict);
        }
        if revision != draft.revision || draft.submission.as_ref().is_some_and(|s| s.request_id == request_id) {
            return Err(DraftError::SubmissionConflict);
        }
        let body = Zeroizing::new(build(&request_id, &draft)?);
        let submission = Submission {
            request_id,
            revision: draft.revision.clone(),
            body_hash: Sha256::digest(&*body).into(),
            status: SubmissionStatus::OutcomeUnknown,
            pdf_rejection: None,
            invitations: [None; 10],
            ledger: Vec::new(),
            closed_at: None,
            snapshot: None,
            signer_progress: Vec::new(),
            last_checked_at: None,
            fault: None,
            filing_failures: 0,
            copies_pending: false,
            owner_notice_pending: false,
            confirm_pending: false,
            confirm_failures: 0,
        };
        draft.submission = Some(submission.clone());
        draft.saved_at = (self.clock)();
        self.write(&draft)?;
        Ok(SubmissionStart { submission, body })
    }

    /// Read-only recovery: absence upstream must leave OutcomeUnknown unchanged.
    pub fn submission(&self, id: &str, owner: &str) -> Result<Option<Submission>, DraftError> {
        check_id(id)?;
        validate_principal(owner)?;
        Ok(self.owned_live(id, owner)?.submission)
    }

    /// Record caller-validated evidence for the current pending request only.
    pub fn resolve_submission(&self, id: &str, owner: &str, request_id: &str, outcome: SubmissionOutcome) -> Result<(), DraftError> {
        check_id(id)?;
        validate_principal(owner)?;
        let _guard = self.lock();
        let mut draft = self.owned_live(id, owner)?;
        let submission = draft.submission.as_mut().ok_or(DraftError::SubmissionConflict)?;
        if submission.request_id != request_id || submission.status != SubmissionStatus::OutcomeUnknown {
            return Err(DraftError::SubmissionConflict);
        }
        submission.status = match outcome {
            SubmissionOutcome::NotSent => SubmissionStatus::NotSent,
            SubmissionOutcome::Rejected(reason) => {
                submission.pdf_rejection = reason;
                SubmissionStatus::Rejected
            }
            SubmissionOutcome::Accepted { request_id, body_hash } => {
                if submission.request_id != request_id || submission.body_hash != body_hash {
                    return Err(DraftError::SubmissionConflict);
                }
                draft.pdf.zeroize();
                SubmissionStatus::Accepted
            }
        };
        draft.saved_at = (self.clock)();
        self.write(&draft)
    }

    pub fn set_submission_snapshot(&self, id: &str, owner: &str, request_id: &str, snapshot: SendSnapshot) -> Result<(), DraftError> {
        check_id(id)?;
        validate_principal(owner)?;
        let _guard = self.lock();
        let mut draft = self.owned_live(id, owner)?;
        let submission = draft.submission.as_mut().ok_or(DraftError::SubmissionConflict)?;
        if submission.request_id != request_id || !matches!(submission.status, SubmissionStatus::OutcomeUnknown | SubmissionStatus::Accepted) {
            return Err(DraftError::SubmissionConflict);
        }
        submission.snapshot = Some(snapshot);
        draft.saved_at = (self.clock)();
        self.write(&draft)
    }

    /// A check whose recipient list matched the Send snapshot.
    pub fn update_signer_progress(
        &self,
        id: &str,
        owner: &str,
        request_id: &str,
        progress: Vec<SignerProgress>,
        checked_at: chrono::DateTime<chrono::Utc>,
    ) -> Result<(), DraftError> {
        self.poll_result(id, owner, request_id, |sub| {
            sub.signer_progress = progress;
            sub.last_checked_at = Some(checked_at);
            sub.fault = None;
        })
    }

    /// A check whose recipient list did not match. The signer progress stays as it was.
    pub fn record_recipient_mismatch(
        &self,
        id: &str,
        owner: &str,
        request_id: &str,
        checked_at: chrono::DateTime<chrono::Utc>,
    ) -> Result<(), DraftError> {
        self.poll_result(id, owner, request_id, |sub| {
            sub.last_checked_at = Some(checked_at);
            sub.fault = Some(PollFault::RecipientsMismatch);
        })
    }

    /// An attempt to file the signed record that did not finish. `mark_filed` clears it.
    pub fn record_filing_failure(&self, id: &str, owner: &str, request_id: &str) -> Result<(), DraftError> {
        self.poll_result(id, owner, request_id, |sub| {
            sub.filing_failures = sub.filing_failures.saturating_add(1);
            if sub.filing_failures >= FILING_FAILURES_SHOWN {
                sub.fault = Some(PollFault::FilingFailed);
            }
        })
    }

    /// The background work has tried every completed copy that it can.
    pub fn finish_copies(&self, id: &str, owner: &str, request_id: &str) -> Result<(), DraftError> {
        self.poll_result(id, owner, request_id, |sub| sub.copies_pending = false)
    }

    /// No confirmation is left to send: the service accepted it or the local record is gone.
    pub fn finish_confirmation(&self, id: &str, owner: &str, request_id: &str) -> Result<(), DraftError> {
        self.poll_result(id, owner, request_id, |sub| {
            sub.confirm_pending = false;
            sub.confirm_failures = 0;
            sub.fault = None;
        })
    }

    /// A confirmation that could not be sent or was refused because the files do not agree.
    pub fn record_confirmation_failure(&self, id: &str, owner: &str, request_id: &str) -> Result<(), DraftError> {
        self.poll_result(id, owner, request_id, |sub| {
            sub.confirm_failures = sub.confirm_failures.saturating_add(1);
            if sub.confirm_failures >= FILING_FAILURES_SHOWN {
                sub.fault = Some(PollFault::CopyDiffers);
            }
        })
    }

    /// The service no longer has the documents, so no later check can file them.
    pub fn record_hosted_erased(&self, id: &str, owner: &str, request_id: &str) -> Result<(), DraftError> {
        self.poll_result(id, owner, request_id, |sub| sub.fault = Some(PollFault::HostedErased))
    }

    fn poll_result(&self, id: &str, owner: &str, request_id: &str, f: impl FnOnce(&mut Submission)) -> Result<(), DraftError> {
        check_id(id)?;
        validate_principal(owner)?;
        let _guard = self.lock();
        let mut draft = self.owned_live(id, owner)?;
        let submission = draft.submission.as_mut().ok_or(DraftError::SubmissionConflict)?;
        if submission.request_id != request_id {
            return Err(DraftError::SubmissionConflict);
        }
        f(submission);
        draft.saved_at = (self.clock)();
        self.write(&draft)
    }

    pub fn reserve_ledger_entry(&self, id: &str, owner: &str, request_id: &str, kind: LedgerKind, slot: LedgerSlot) -> Result<(), DraftError> {
        self.ledger_mut(id, owner, request_id, slot, |sub, now| {
            if sub.ledger.iter().any(|e| e.kind == kind && e.slot == slot) {
                return Err(DraftError::SubmissionConflict);
            }
            sub.ledger.push(LedgerEntry { kind, slot, reserved_at: now, attempts: 1, outcome: None, finished_at: None });
            if kind == LedgerKind::OwnerNotice {
                sub.owner_notice_pending = false;
            }
            Ok(())
        })
    }

    pub fn finish_ledger_entry(
        &self,
        id: &str,
        owner: &str,
        request_id: &str,
        kind: LedgerKind,
        slot: LedgerSlot,
        outcome: LedgerOutcome,
    ) -> Result<(), DraftError> {
        self.ledger_mut(id, owner, request_id, slot, |sub, now| {
            let entry = sub.ledger.iter_mut().find(|e| e.kind == kind && e.slot == slot).ok_or(DraftError::SubmissionConflict)?;
            if entry.outcome.is_some() {
                return Err(DraftError::SubmissionConflict);
            }
            entry.outcome = Some(outcome);
            entry.finished_at = Some(now);
            Ok(())
        })
    }

    /// Starts another attempt on an existing entry; the result is empty until it finishes.
    /// A refused message may start again. Any other message may have gone out, so it needs
    /// `confirmed`. An accepted invitation never starts again. Two callers cannot both start a
    /// refused message: the second one finds it without a result.
    pub fn retry_ledger_entry(
        &self,
        id: &str,
        owner: &str,
        request_id: &str,
        kind: LedgerKind,
        slot: LedgerSlot,
        confirmed: bool,
    ) -> Result<(), DraftError> {
        self.ledger_mut(id, owner, request_id, slot, |sub, now| {
            let entry = sub.ledger.iter_mut().find(|e| e.kind == kind && e.slot == slot).ok_or(DraftError::SubmissionConflict)?;
            let refused = entry.outcome == Some(LedgerOutcome::Failed);
            let accepted_invitation = kind == LedgerKind::Invitation && entry.outcome == Some(LedgerOutcome::Accepted);
            if accepted_invitation || !(refused || confirmed) {
                return Err(DraftError::SubmissionConflict);
            }
            entry.attempts = entry.attempts.saturating_add(1);
            entry.reserved_at = now;
            entry.outcome = None;
            entry.finished_at = None;
            Ok(())
        })
    }

    fn ledger_mut<F: FnOnce(&mut Submission, chrono::DateTime<chrono::Utc>) -> Result<(), DraftError>>(
        &self,
        id: &str,
        owner: &str,
        request_id: &str,
        slot: LedgerSlot,
        f: F,
    ) -> Result<(), DraftError> {
        check_id(id)?;
        validate_principal(owner)?;
        if matches!(slot, LedgerSlot::Index(i) if i >= 10) {
            return Err(DraftError::InvitationSlotInvalid);
        }
        let _guard = self.lock();
        let mut draft = self.owned_live(id, owner)?;
        let submission = draft.submission.as_mut().ok_or(DraftError::SubmissionConflict)?;
        if submission.request_id != request_id
            || matches!(submission.status, SubmissionStatus::OutcomeUnknown | SubmissionStatus::NotSent | SubmissionStatus::Rejected)
        {
            return Err(DraftError::SubmissionConflict);
        }
        let now = (self.clock)();
        f(submission, now)?;
        draft.saved_at = now;
        self.write(&draft)
    }

    pub fn reserve_invitation(&self, id: &str, owner: &str, request_id: &str, slot: u8) -> Result<(), DraftError> {
        if slot >= 10 {
            return Err(DraftError::InvitationSlotInvalid);
        }
        self.reserve_ledger_entry(id, owner, request_id, LedgerKind::Invitation, LedgerSlot::Index(slot))
    }

    pub fn finish_invitation(&self, id: &str, owner: &str, request_id: &str, slot: u8, outcome: InvitationOutcome) -> Result<(), DraftError> {
        if slot >= 10 {
            return Err(DraftError::InvitationSlotInvalid);
        }
        let outcome = match outcome {
            InvitationOutcome::Accepted => LedgerOutcome::Accepted,
            InvitationOutcome::Failed => LedgerOutcome::Failed,
        };
        self.finish_ledger_entry(id, owner, request_id, LedgerKind::Invitation, LedgerSlot::Index(slot), outcome)
    }

    /// Directory for filed records.
    pub fn records_dir(&self) -> PathBuf {
        self.state_dir.join("records")
    }

    /// Encrypts `plain` with `aad` using this store's key.
    /// Format: `version(1) ‖ nonce(12) ‖ AES-256-GCM(plain)`.
    pub fn encrypt_record(&self, plain: &[u8], aad: &[u8]) -> Result<Vec<u8>, DraftError> {
        Ok(self.cipher.seal(plain, aad)?)
    }

    /// Decrypts a record file (`version ‖ nonce ‖ ciphertext`) with `aad`.
    pub fn decrypt_record(&self, blob: &[u8], aad: &[u8]) -> Result<Vec<u8>, DraftError> {
        Ok(std::mem::take(&mut *self.cipher.open(blob, aad)?))
    }

    /// IDs with background work: OutcomeUnknown, Accepted, InProgress, Completed, or Filed
    /// with completed copies still to send or a filing still to confirm.
    pub fn active_submissions(&self) -> Result<Vec<String>, DraftError> {
        Ok(self.index().values().filter(|d| d.submission.as_ref().is_some_and(Submission::needs_polling)).map(|d| d.id.clone()).collect())
    }

    fn transition(
        &self,
        id: &str,
        owner: &str,
        request_id: &str,
        from: &[SubmissionStatus],
        to: SubmissionStatus,
        closed: bool,
    ) -> Result<(), DraftError> {
        check_id(id)?;
        validate_principal(owner)?;
        let _guard = self.lock();
        let mut draft = self.owned_live(id, owner)?;
        let submission = draft.submission.as_mut().ok_or(DraftError::SubmissionConflict)?;
        if submission.request_id != request_id || !from.contains(&submission.status) {
            return Err(DraftError::SubmissionConflict);
        }
        submission.status = to;
        if to == SubmissionStatus::Filed {
            submission.fault = None;
            submission.filing_failures = 0;
            submission.copies_pending = true;
            submission.confirm_pending = true;
        }
        if closed {
            submission.closed_at = Some((self.clock)());
            submission.owner_notice_pending = true;
        }
        draft.saved_at = (self.clock)();
        self.write(&draft)
    }

    pub fn advance_to_in_progress(&self, id: &str, owner: &str, request_id: &str) -> Result<(), DraftError> {
        self.transition(id, owner, request_id, &[SubmissionStatus::Accepted], SubmissionStatus::InProgress, false)
    }

    pub fn advance_to_completed(&self, id: &str, owner: &str, request_id: &str) -> Result<(), DraftError> {
        self.transition(id, owner, request_id, &[SubmissionStatus::InProgress, SubmissionStatus::Accepted], SubmissionStatus::Completed, false)
    }

    pub fn close_submission(&self, id: &str, owner: &str, request_id: &str, status: SubmissionStatus) -> Result<(), DraftError> {
        debug_assert!(matches!(status, SubmissionStatus::Declined | SubmissionStatus::Expired | SubmissionStatus::Cancelled));
        self.transition(id, owner, request_id, &[SubmissionStatus::InProgress, SubmissionStatus::Accepted], status, true)
    }

    pub fn mark_filed(&self, id: &str, owner: &str, request_id: &str) -> Result<(), DraftError> {
        self.transition(id, owner, request_id, &[SubmissionStatus::Completed], SubmissionStatus::Filed, false)
    }

    fn owned_live(&self, id: &str, owner: &str) -> Result<Draft, DraftError> {
        let draft = self.read_raw_locked(id)?;
        if self.is_expired(&draft) || draft.owner != owner {
            return Err(DraftError::NotFound);
        }
        Ok(draft)
    }

    /// Reads a live draft including its PDF. Expired drafts are `NotFound`.
    /// Lock-free: safe to call concurrently.
    pub fn read(&self, id: &str) -> Result<Draft, DraftError> {
        check_id(id)?;
        let path = self.path(id);
        let draft = self.open_file_checked(&path, id)?;
        if self.is_expired(&draft) {
            return Err(DraftError::NotFound);
        }
        Ok(draft)
    }

    /// Lists live drafts whose owner is in `owners`, by ID. Reads no file.
    pub fn list(&self, owners: &[&str]) -> Result<Vec<DraftSummary>, DraftError> {
        Ok(self
            .index()
            .values()
            .filter(|d| owners.contains(&d.owner.as_str()) && !self.is_past(d.saved_at, d.submission.as_ref()))
            .cloned()
            .collect())
    }

    /// Deletes an editable draft; pending and accepted submissions are retained.
    pub fn delete(&self, id: &str) -> Result<(), DraftError> {
        self.delete_inner(id, None)
    }

    /// Owner-bound optimistic delete for browser requests.
    pub fn delete_if_revision(&self, id: &str, owner: &str, revision: &str) -> Result<(), DraftError> {
        validate_principal(owner)?;
        self.delete_inner(id, Some((owner, revision)))
    }

    fn delete_inner(&self, id: &str, expected: Option<(&str, &str)>) -> Result<(), DraftError> {
        check_id(id)?;
        let _guard = self.lock();
        let draft = self.read_raw_locked(id)?;
        if let Some((owner, revision)) = expected {
            if self.is_expired(&draft) || draft.owner != owner {
                return Err(DraftError::NotFound);
            }
            if draft.revision != revision {
                return Err(DraftError::SubmissionConflict);
            }
        }
        ensure_editable(&draft)?;
        match std::fs::remove_file(self.path(id)) {
            Ok(()) => {
                self.index().remove(id);
                Ok(sync_dir(&self.dir)?)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(DraftError::NotFound),
            Err(e) => Err(io(e)),
        }
    }

    /// Removes every draft whose `saved_at` is 30 days or more before now.
    pub fn sweep_expired(&self) -> Result<usize, DraftError> {
        let mut removed = 0;
        let entries: Vec<_> = std::fs::read_dir(&self.dir).map_err(io)?.collect::<Result<_, _>>().map_err(io)?;
        for entry in entries {
            let name = entry.file_name();
            let name_str = match name.to_str() {
                Some(n) => n,
                None => continue,
            };
            let stem = match name_str.strip_suffix(".bin") {
                Some(s) => s,
                None => continue,
            };
            if check_id(stem).is_err() {
                continue;
            }
            // Re-check expiry under the lock right before removal.
            let _guard = self.lock();
            let expired = self.reindex(stem)?.is_some_and(|d| should_sweep(&d, (self.clock)().timestamp()));
            if expired {
                match std::fs::remove_file(entry.path()) {
                    Ok(()) => removed += 1,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(io(e)),
                }
                self.index().remove(stem);
            }
            drop(_guard);
        }
        if removed > 0 {
            sync_dir(&self.dir)?;
        }
        Ok(removed)
    }

    // --- private ---

    fn path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.bin"))
    }

    fn is_expired(&self, d: &Draft) -> bool {
        self.is_past(d.saved_at, d.submission.as_ref())
    }

    fn is_past(&self, saved_at: chrono::DateTime<chrono::Utc>, submission: Option<&Submission>) -> bool {
        !submission.is_some_and(Submission::needs_polling) && (self.clock)().timestamp() - saved_at.timestamp() >= RETENTION_SECS
    }

    fn index(&self) -> MutexGuard<'_, BTreeMap<String, DraftSummary>> {
        self.index.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Makes the index agree with the file of one draft. Caller MUST hold `self.mu`.
    fn reindex(&self, id: &str) -> Result<Option<Draft>, DraftError> {
        match self.read_raw_locked(id) {
            Ok(draft) => {
                let bytes = std::fs::metadata(self.path(id)).map_err(io)?.len();
                self.index().insert(id.to_owned(), summary(&draft, bytes));
                Ok(Some(draft))
            }
            Err(e @ (DraftError::NotFound | DraftError::Corrupt | DraftError::RecordTooLarge)) => {
                self.index().remove(id);
                // Do NOT delete a corrupt or oversized record automatically.
                if e != DraftError::NotFound {
                    log::warn!("sign draft {id}: corrupt or oversized record, skipping");
                }
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    /// Acquires the mutation lock, recovering from a poison without panicking.
    fn lock(&self) -> MutexGuard<'_, ()> {
        self.mu.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Reads and decrypts a record without an expiry check.
    /// Caller MUST already hold `self.mu` for mutation-safe callers,
    /// or may call without it for read-only use in `read` (which is lock-free).
    fn read_raw_locked(&self, id: &str) -> Result<Draft, DraftError> {
        self.open_file_checked(&self.path(id), id)
    }

    /// Open, size-check, read, and decrypt one record from `path`.
    fn open_file_checked(&self, path: &Path, id: &str) -> Result<Draft, DraftError> {
        let blob = read_capped(path, MAX_RECORD)?;
        let draft = self.open_record(id, &blob)?;
        // Post-decrypt size check on decoded fields.
        if draft.pdf.len() > PDF_LIMIT {
            return Err(DraftError::Corrupt);
        }
        let pkg_len = serde_json::to_vec(&draft.package).map_err(|_| DraftError::Corrupt)?.len();
        if pkg_len > PACKAGE_LIMIT {
            return Err(DraftError::Corrupt);
        }
        Ok(draft)
    }

    fn write(&self, draft: &Draft) -> Result<(), DraftError> {
        let plain = Zeroizing::new(serde_json::to_vec(draft).map_err(|_| DraftError::Corrupt)?);
        // Reject records the normal read path cannot deserialize (for example, excessively nested packages).
        let stored = parse(&plain)?;
        let record = self.cipher.seal(&plain, draft.id.as_bytes())?;
        if record.len() > MAX_RECORD {
            // Refuse to write: a record this large would be unreadable on the next read.
            return Err(DraftError::RecordTooLarge);
        }
        if let Err(e) = atomic_write(&self.dir, &self.path(&draft.id), &record) {
            // The rename can succeed before the error, so ask the file.
            let _ = self.reindex(&draft.id);
            return Err(e.into());
        }
        self.index().insert(draft.id.clone(), summary(&stored, record.len() as u64));
        Ok(())
    }

    fn open_record(&self, id: &str, blob: &[u8]) -> Result<Draft, DraftError> {
        let plain = self.cipher.open(blob, id.as_bytes())?;
        let draft = parse(&plain)?;
        if draft.id != id {
            return Err(DraftError::Corrupt);
        }
        Ok(draft)
    }
}

// --- free functions ---

fn parse(plain: &[u8]) -> Result<Draft, DraftError> {
    let mut draft: Draft = serde_json::from_slice(plain).map_err(|_| DraftError::Corrupt)?;
    if let Some(sub) = &mut draft.submission {
        migrate_ledger(sub);
    }
    Ok(draft)
}

fn summary(draft: &Draft, stored_bytes: u64) -> DraftSummary {
    let title = draft.package.get("title").and_then(|title| title.as_str()).map(str::trim).filter(|title| !title.is_empty());
    DraftSummary {
        // The package is not validated here, and the summary stays in memory.
        title: title.map(|title| title.chars().take(TITLE_CHARS).collect()),
        id: draft.id.clone(),
        owner: draft.owner.clone(),
        last_actor: draft.last_actor.clone(),
        saved_at: draft.saved_at,
        revision: draft.revision.clone(),
        submission: draft.submission.clone(),
        stored_bytes,
    }
}

fn should_sweep(draft: &Draft, now: i64) -> bool {
    match &draft.submission {
        None => now - draft.saved_at.timestamp() >= RETENTION_SECS,
        Some(s) => match s.status {
            SubmissionStatus::NotSent | SubmissionStatus::Rejected => now - draft.saved_at.timestamp() >= RETENTION_SECS,
            SubmissionStatus::Declined | SubmissionStatus::Expired | SubmissionStatus::Cancelled => {
                !s.owner_notice_pending && s.closed_at.is_some_and(|c| now - c.timestamp() >= RETENTION_SECS)
            }
            SubmissionStatus::OutcomeUnknown
            | SubmissionStatus::Accepted
            | SubmissionStatus::InProgress
            | SubmissionStatus::Completed
            | SubmissionStatus::Filed => false,
        },
    }
}

fn migrate_ledger(sub: &mut Submission) {
    if sub.ledger.is_empty() && sub.invitations.iter().any(|v| v.is_some()) {
        let now = chrono::DateTime::from_timestamp(0, 0).unwrap_or_default();
        for (i, v) in sub.invitations.iter().enumerate() {
            if let Some(status) = v {
                let outcome = match status {
                    InvitationStatus::Uncertain => None,
                    InvitationStatus::Accepted => Some(LedgerOutcome::Accepted),
                    InvitationStatus::Failed => Some(LedgerOutcome::Failed),
                };
                sub.ledger.push(LedgerEntry {
                    kind: LedgerKind::Invitation,
                    slot: LedgerSlot::Index(u8::try_from(i).unwrap_or(0)),
                    reserved_at: now,
                    attempts: 1,
                    outcome,
                    finished_at: outcome.map(|_| now),
                });
            }
        }
    }
    // Rebuild legacy view from ledger so existing readers keep working.
    sub.invitations = [None; 10];
    for e in &sub.ledger {
        if e.kind == LedgerKind::Invitation
            && let LedgerSlot::Index(i) = e.slot
            && usize::from(i) < 10
        {
            sub.invitations[usize::from(i)] = Some(match e.outcome {
                None => InvitationStatus::Uncertain,
                Some(LedgerOutcome::Accepted) => InvitationStatus::Accepted,
                Some(LedgerOutcome::Failed | LedgerOutcome::Incomplete) => InvitationStatus::Failed,
                Some(LedgerOutcome::Uncertain) => InvitationStatus::Uncertain,
            });
        }
    }
}

/// Only a request that the service did not accept may change. A filed record has
/// the draft's ID, so a second Send of a filed request would overwrite that record.
fn ensure_editable(draft: &Draft) -> Result<(), DraftError> {
    if draft.submission.as_ref().is_some_and(|s| !matches!(s.status, SubmissionStatus::NotSent | SubmissionStatus::Rejected)) {
        Err(DraftError::SubmissionLocked)
    } else {
        Ok(())
    }
}

fn check_limits(pdf: &[u8], package: &serde_json::Value) -> Result<(), DraftError> {
    if pdf.len() > PDF_LIMIT {
        return Err(DraftError::PdfTooLarge);
    }
    let size = serde_json::to_vec(package).map_err(|_| DraftError::Corrupt)?.len();
    if size > PACKAGE_LIMIT {
        return Err(DraftError::PackageTooLarge);
    }
    Ok(())
}

/// Validates an `owner` or `actor` field: non-empty, ≤ 64 bytes, and only the
/// characters used by Auth user IDs (lowercase hex: 0–9, a–f).
/// Auth IDs are 32-char lowercase hex strings (`ids::random_id`); the same
/// character set is enforced here so that no field value can carry injection
/// payloads or exceed what a compact record needs.
fn validate_principal(s: &str) -> Result<(), DraftError> {
    if s.is_empty() || s.len() > 64 || !s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(DraftError::OwnerActorInvalid);
    }
    Ok(())
}

fn io(e: std::io::Error) -> DraftError {
    DraftError::Io(e.to_string())
}

fn system_now() -> chrono::DateTime<chrono::Utc> {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    chrono::DateTime::from_timestamp(i64::try_from(secs).unwrap_or(i64::MAX), 0).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    thread_local! { static NOW: Cell<i64> = const { Cell::new(1_800_000_000) }; }
    fn now() -> chrono::DateTime<chrono::Utc> {
        chrono::DateTime::from_timestamp(NOW.with(Cell::get), 0).unwrap()
    }
    fn set_now(t: i64) {
        NOW.with(|c| c.set(t));
    }
    fn draft_with(status: Option<SubmissionStatus>, closed_at: Option<chrono::DateTime<chrono::Utc>>) -> Draft {
        let t = now();
        Draft {
            id: "00000000000000000000000000000000".into(),
            owner: "a".into(),
            last_actor: "a".into(),
            created_at: t,
            saved_at: t,
            revision: "r".into(),
            submission: status.map(|status| Submission {
                request_id: "00000000000000000000000000000000".into(),
                revision: "r".into(),
                body_hash: [0; 32],
                status,
                pdf_rejection: None,
                invitations: [None; 10],
                ledger: Vec::new(),
                closed_at,
                snapshot: None,
                signer_progress: Vec::new(),
                last_checked_at: None,
                fault: None,
                filing_failures: 0,
                copies_pending: false,
                owner_notice_pending: false,
                confirm_pending: false,
                confirm_failures: 0,
            }),
            package: serde_json::json!({}),
            pdf: Zeroizing::new(Vec::new()),
        }
    }
    #[test]
    fn a_refused_message_is_due_after_5_15_and_60_minutes_then_never() {
        use super::{LedgerEntry, LedgerKind, LedgerOutcome, LedgerSlot};
        let at = chrono::DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        let entry = |attempts, outcome| LedgerEntry {
            kind: LedgerKind::Invitation,
            slot: LedgerSlot::Index(0),
            reserved_at: at,
            attempts,
            outcome,
            finished_at: Some(at),
        };
        let after = |seconds| at + chrono::Duration::seconds(seconds);
        for (attempts, minutes) in [(1, 5), (2, 15), (3, 60)] {
            let e = entry(attempts, Some(LedgerOutcome::Failed));
            assert!(!e.retry_due(after(minutes * 60 - 1)) && e.retry_due(after(minutes * 60)), "{attempts}");
        }
        assert!(!entry(4, Some(LedgerOutcome::Failed)).retry_due(after(1_000_000)));
        for outcome in [None, Some(LedgerOutcome::Uncertain), Some(LedgerOutcome::Accepted)] {
            assert!(!entry(1, outcome).retry_due(after(1_000_000)), "{outcome:?}");
        }
    }

    #[test]
    fn a_snapshot_from_before_the_firm_name_still_opens() {
        let old = serde_json::json!({
            "owner_name": "Owner", "owner_mailbox": "owner@example.test", "sender_user_id": "a", "sender_name": "Owner",
            "sender_mailbox": "owner@example.test", "title": "Title", "invitation_subject": "Subject",
            "invitation_message": "Message", "signing_order": "parallel", "signers": [],
        });
        assert_eq!(serde_json::from_value::<super::SendSnapshot>(old).unwrap().firm_name, "");
    }

    #[test]
    fn sweep_keeps_live_and_removes_old_unsent() {
        set_now(1_800_000_000);
        for st in [SubmissionStatus::OutcomeUnknown, SubmissionStatus::InProgress, SubmissionStatus::Completed, SubmissionStatus::Accepted] {
            assert!(!should_sweep(&draft_with(Some(st), None), 1_800_000_000 + 31 * 24 * 3600), "{st:?} must be kept");
        }
        assert!(should_sweep(&draft_with(None, None), 1_800_000_000 + 30 * 24 * 3600));
        assert!(!should_sweep(&draft_with(None, None), 1_800_000_000 + 29 * 24 * 3600));
        assert!(should_sweep(&draft_with(Some(SubmissionStatus::NotSent), None), 1_800_000_000 + 30 * 24 * 3600));
        let closed = chrono::DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        assert!(!should_sweep(&draft_with(Some(SubmissionStatus::Declined), Some(closed)), 1_800_000_000 + 29 * 24 * 3600));
        assert!(should_sweep(&draft_with(Some(SubmissionStatus::Declined), Some(closed)), 1_800_000_000 + 30 * 24 * 3600));
        assert!(!should_sweep(&draft_with(Some(SubmissionStatus::Expired), None), 1_800_000_000 + 99 * 24 * 3600));
    }
    #[test]
    fn old_invitations_array_reads_as_ledger() {
        let mut sub = draft_with(Some(SubmissionStatus::Accepted), None).submission.unwrap();
        sub.invitations[1] = Some(InvitationStatus::Accepted);
        sub.invitations[2] = Some(InvitationStatus::Uncertain);
        migrate_ledger(&mut sub);
        assert_eq!(sub.ledger.len(), 2);
        assert!(sub.ledger.iter().all(|e| e.kind == LedgerKind::Invitation));
        assert_eq!(sub.invitations[1], Some(InvitationStatus::Accepted));
    }
    #[test]
    fn reopened_store_keeps_outstanding_requests_past_the_draft_limit() {
        let dir = std::env::temp_dir().join(format!("linchpin-sweep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        set_now(1_800_000_000);
        let store = DraftStore::open_with_clock(&dir, now).unwrap();
        let d =
            store.create("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", b"%PDF".to_vec(), serde_json::json!({})).unwrap();
        let editable = store.create(&d.owner, &d.owner, b"%PDF".to_vec(), serde_json::json!({})).unwrap();
        let started = store.start_submission(&d.id, &d.owner, &d.revision, |_, _| Ok(vec![])).unwrap();
        drop(store);
        set_now(1_800_000_000 + 31 * 24 * 3600);
        let store = DraftStore::open_with_clock(&dir, now).unwrap();
        assert!(matches!(store.read(&editable.id), Err(DraftError::NotFound)));
        assert_eq!(store.active_submissions().unwrap(), vec![d.id.clone()]);
        let visible = store.list(&[&d.owner]).unwrap();
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].id, d.id);
        assert_eq!(store.submission(&d.id, &d.owner).unwrap().unwrap().request_id, started.submission.request_id);
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn full_owner_can_save_but_not_create() {
        let (dir, a, b) = (tempfile::tempdir().unwrap(), "a", "b");
        let store = DraftStore::open(&dir.path().join("sign")).unwrap();
        let create = |owner| store.create(owner, a, b"%PDF".to_vec(), serde_json::json!({}));
        let d = create(a).unwrap();
        store.index().get_mut(&d.id).unwrap().stored_bytes = OWNER_LIMIT;
        assert_eq!(create(a).unwrap_err(), DraftError::StorageFull);
        create(b).unwrap();
        store.save(&d.id, a, b"%PDF".to_vec(), serde_json::json!({})).unwrap();
        create(a).unwrap();
        store.index().get_mut(&d.id).unwrap().stored_bytes = OWNER_LIMIT;
        store.delete(&d.id).unwrap();
        create(a).unwrap();
    }

    #[test]
    fn list_is_rebuilt_from_the_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sign");
        let store = DraftStore::open(&path).unwrap();
        for owner in ["a", "a", "b"] {
            store.create(owner, owner, b"%PDF".to_vec(), serde_json::json!({ "title": " Lease " })).unwrap();
        }
        let before = store.list(&["a", "b"]).unwrap();
        assert!(before.len() == 3 && before[0].title.as_deref() == Some("Lease"));
        for d in &before {
            assert_eq!(d.stored_bytes, std::fs::metadata(store.path(&d.id)).unwrap().len());
        }
        drop(store);
        assert_eq!(DraftStore::open(&path).unwrap().list(&["a", "b"]).unwrap(), before);
    }
}
