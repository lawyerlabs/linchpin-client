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
//!
//! Drafts are not part of the backup (operator decision, ADR 0017 consequences).

use aes_gcm::Aes256Gcm;
use aes_gcm::aead::{Aead, KeyInit, Nonce, Payload};
use sha2::{Digest as _, Sha256};
use std::fmt;
use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use zeroize::{Zeroize as _, Zeroizing};

const VERSION: u8 = 1;
const NONCE_LEN: usize = 12;
pub(crate) const KEY_LEN: usize = 32;
const GCM_TAG_LEN: usize = 16;
const PDF_LIMIT: usize = 10 * 1024 * 1024;
const PACKAGE_LIMIT: usize = 16 * 1024 * 1024;
const RETENTION_SECS: i64 = 30 * 24 * 60 * 60;
const KEY_FILE: &str = "draft.key";
const LOCK_FILE: &str = "lock";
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
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SendSnapshot {
    pub owner_name: String,
    pub owner_mailbox: String,
    pub sender_user_id: String,
    pub sender_name: String,
    pub sender_mailbox: String,
    pub invitation_subject: String,
    pub invitation_message: String,
    pub signing_order: String,
    pub signers: Vec<SnapshotSigner>,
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
    Rejected,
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
}

/// Draft store rooted at a state directory. Clock is injectable for tests.
// Debug intentionally omits the cipher key and lock file.
pub struct DraftStore {
    dir: PathBuf,
    state_dir: PathBuf,
    cipher: Aes256Gcm,
    clock: fn() -> chrono::DateTime<chrono::Utc>,
    /// Exclusive advisory lock on `<state_dir>/lock`. Held for store lifetime.
    _lock_file: File,
    /// Serialises mutations: create, save, delete, sweep check-then-remove.
    mu: Mutex<()>,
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
        let lock_file = acquire_state_lock(state_dir)?;

        // Key: load or create under the state-dir file lock.
        let key = load_or_create_key(&state_dir.join(KEY_FILE), state_dir)?;
        let cipher = Aes256Gcm::new_from_slice(key.as_ref()).map_err(|_| DraftError::BadKey("length"))?;

        let store = Self { dir: drafts_dir, state_dir: state_dir.to_owned(), cipher, clock, _lock_file: lock_file, mu: Mutex::new(()) };

        // Clean up leftover temp files from previous crashed writes.
        store.clean_leftovers()?;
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
        new_id()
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
            invitations: [None; 10],
            ledger: Vec::new(),
            closed_at: None,
            snapshot: None,
            signer_progress: Vec::new(),
            last_checked_at: None,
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
            SubmissionOutcome::Rejected => SubmissionStatus::Rejected,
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

    pub fn update_signer_progress(
        &self,
        id: &str,
        owner: &str,
        request_id: &str,
        progress: Vec<SignerProgress>,
        checked_at: chrono::DateTime<chrono::Utc>,
    ) -> Result<(), DraftError> {
        check_id(id)?;
        validate_principal(owner)?;
        let _guard = self.lock();
        let mut draft = self.owned_live(id, owner)?;
        let submission = draft.submission.as_mut().ok_or(DraftError::SubmissionConflict)?;
        if submission.request_id != request_id {
            return Err(DraftError::SubmissionConflict);
        }
        submission.signer_progress = progress;
        submission.last_checked_at = Some(checked_at);
        draft.saved_at = (self.clock)();
        self.write(&draft)
    }

    pub fn reserve_ledger_entry(&self, id: &str, owner: &str, request_id: &str, kind: LedgerKind, slot: LedgerSlot) -> Result<(), DraftError> {
        self.ledger_mut(id, owner, request_id, slot, |sub, now| {
            if sub.ledger.iter().any(|e| e.kind == kind && e.slot == slot) {
                return Err(DraftError::SubmissionConflict);
            }
            sub.ledger.push(LedgerEntry { kind, slot, reserved_at: now, attempts: 1, outcome: None, finished_at: None });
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

    pub fn increment_ledger_attempts(&self, id: &str, owner: &str, request_id: &str, kind: LedgerKind, slot: LedgerSlot) -> Result<(), DraftError> {
        self.ledger_mut(id, owner, request_id, slot, |sub, _now| {
            let entry = sub.ledger.iter_mut().find(|e| e.kind == kind && e.slot == slot).ok_or(DraftError::SubmissionConflict)?;
            if entry.outcome.is_some() {
                return Err(DraftError::SubmissionConflict);
            }
            entry.attempts = entry.attempts.saturating_add(1);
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
        let mut nonce = [0u8; NONCE_LEN];
        getrandom::fill(&mut nonce).map_err(|e| DraftError::Io(format!("getrandom: {e}")))?;
        let sealed = self
            .cipher
            .encrypt(&Nonce::<Aes256Gcm>::from(nonce), Payload { msg: plain, aad })
            .map_err(|_| DraftError::Io("encrypt failed".to_owned()))?;
        let mut record = Vec::with_capacity(1 + NONCE_LEN + sealed.len());
        record.push(VERSION);
        record.extend_from_slice(&nonce);
        record.extend_from_slice(&sealed);
        Ok(record)
    }

    /// Decrypts a record file (`version ‖ nonce ‖ ciphertext`) with `aad`.
    pub fn decrypt_record(&self, blob: &[u8], aad: &[u8]) -> Result<Vec<u8>, DraftError> {
        let (&version, rest) = blob.split_first().ok_or(DraftError::Corrupt)?;
        if version != VERSION || rest.len() < NONCE_LEN + GCM_TAG_LEN {
            return Err(DraftError::Corrupt);
        }
        let (nonce, sealed) = rest.split_at(NONCE_LEN);
        self.cipher.decrypt(&Nonce::<Aes256Gcm>::from(nonce_arr(nonce)?), Payload { msg: sealed, aad }).map_err(|_| DraftError::Corrupt)
    }

    /// IDs with an active submission: OutcomeUnknown, Accepted, InProgress or Completed.
    pub fn active_submissions(&self) -> Result<Vec<String>, DraftError> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(&self.dir).map_err(io)? {
            let entry = entry.map_err(io)?;
            let file_name = entry.file_name();
            let stem = match file_name.to_str().and_then(|n| n.strip_suffix(".bin")) {
                Some(s) => s,
                None => continue,
            };
            if check_id(stem).is_err() {
                continue;
            }
            let draft = match self.read(stem) {
                Ok(d) => d,
                Err(DraftError::NotFound) | Err(DraftError::InvalidId) | Err(DraftError::Corrupt) | Err(DraftError::RecordTooLarge) => continue,
                Err(e) => return Err(e),
            };
            if matches!(
                draft.submission.as_ref().map(|s| s.status),
                Some(SubmissionStatus::OutcomeUnknown | SubmissionStatus::Accepted | SubmissionStatus::InProgress | SubmissionStatus::Completed)
            ) {
                out.push(stem.to_owned());
            }
        }
        out.sort();
        Ok(out)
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
        if closed {
            submission.closed_at = Some((self.clock)());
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

    /// Lists live drafts whose owner is in `owners`. No PDF is returned.
    pub fn list(&self, owners: &[&str]) -> Result<Vec<DraftSummary>, DraftError> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(&self.dir).map_err(io)? {
            let entry = entry.map_err(io)?;
            let name = entry.file_name();
            let name_str = match name.to_str() {
                Some(n) => n,
                None => continue,
            };
            // Skip non-.bin files and temp files.
            let stem = match name_str.strip_suffix(".bin") {
                Some(s) => s,
                None => continue,
            };
            // Skip invalid IDs (temp files, etc.) without an error.
            if check_id(stem).is_err() {
                continue;
            }
            let draft = match self.read(stem) {
                Ok(d) => d,
                // NotFound: expired or absent race — skip silently.
                Err(DraftError::NotFound) => continue,
                // Invalid ID: already filtered above, but keep for safety.
                Err(DraftError::InvalidId) => continue,
                // Corrupt or oversized: log and skip; do NOT delete automatically.
                Err(DraftError::Corrupt) | Err(DraftError::RecordTooLarge) => {
                    log::warn!("sign draft {stem}: corrupt or oversized record, skipping");
                    continue;
                }
                // Real I/O error: propagate.
                Err(e) => return Err(e),
            };
            if owners.contains(&draft.owner.as_str()) {
                out.push(DraftSummary {
                    id: draft.id,
                    owner: draft.owner,
                    last_actor: draft.last_actor,
                    saved_at: draft.saved_at,
                    revision: draft.revision,
                    submission: draft.submission,
                });
            }
        }
        out.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(out)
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
                sync_dir(&self.dir)?;
                Ok(())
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
            let expired = match self.read_raw_locked(stem) {
                Ok(d) => should_sweep(&d, (self.clock)().timestamp()),
                Err(DraftError::NotFound) => false,
                Err(DraftError::Corrupt) | Err(DraftError::RecordTooLarge) => false,
                Err(e) => return Err(e),
            };
            if expired {
                match std::fs::remove_file(entry.path()) {
                    Ok(()) => removed += 1,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(io(e)),
                }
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
        (self.clock)().timestamp() - d.saved_at.timestamp() >= RETENTION_SECS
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
        let mut f = match File::open(path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(DraftError::NotFound);
            }
            Err(e) => return Err(io(e)),
        };
        // Size-check the opened handle before reading.
        let len = f.metadata().map_err(io)?.len();
        if len > MAX_RECORD as u64 {
            return Err(DraftError::RecordTooLarge);
        }
        // Read with a cap: reject if we got more bytes than the limit.
        let mut buf = Vec::with_capacity(len.min(MAX_RECORD as u64 + 1) as usize);
        f.by_ref().take(MAX_RECORD as u64 + 1).read_to_end(&mut buf).map_err(io)?;
        if buf.len() > MAX_RECORD {
            return Err(DraftError::RecordTooLarge);
        }
        let blob = Zeroizing::new(buf);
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
        let _: Draft = serde_json::from_slice(&plain).map_err(|_| DraftError::Corrupt)?;
        let mut nonce = [0u8; NONCE_LEN];
        getrandom::fill(&mut nonce).map_err(|e| DraftError::Io(format!("getrandom: {e}")))?;
        let sealed = self
            .cipher
            .encrypt(&Nonce::<Aes256Gcm>::from(nonce), Payload { msg: &plain, aad: draft.id.as_bytes() })
            .map_err(|_| DraftError::Io("encrypt failed".to_owned()))?;
        let record_len = 1 + NONCE_LEN + sealed.len();
        if record_len > MAX_RECORD {
            // Refuse to write: a record this large would be unreadable on the next read.
            return Err(DraftError::RecordTooLarge);
        }
        let mut record = Zeroizing::new(Vec::with_capacity(record_len));
        record.push(VERSION);
        record.extend_from_slice(&nonce);
        record.extend_from_slice(&sealed);
        atomic_write(&self.dir, &self.path(&draft.id), &record)
    }

    fn open_record(&self, id: &str, blob: &[u8]) -> Result<Draft, DraftError> {
        let (&version, rest) = blob.split_first().ok_or(DraftError::Corrupt)?;
        if version != VERSION || rest.len() < NONCE_LEN + GCM_TAG_LEN {
            return Err(DraftError::Corrupt);
        }
        let (nonce, sealed) = rest.split_at(NONCE_LEN);
        let plain = Zeroizing::new(
            self.cipher
                .decrypt(&Nonce::<Aes256Gcm>::from(nonce_arr(nonce)?), Payload { msg: sealed, aad: id.as_bytes() })
                .map_err(|_| DraftError::Corrupt)?,
        );
        let mut draft: Draft = serde_json::from_slice(&plain).map_err(|_| DraftError::Corrupt)?;
        if let Some(sub) = &mut draft.submission {
            migrate_ledger(sub);
        }
        if draft.id != id {
            return Err(DraftError::Corrupt);
        }
        Ok(draft)
    }

    /// Removes leftover temp key files and temp draft files from crashed writes.
    /// Existing good data is left untouched.
    fn clean_leftovers(&self) -> Result<(), DraftError> {
        // Temp key files in state_dir.
        for entry in std::fs::read_dir(&self.state_dir).map_err(io)? {
            let entry = entry.map_err(io)?;
            let name = entry.file_name();
            if name.to_str().is_some_and(|n| n.starts_with(".tmp-key-")) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        // Temp draft files in drafts/.
        for entry in std::fs::read_dir(&self.dir).map_err(io)? {
            let entry = entry.map_err(io)?;
            let name = entry.file_name();
            if name.to_str().is_some_and(|n| n.starts_with(".tmp-")) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        Ok(())
    }
}

// --- free functions ---

fn should_sweep(draft: &Draft, now: i64) -> bool {
    match &draft.submission {
        None => now - draft.saved_at.timestamp() >= RETENTION_SECS,
        Some(s) => match s.status {
            SubmissionStatus::NotSent | SubmissionStatus::Rejected => now - draft.saved_at.timestamp() >= RETENTION_SECS,
            SubmissionStatus::Declined | SubmissionStatus::Expired | SubmissionStatus::Cancelled => {
                s.closed_at.is_some_and(|c| now - c.timestamp() >= RETENTION_SECS)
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
                Some(LedgerOutcome::Failed) => InvitationStatus::Failed,
                Some(LedgerOutcome::Uncertain) => InvitationStatus::Uncertain,
            });
        }
    }
}

fn ensure_editable(draft: &Draft) -> Result<(), DraftError> {
    if draft.submission.as_ref().is_some_and(|s| {
        matches!(s.status, SubmissionStatus::OutcomeUnknown | SubmissionStatus::Accepted | SubmissionStatus::InProgress | SubmissionStatus::Completed)
    }) {
        Err(DraftError::SubmissionLocked)
    } else {
        Ok(())
    }
}

fn nonce_arr(n: &[u8]) -> Result<[u8; NONCE_LEN], DraftError> {
    n.try_into().map_err(|_| DraftError::Corrupt)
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

/// Accepts only 32 lowercase hex characters, so an ID can never escape `drafts/`.
fn check_id(id: &str) -> Result<(), DraftError> {
    if id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) { Ok(()) } else { Err(DraftError::InvalidId) }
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

fn new_id() -> Result<String, DraftError> {
    let mut raw = [0u8; 16];
    getrandom::fill(&mut raw).map_err(|e| DraftError::Io(format!("getrandom: {e}")))?;
    Ok(raw.iter().map(|b| format!("{b:02x}")).collect())
}

/// Acquires exclusive advisory lock on `<state_dir>/lock` (non-blocking).
/// Returns the open `File` whose drop releases the lock.
fn acquire_state_lock(state_dir: &Path) -> Result<File, DraftError> {
    let lock_path = state_dir.join(LOCK_FILE);
    #[cfg(unix)]
    let f = {
        use std::os::unix::fs::OpenOptionsExt as _;
        std::fs::OpenOptions::new().write(true).create(true).truncate(false).mode(0o600).open(&lock_path).map_err(io)?
    };
    #[cfg(not(unix))]
    let f = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(&lock_path).map_err(io)?;

    match f.try_lock() {
        Ok(()) => Ok(f),
        Err(std::fs::TryLockError::WouldBlock) => Err(DraftError::StateDirInUse),
        Err(std::fs::TryLockError::Error(e)) => Err(io(e)),
    }
}

/// Creates `dir` at mode 0700 (Unix) if it does not exist, then verifies
/// no group or other bits are set. Refuses if any g/o permission bits are set.
pub(crate) fn ensure_private_dir(dir: &Path) -> Result<(), DraftError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        // Create the directory with mode 0700 if it does not exist.
        let mut builder = std::fs::DirBuilder::new();
        builder.mode(0o700);
        match builder.create(dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(io(e)),
        }
        // Check the existing directory has no g/o bits.
        use std::os::unix::fs::MetadataExt as _;
        let meta = std::fs::metadata(dir).map_err(io)?;
        if meta.mode() & 0o077 != 0 {
            return Err(DraftError::Io(format!("{} has group or other permissions; refusing", dir.display())));
        }
    }
    #[cfg(not(unix))]
    {
        match std::fs::create_dir(dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(io(e)),
        }
    }
    Ok(())
}

/// Writes `data` to a temp file (0600) in `dir`, fsyncs it, renames over `dest`,
/// then fsyncs `dir`. The temp file is removed on error.
pub(crate) fn atomic_write(dir: &Path, dest: &Path, data: &[u8]) -> Result<(), DraftError> {
    use std::io::Write as _;
    let tmp = dir.join(format!(".tmp-{}", new_id()?));
    let result = (|| -> std::io::Result<()> {
        #[cfg(unix)]
        let mut f = {
            use std::os::unix::fs::OpenOptionsExt as _;
            std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?
        };
        #[cfg(not(unix))]
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, dest)
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(io(e));
    }
    sync_dir(dir)
}

/// Loads or atomically creates the key file. Must be called while holding the
/// state-dir file lock so only one process runs this at a time.
pub(crate) fn load_or_create_key(path: &Path, state_dir: &Path) -> Result<Zeroizing<[u8; KEY_LEN]>, DraftError> {
    // Check if key already exists (using symlink_metadata to refuse symlinks).
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => Some(m),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(io(e)),
    };
    if meta.is_some() {
        return read_key(path);
    }
    // Key absent: generate and write atomically via temp file, then fsync dir.
    let mut raw = Zeroizing::new([0u8; KEY_LEN]);
    getrandom::fill(raw.as_mut()).map_err(|e| DraftError::Io(format!("getrandom: {e}")))?;
    // Write to a temp file with 0600, fsync, rename to draft.key, fsync state_dir.
    let tmp = state_dir.join(format!(".tmp-key-{}", new_id()?));
    let result = (|| -> std::io::Result<()> {
        #[cfg(unix)]
        {
            use std::io::Write as _;
            use std::os::unix::fs::OpenOptionsExt as _;
            let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
            f.write_all(raw.as_ref())?;
            f.sync_all()?;
        }
        #[cfg(not(unix))]
        {
            use std::io::Write as _;
            let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
            f.write_all(raw.as_ref())?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, path)
    })();
    match result {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            // Another opener won the race (shouldn't happen under state-dir lock,
            // but handle gracefully).
            let _ = std::fs::remove_file(&tmp);
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            return Err(io(e));
        }
    }
    sync_dir(state_dir)?;
    // Now load from the canonical path to verify what was written.
    read_key(path)
}

/// Reads the key file. Uses `symlink_metadata` to refuse symlinks, opens the
/// file, re-checks dev+ino to prevent TOCTOU, verifies regular file and 0600
/// permissions, then reads exactly 32 bytes.
fn read_key(path: &Path) -> Result<Zeroizing<[u8; KEY_LEN]>, DraftError> {
    // symlink_metadata does not follow symlinks.
    let pre_meta = std::fs::symlink_metadata(path).map_err(io)?;
    if !pre_meta.is_file() {
        return Err(DraftError::BadKey("not a regular file (symlink or other)"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if pre_meta.mode() & 0o077 != 0 {
            return Err(DraftError::BadKey("permissions wider than 0600"));
        }
    }
    // Open the file, then re-check dev+ino to defeat TOCTOU.
    let f = File::open(path).map_err(io)?;
    let post_meta = f.metadata().map_err(io)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if pre_meta.dev() != post_meta.dev() || pre_meta.ino() != post_meta.ino() {
            return Err(DraftError::BadKey("key file replaced between stat and open"));
        }
        if !post_meta.is_file() || post_meta.mode() & 0o077 != 0 {
            return Err(DraftError::BadKey("not a regular file or permissions wider than 0600"));
        }
    }
    if post_meta.len() != KEY_LEN as u64 {
        return Err(DraftError::BadKey("must be 32 bytes"));
    }
    // Read from the opened handle (not the path again).
    let mut data = Zeroizing::new([0u8; KEY_LEN]);
    {
        let mut f = f;
        f.read_exact(data.as_mut()).map_err(io)?;
    }
    Ok(data)
}

fn io(e: std::io::Error) -> DraftError {
    DraftError::Io(e.to_string())
}

#[cfg(unix)]
fn sync_dir(dir: &Path) -> Result<(), DraftError> {
    let d = File::open(dir).map_err(io)?;
    d.sync_all().map_err(io)
}

#[cfg(not(unix))]
fn sync_dir(_dir: &Path) -> Result<(), DraftError> {
    Ok(())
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
                invitations: [None; 10],
                ledger: Vec::new(),
                closed_at,
                snapshot: None,
                signer_progress: Vec::new(),
                last_checked_at: None,
            }),
            package: serde_json::json!({}),
            pdf: Zeroizing::new(Vec::new()),
        }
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
    fn sweep_keeps_outcome_unknown_past_30_days_on_disk() {
        let dir = std::env::temp_dir().join(format!("linchpin-sweep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        set_now(1_800_000_000);
        let store = DraftStore::open_with_clock(&dir, now).unwrap();
        let d =
            store.create("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", b"%PDF".to_vec(), serde_json::json!({})).unwrap();
        store.start_submission(&d.id, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", &d.revision, |_, _| Ok(vec![])).unwrap();
        set_now(1_800_000_000 + 31 * 24 * 3600);
        assert_eq!(store.sweep_expired().unwrap(), 0);
        assert!(dir.join("drafts").join(format!("{}.bin", d.id)).exists());
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
