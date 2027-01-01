//! Firm-wide settings store (issue #383).
//!
//! Settings are stored encrypted in `<state_dir>/firm-settings.bin` with a
//! dedicated key `<state_dir>/firm.key` (AES-256-GCM, same format as the draft
//! store).  Record format: `version(1) ‖ nonce(12) ‖ AES-256-GCM(JSON)`.
//! Saves are atomic (temp file, fsync, rename).
//!
//! Backup: only this store's two files (`firm-settings.bin` and `firm.key`)
//! belong in the firm backup, under a `firm-settings/` manifest prefix. The
//! drafts in a shared `sign.state_dir` stay outside the backup (ADR 0017
//! decision 1). The backup takes `draft.key` for the filed records only;
//! `firm.key` is distinct from it.

use aes_gcm::Aes256Gcm;
use aes_gcm::aead::{Aead, KeyInit, Nonce, Payload};
use linchpin_sealed_store::{StoreError, atomic_write, ensure_private_dir, load_or_create_key};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const VERSION: u8 = 1;
const NONCE_LEN: usize = 12;
const GCM_TAG_LEN: usize = 16;
const MAX_RECORD: usize = 65_536; // generous: JSON is tiny
/// Largest JSON payload whose sealed record still fits `MAX_RECORD`.
const JSON_CAP: usize = MAX_RECORD - (1 + NONCE_LEN + GCM_TAG_LEN);
const KEY_FILE: &str = "firm.key";
const SETTINGS_FILE: &str = "firm-settings.bin";

/// Maximum byte length of a firm name (UTF-8 characters, not bytes).
/// 120 characters covers any real firm name; the form enforces `maxlength="120"`.
pub const FIRM_NAME_MAX_CHARS: usize = 120;

pub const RECORDING_NOTICE_MAX_CHARS: usize = 1000;

/// Typed errors. Messages never include key or settings content.
#[derive(Debug, PartialEq, Eq)]
pub enum SettingsError {
    /// Key file missing, wrong type/permissions/length, or symlink.
    BadKey(&'static str),
    /// Stored record is corrupt, truncated, or not decryptable.
    Corrupt,
    /// Filesystem, random-source or clock failure.
    Io(String),
    /// Input refused before any write (bad name or actor).
    Invalid(&'static str),
    /// Input refused before any write; names one field, never a value.
    InvalidField(ValidationError),
    /// Another lawyer already uses this LSO number.
    DuplicateLso,
    /// Address or lawyer changed since the page was shown.
    Stale,
    /// The new record would exceed `MAX_RECORD`. Refused before any write; the stored record is unchanged.
    TooLarge,
}

impl std::fmt::Display for SettingsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadKey(why) => write!(f, "firm settings key: {why}"),
            Self::Corrupt => f.write_str("firm settings record is corrupt"),
            Self::Io(e) => write!(f, "firm settings I/O: {e}"),
            Self::Invalid(why) => f.write_str(why),
            Self::InvalidField(e) => f.write_str(&e.message),
            Self::DuplicateLso => f.write_str("another lawyer already has this LSO number"),
            Self::Stale => f.write_str("that record has changed since the page was shown"),
            Self::TooLarge => f.write_str("firm settings record would exceed the storage cap"),
        }
    }
}

impl std::error::Error for SettingsError {}

/// Firm-wide settings. All fields are optional so old records forward-decode cleanly.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct FirmSettings {
    /// Operator-supplied display name for the firm, e.g. "Acme Law LLP".
    #[serde(default)]
    pub firm_name: Option<String>,
    /// Opaque user id of the last admin who changed firm_name.
    #[serde(default)]
    pub firm_name_actor: Option<String>,
    /// Append-only audit of firm-name changes, stored in the same record as the settings
    /// so the audit cannot diverge from them. Names are not stored here.
    #[serde(default)]
    pub firm_name_history: Vec<FirmNameChange>,
    /// A sender has acknowledged the first-send seal notice on this installation.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sign_seal_acknowledged: bool,
    /// Firm default subject for Sign invitation emails. None = built-in default.
    #[serde(default)]
    pub invite_subject: Option<String>,
    /// Firm default message body for Sign invitation emails. None = built-in default.
    #[serde(default)]
    pub invite_message: Option<String>,
    /// Opaque user id of the last admin who changed invite_subject or invite_message.
    #[serde(default)]
    pub invite_actor: Option<String>,
    /// Append-only audit of invitation-text changes and resets. Text is not stored here.
    #[serde(default)]
    pub invite_history: Vec<InviteChange>,
    /// Firm address (lines). Validated with the Draft contract's `lawyer_address`.
    #[serde(default)]
    pub firm_address: Option<String>,
    /// Lawyers on the firm roster.
    #[serde(default)]
    pub lawyers: Vec<Lawyer>,
    /// What staff must do before they record a conversation. None = the built-in text only.
    #[serde(default)]
    pub recording_notice: Option<String>,
    /// Append-only audit of firm-details changes. Values are not stored here.
    #[serde(default)]
    pub details_history: Vec<FirmDetailsChange>,
    /// Members who have an invitation and have not opened the app.
    #[serde(default)]
    pub member_invites: Vec<MemberInvite>,
    /// Opaque user ids of the members who opened the app. They have no entry in `member_invites`.
    #[serde(default)]
    pub members_opened: Vec<String>,
    /// The administrator and roster size when they chose solo setup. Auth retains disabled members.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solo_setup: Option<(String, usize)>,
}

/// Maximum number of lawyers on the roster.
pub const MAX_LAWYERS: usize = 50;

/// The details that one form shows and saves together.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FirmDetails {
    pub name: Option<String>,
    pub address: Option<String>,
    pub lawyers: Vec<Lawyer>,
}

/// An invitation to a member who has not opened the app yet. The first visit removes it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MemberInvite {
    pub user_id: String,
    /// Whether the mail server took the last invitation.
    pub sent: bool,
    pub at: chrono::DateTime<chrono::Utc>,
}

/// One lawyer on the firm roster.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Lawyer {
    pub id: String,
    pub name: String,
    pub lso_number: String,
    pub phone: String,
    pub email: String,
}

/// Lawyer values without an id, as submitted and as expected at review time.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LawyerDraft {
    pub name: String,
    pub lso_number: String,
    pub phone: String,
    pub email: String,
}

impl LawyerDraft {
    pub fn trimmed(&self) -> Self {
        Self {
            name: self.name.trim().to_owned(),
            lso_number: self.lso_number.trim().to_owned(),
            phone: self.phone.trim().to_owned(),
            email: self.email.trim().to_owned(),
        }
    }
    pub fn from_lawyer(l: &Lawyer) -> Self {
        Self { name: l.name.clone(), lso_number: l.lso_number.clone(), phone: l.phone.clone(), email: l.email.clone() }
    }
    pub fn to_lawyer(&self, id: String) -> Lawyer {
        Lawyer { id, name: self.name.clone(), lso_number: self.lso_number.clone(), phone: self.phone.clone(), email: self.email.clone() }
    }
}

/// One firm-details change. Values are not kept; only who and when, plus the action and lawyer id.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FirmDetailsChange {
    pub action: String,
    #[serde(default)]
    pub lawyer_id: Option<String>,
    pub actor: String,
    pub changed_at: chrono::DateTime<chrono::Utc>,
}

/// One field-level validation failure: the handler input name and a plain-English rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationError {
    pub field: &'static str,
    pub message: String,
}

/// One firm-name change. The name itself is not kept; only who and when.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FirmNameChange {
    /// Opaque user id of the admin who made the change.
    pub actor: String,
    /// UTC time of the change.
    pub changed_at: chrono::DateTime<chrono::Utc>,
}

/// One invitation-text change or reset. The text itself is not kept; only who and when.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct InviteChange {
    /// Opaque user id of the admin who made the change.
    pub actor: String,
    /// UTC time of the change.
    pub changed_at: chrono::DateTime<chrono::Utc>,
}

/// Maximum byte length of an opaque actor id. Ids are short (e.g. 32 hex chars).
pub const ACTOR_MAX_LEN: usize = 128;

/// Encrypted, atomic settings store rooted at a state directory.
// Debug intentionally omits the cipher key.
pub struct FirmSettingsStore {
    path: PathBuf,
    state_dir: PathBuf,
    cipher: Aes256Gcm,
    /// Serializes read-modify-write so two admin saves cannot lose a field.
    write: Mutex<()>,
}

impl std::fmt::Debug for FirmSettingsStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FirmSettingsStore").field("state_dir", &self.state_dir).finish_non_exhaustive()
    }
}

/// Whether `state_dir` has a settings record. A folder that cannot be read is an error, not `false`.
pub fn settings_record_exists(state_dir: &Path) -> std::io::Result<bool> {
    state_dir.join(SETTINGS_FILE).try_exists()
}

/// Locks a settings folder that no `DraftStore` has locked. Keep the result while the store is open.
pub fn lock_state_dir(state_dir: &Path) -> Result<linchpin_sealed_store::StateLock, SettingsError> {
    ensure_private_dir(state_dir)?;
    Ok(linchpin_sealed_store::acquire_state_lock(state_dir)?)
}

impl FirmSettingsStore {
    /// Opens the store (creating the key if absent). Does not lock `state_dir`;
    /// the caller must hold its lock, through the `DraftStore` or [`lock_state_dir`].
    pub fn open(state_dir: &Path) -> Result<Self, SettingsError> {
        ensure_private_dir(state_dir)?;
        let key = load_or_create_key(&state_dir.join(KEY_FILE), state_dir)?;
        let cipher = Aes256Gcm::new_from_slice(key.as_ref()).map_err(|_| SettingsError::BadKey("length"))?;
        Ok(Self { path: state_dir.join(SETTINGS_FILE), state_dir: state_dir.to_owned(), cipher, write: Mutex::new(()) })
    }

    /// Reads the current settings. Returns `Default` if the file is absent
    /// (first start before any admin has written settings).
    pub fn read(&self) -> Result<FirmSettings, SettingsError> {
        match self.read_record()? {
            Some(record) => self.decrypt(&record),
            None => Ok(FirmSettings::default()),
        }
    }

    /// Writes new settings atomically. `update` receives the current settings
    /// (or default) and must return the new value. Refuses (`TooLarge`) before
    /// replacing the stored record if the new record exceeds `MAX_RECORD`.
    pub fn update<F>(&self, update: F) -> Result<FirmSettings, SettingsError>
    where
        F: FnOnce(FirmSettings) -> FirmSettings,
    {
        let _guard = self.write.lock().map_err(|_| SettingsError::Io("settings lock poisoned".to_owned()))?;
        let current = self.read()?;
        self.commit(update(current))
    }

    /// Sets the invitation subject and message (`Some`), or resets to the built-in
    /// text (`None`). Appends one history entry (actor and UTC time, no text) in the
    /// same atomic write. Refuses invalid input before any write. Same cap rule as `set_firm_name`.
    pub fn set_invitation(&self, text: Option<(String, String)>, actor: &str) -> Result<FirmSettings, SettingsError> {
        if let Some((subject, message)) = &text {
            validate_invitation(subject, message).map_err(SettingsError::Invalid)?;
        }
        validate_actor(actor).map_err(SettingsError::Invalid)?;
        let _guard = self.write.lock().map_err(|_| SettingsError::Io("settings lock poisoned".to_owned()))?;
        let mut next = self.read()?;
        (next.invite_subject, next.invite_message) = text.unzip();
        next.invite_actor = Some(actor.to_owned());
        next.invite_history.push(InviteChange { actor: actor.to_owned(), changed_at: system_now()? });
        self.commit(next)
    }

    /// Sets the text that staff see before they record, or removes it with an empty text.
    pub fn set_recording_notice(&self, notice: &str, actor: &str) -> Result<FirmSettings, SettingsError> {
        let notice = notice.replace("\r\n", "\n").trim().to_owned();
        if notice.chars().count() > RECORDING_NOTICE_MAX_CHARS {
            return Err(SettingsError::Invalid("The recording notice is too long."));
        }
        if notice.chars().any(|c| c.is_control() && c != '\n') {
            return Err(SettingsError::Invalid("The recording notice has characters that cannot be shown."));
        }
        validate_actor(actor).map_err(SettingsError::Invalid)?;
        let _guard = self.write.lock().map_err(|_| SettingsError::Io("settings lock poisoned".to_owned()))?;
        let mut next = self.read()?;
        next.recording_notice = Some(notice).filter(|notice| !notice.is_empty());
        next.details_history.push(FirmDetailsChange {
            action: "recording_notice_set".into(),
            lawyer_id: None,
            actor: actor.to_owned(),
            changed_at: system_now()?,
        });
        self.commit(next)
    }

    /// Saves the firm name, address and lawyers in one write, and adds a lawyer if there is one. Refuses with `Stale`
    /// if the stored details are not `was`. The history gets one entry for each part that changed.
    pub fn save_details(&self, was: &FirmDetails, new: FirmDetails, added: Option<&LawyerDraft>, actor: &str) -> Result<FirmSettings, SettingsError> {
        validate_actor(actor).map_err(SettingsError::Invalid)?;
        let name = new.name.ok_or(SettingsError::Invalid("firm name must not be empty"))?;
        validate_firm_name(&name).map_err(SettingsError::Invalid)?;
        let address = new.address.as_deref().map(validate_address).transpose()?;
        let mut lawyers = Vec::with_capacity(new.lawyers.len() + 1);
        for lawyer in &new.lawyers {
            lawyers.push(validate_lawyer(&LawyerDraft::from_lawyer(lawyer))?.to_lawyer(lawyer.id.clone()));
        }
        let _guard = self.write.lock().map_err(|_| SettingsError::Io("settings lock poisoned".to_owned()))?;
        let mut next = self.read()?;
        let current = FirmDetails { name: next.firm_name.clone(), address: next.firm_address.clone(), lawyers: next.lawyers.clone() };
        // This form neither removes a lawyer nor clears the address.
        let same_ids = lawyers.iter().map(|l| &l.id).eq(current.lawyers.iter().map(|l| &l.id));
        if current != *was || !same_ids || (address.is_none() && current.address.is_some()) {
            return Err(SettingsError::Stale);
        }
        let at = system_now()?;
        let mut history = |action: &str, lawyer_id: Option<&str>| {
            let change =
                FirmDetailsChange { action: action.into(), lawyer_id: lawyer_id.map(str::to_owned), actor: actor.to_owned(), changed_at: at };
            next.details_history.push(change);
        };
        if address != current.address {
            history("address_set", None);
        }
        for (lawyer, _) in lawyers.iter().zip(&current.lawyers).filter(|(new, old)| new != old) {
            history("lawyer_changed", Some(&lawyer.id));
        }
        if let Some(draft) = added {
            if lawyers.len() >= MAX_LAWYERS {
                return Err(SettingsError::InvalidField(ValidationError { field: "name", message: "The lawyer list is full.".into() }));
            }
            let mut raw = [0u8; 16];
            getrandom::fill(&mut raw).map_err(|e| SettingsError::Io(format!("getrandom: {e}")))?;
            let id: String = raw.iter().map(|b| format!("{b:02x}")).collect();
            history("lawyer_added", Some(&id));
            lawyers.push(validate_lawyer(draft)?.to_lawyer(id));
        }
        let numbers: std::collections::BTreeSet<String> = lawyers.iter().map(|l| l.lso_number.to_ascii_lowercase()).collect();
        if numbers.len() != lawyers.len() {
            return Err(SettingsError::DuplicateLso);
        }
        if current.name.as_ref() != Some(&name) {
            next.firm_name = Some(name);
            next.firm_name_actor = Some(actor.to_owned());
            next.firm_name_history.push(FirmNameChange { actor: actor.to_owned(), changed_at: at });
        }
        next.firm_address = address;
        next.lawyers = lawyers;
        self.commit(next)
    }

    /// Records whether the mail server took the last invitation to this member. A member who
    /// opened the app waits for no invitation, so for them this writes nothing.
    pub fn record_invite(&self, user_id: &str, sent: bool) -> Result<(), SettingsError> {
        let _guard = self.write.lock().map_err(|_| SettingsError::Io("settings lock poisoned".to_owned()))?;
        let mut next = self.read()?;
        if next.members_opened.iter().any(|id| id == user_id) {
            return Ok(());
        }
        next.member_invites.retain(|invite| invite.user_id != user_id);
        next.member_invites.push(MemberInvite { user_id: user_id.to_owned(), sent, at: system_now()? });
        self.commit(next).map(drop)
    }

    /// The member opened the app. The first visit ends an invitation, and a later visit writes nothing.
    pub fn record_visit(&self, user_id: &str) -> Result<(), SettingsError> {
        let opened = |settings: &FirmSettings| settings.members_opened.iter().any(|id| id == user_id);
        if opened(&self.read()?) {
            return Ok(());
        }
        let _guard = self.write.lock().map_err(|_| SettingsError::Io("settings lock poisoned".to_owned()))?;
        let mut next = self.read()?;
        if opened(&next) {
            return Ok(());
        }
        next.member_invites.retain(|invite| invite.user_id != user_id);
        next.members_opened.push(user_id.to_owned());
        self.commit(next).map(drop)
    }

    /// Removes one lawyer only if its stored values still equal `expected`. `Stale` on mismatch.
    pub fn remove_lawyer(&self, id: &str, expected: &LawyerDraft, actor: &str) -> Result<FirmSettings, SettingsError> {
        validate_actor(actor).map_err(SettingsError::Invalid)?;
        let _guard = self.write.lock().map_err(|_| SettingsError::Io("settings lock poisoned".to_owned()))?;
        let mut next = self.read()?;
        let Some(pos) = next.lawyers.iter().position(|l| l.id == id) else { return Err(SettingsError::Stale) };
        if LawyerDraft::from_lawyer(&next.lawyers[pos]) != *expected {
            return Err(SettingsError::Stale);
        }
        next.lawyers.remove(pos);
        next.details_history.push(FirmDetailsChange {
            action: "lawyer_removed".into(),
            lawyer_id: Some(id.to_owned()),
            actor: actor.to_owned(),
            changed_at: system_now()?,
        });
        self.commit(next)
    }

    /// Encrypts and atomically replaces the record. Caller holds `write`.
    fn commit(&self, next: FirmSettings) -> Result<FirmSettings, SettingsError> {
        let json = to_capped_json(&next)?;
        let record = self.seal(&json)?;
        atomic_write(&self.state_dir, &self.path, &record)?;
        Ok(next)
    }

    /// Reads at most `MAX_RECORD + 1` bytes. Oversize files are refused before decryption.
    fn read_record(&self) -> Result<Option<Vec<u8>>, SettingsError> {
        use std::io::Read as _;
        let file = match std::fs::File::open(&self.path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(io(e)),
        };
        let mut record = Vec::new();
        file.take(MAX_RECORD as u64 + 1).read_to_end(&mut record).map_err(io)?;
        if record.len() > MAX_RECORD {
            return Err(SettingsError::Corrupt);
        }
        Ok(Some(record))
    }

    fn seal(&self, json: &[u8]) -> Result<Vec<u8>, SettingsError> {
        let mut nonce_raw = [0u8; NONCE_LEN];
        getrandom::fill(&mut nonce_raw).map_err(|e| SettingsError::Io(format!("getrandom: {e}")))?;
        let ciphertext = self
            .cipher
            .encrypt(&Nonce::<Aes256Gcm>::from(nonce_raw), Payload { msg: json, aad: b"firm-settings" })
            .map_err(|_| SettingsError::Io("encryption failed".to_owned()))?;
        let mut record = Vec::with_capacity(1 + NONCE_LEN + ciphertext.len());
        record.push(VERSION);
        record.extend_from_slice(&nonce_raw);
        record.extend_from_slice(&ciphertext);
        Ok(record)
    }

    fn decrypt(&self, record: &[u8]) -> Result<FirmSettings, SettingsError> {
        if record.len() < 1 + NONCE_LEN + GCM_TAG_LEN || record.len() > MAX_RECORD {
            return Err(SettingsError::Corrupt);
        }
        if record[0] != VERSION {
            return Err(SettingsError::Corrupt);
        }
        let nonce_arr: [u8; NONCE_LEN] = record[1..1 + NONCE_LEN].try_into().map_err(|_| SettingsError::Corrupt)?;
        let ct = &record[1 + NONCE_LEN..];
        let plain = self
            .cipher
            .decrypt(&Nonce::<Aes256Gcm>::from(nonce_arr), Payload { msg: ct, aad: b"firm-settings" })
            .map_err(|_| SettingsError::Corrupt)?;
        serde_json::from_slice(&plain).map_err(|_| SettingsError::Corrupt)
    }
}

/// Validates a proposed firm name: non-empty, ≤ 120 Unicode chars, no ASCII
/// control characters. Tabs and newlines are control characters and are refused.
pub fn validate_firm_name(s: &str) -> Result<(), &'static str> {
    if s.is_empty() {
        return Err("firm name must not be empty");
    }
    if s.chars().count() > FIRM_NAME_MAX_CHARS {
        return Err("firm name must be 120 characters or fewer");
    }
    // Unicode controls (incl. U+0085) and line/paragraph separators: the name goes into mail headers later.
    if s.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')) {
        return Err("firm name must not contain control characters");
    }
    Ok(())
}

/// Validates an opaque actor id: non-empty, ≤ `ACTOR_MAX_LEN` bytes, no control characters.
pub fn validate_actor(s: &str) -> Result<(), &'static str> {
    if s.is_empty() {
        return Err("actor must not be empty");
    }
    if s.len() > ACTOR_MAX_LEN {
        return Err("actor id is too long");
    }
    if s.chars().any(char::is_control) {
        return Err("actor id must not contain control characters");
    }
    Ok(())
}

/// Validates an invitation subject and message with the shared template rules.
pub fn validate_invitation(subject: &str, message: &str) -> Result<(), &'static str> {
    crate::invite_template::validate_subject(subject)?;
    crate::invite_template::validate_message(message)
}

/// The one cached Draft contract. `None` only if the embedded contract fails to parse.
fn contract() -> Option<&'static linchpin_draft_contract::Contract> {
    use std::sync::OnceLock;
    static CONTRACT: OnceLock<Option<linchpin_draft_contract::Contract>> = OnceLock::new();
    CONTRACT.get_or_init(|| linchpin_draft_contract::Contract::load().ok()).as_ref()
}

/// Contract label, help, max chars and max lines for a field key.
pub fn field_meta(key: &str) -> (String, String, Option<usize>, Option<usize>) {
    match contract().and_then(|c| c.shared(key)) {
        Some(f) => (f.label.clone(), f.help.clone(), f.max_chars, f.max_lines),
        None => (key.to_owned(), String::new(), None, None),
    }
}

fn problem_message(key: &str, code: &str) -> String {
    let (label, _, _, _) = field_meta(key);
    match code {
        "empty" => format!("{label} is required."),
        "too_long" => format!("{label} is too long."),
        "characters" => format!("{label} contains characters that are not allowed."),
        "lso_number" | "format" if key == "lawyer_lso_number" => {
            format!("{label} must be 4 to 8 digits with a leading P or a final capital letter, for example 12345A or P12345.")
        }
        "phone" | "format" if key == "lawyer_phone" => {
            format!(
                "{label} must have 7 to 15 digits before an optional e or x extension, using only digits, spaces, +, parentheses, hyphens and dots."
            )
        }
        "email" | "format" if key == "lawyer_email" => format!("{label} must look like name@example.com."),
        _ => format!("{label} is not valid."),
    }
}

/// Validates one contract field, returning the normalized value. First problem wins.
fn validate_one(key: &str, field: &'static str, raw: &str) -> Result<String, SettingsError> {
    use linchpin_draft_contract::Values;
    let value = raw.replace("\r\n", "\n").trim().to_owned();
    if value.is_empty() {
        return Err(SettingsError::InvalidField(ValidationError { field, message: problem_message(key, "empty") }));
    }
    let Some(c) = contract() else {
        return Err(SettingsError::Io("draft contract unavailable".into()));
    };
    if let Some(f) = c.shared(key) {
        if let Some(max) = f.max_lines
            && value.lines().count() > max
        {
            return Err(SettingsError::InvalidField(ValidationError { field, message: format!("{} must be {} lines or fewer.", f.label, max) }));
        }
        if let Some(max) = f.max_chars
            && value.chars().count() > max
        {
            return Err(SettingsError::InvalidField(ValidationError { field, message: format!("{} must be {} characters or fewer.", f.label, max) }));
        }
    }
    let mut map = Values::new();
    map.insert(key.to_owned(), serde_json::Value::String(value.clone()));
    if let Err(problems) = c.check_proceeding(&map)
        && let Some(p) = problems.first()
    {
        return Err(SettingsError::InvalidField(ValidationError { field, message: problem_message(key, p.code) }));
    }
    Ok(value)
}

/// Validates the firm address (`lawyer_address`). Used by both review steps and the store.
pub fn validate_address(raw: &str) -> Result<String, SettingsError> {
    validate_one("lawyer_address", "address", raw)
}

/// Validates lawyer values. Used by both review steps and the store.
pub fn validate_lawyer(draft: &LawyerDraft) -> Result<LawyerDraft, SettingsError> {
    Ok(LawyerDraft {
        name: validate_one("lawyer_name", "name", &draft.name)?,
        lso_number: validate_one("lawyer_lso_number", "lso_number", &draft.lso_number)?,
        phone: validate_one("lawyer_phone", "phone", &draft.phone)?,
        email: validate_one("lawyer_email", "email", &draft.email)?,
    })
}

fn io(e: std::io::Error) -> SettingsError {
    SettingsError::Io(e.to_string())
}

/// A `Vec<u8>` that refuses to grow past `limit`, so an oversize payload is never built in full.
struct CappedBuf {
    buf: Vec<u8>,
    limit: usize,
}

impl std::io::Write for CappedBuf {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        if self.buf.len() + data.len() > self.limit {
            return Err(std::io::Error::other("record cap exceeded"));
        }
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Serializes settings to at most `JSON_CAP` bytes. Overflow is `TooLarge`.
fn to_capped_json(settings: &FirmSettings) -> Result<Vec<u8>, SettingsError> {
    let mut out = CappedBuf { buf: Vec::new(), limit: JSON_CAP };
    serde_json::to_writer(&mut out, settings).map_err(|e| if e.is_io() { SettingsError::TooLarge } else { SettingsError::Io(e.to_string()) })?;
    Ok(out.buf)
}

/// UTC wall-clock time with second precision (no `clock` feature on the workspace chrono).
fn system_now() -> Result<chrono::DateTime<chrono::Utc>, SettingsError> {
    utc_from_system_time(std::time::SystemTime::now())
}

/// Fails closed: a pre-epoch or unrepresentable time is an error, never a fallback timestamp.
fn utc_from_system_time(t: std::time::SystemTime) -> Result<chrono::DateTime<chrono::Utc>, SettingsError> {
    let clock = |why| SettingsError::Io(format!("system clock {why}"));
    let secs = t.duration_since(std::time::UNIX_EPOCH).map_err(|_| clock("is before the Unix epoch"))?.as_secs();
    let secs = i64::try_from(secs).map_err(|_| clock("is unrepresentable"))?;
    chrono::DateTime::from_timestamp(secs, 0).ok_or_else(|| clock("is unrepresentable"))
}

/// The key and file helpers are shared with the draft store; keep this store's own error type.
impl From<StoreError> for SettingsError {
    fn from(e: StoreError) -> Self {
        match e {
            StoreError::BadKey(why) => Self::BadKey(why),
            StoreError::Corrupt => Self::Corrupt,
            other => Self::Io(other.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// Changes one part and saves all of them, as the form does.
    impl FirmSettingsStore {
        fn details(&self) -> Result<FirmDetails, SettingsError> {
            self.read().map(|s| FirmDetails { name: s.firm_name, address: s.firm_address, lawyers: s.lawyers })
        }
        fn set_firm_name(&self, name: &str, actor: &str) -> Result<FirmSettings, SettingsError> {
            let was = self.details()?;
            self.save_details(&was, FirmDetails { name: Some(name.into()), ..was.clone() }, None, actor)
        }
        fn set_firm_address(&self, address: &str, expected: &Option<String>, actor: &str) -> Result<FirmSettings, SettingsError> {
            let was = FirmDetails { address: expected.clone(), ..self.details()? };
            let name = was.name.clone().or(Some("Firm LLP".into()));
            self.save_details(&was, FirmDetails { name, address: Some(address.into()), ..was.clone() }, None, actor)
        }
        fn add_lawyer(&self, draft: &LawyerDraft, actor: &str) -> Result<(FirmSettings, String), SettingsError> {
            let was = self.details()?;
            let new = FirmDetails { name: was.name.clone().or(Some("Firm LLP".into())), ..was.clone() };
            let saved = self.save_details(&was, new, Some(draft), actor)?;
            let id = saved.lawyers.last().unwrap().id.clone();
            Ok((saved, id))
        }
        fn update_lawyer(&self, id: &str, expected: &LawyerDraft, new: &LawyerDraft, actor: &str) -> Result<FirmSettings, SettingsError> {
            let with = |mut details: FirmDetails, draft: &LawyerDraft| {
                let lawyer = details.lawyers.iter_mut().find(|l| l.id == id).unwrap();
                *lawyer = draft.to_lawyer(id.into());
                details
            };
            let was = with(self.details()?, expected);
            self.save_details(&was, with(was.clone(), new), None, actor)
        }
    }

    fn tmpdir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("linchpin-fs-{}", std::process::id()));
        // Each test needs a unique subdir; include a random suffix.
        let mut raw = [0u8; 4];
        getrandom::fill(&mut raw).unwrap();
        let suffix: String = raw.iter().map(|b| format!("{b:02x}")).collect();
        let dir = dir.join(suffix);
        fs::create_dir_all(dir.parent().unwrap()).unwrap();
        dir
    }

    #[test]
    fn standalone_store_without_sign_saves_and_reopens() {
        // No Sign involved: a dedicated state_dir saves and reopens
        // name, address and lawyers.
        let dir = tmpdir();
        let store = FirmSettingsStore::open(&dir).unwrap();
        store.set_firm_name("Synthetic Law LLP", "00112233445566778899aabbccddeeff").unwrap();
        store.set_firm_address("1 Synthetic Street\nToronto, ON", &None, "00112233445566778899aabbccddeeff").unwrap();
        store
            .add_lawyer(
                &LawyerDraft {
                    name: "Synthetic Lawyer".into(),
                    lso_number: "12345A".into(),
                    phone: "555-0100".into(),
                    email: "synthetic@example.invalid".into(),
                },
                "00112233445566778899aabbccddeeff",
            )
            .unwrap();
        drop(store);
        let d = FirmSettingsStore::open(&dir).unwrap().read().unwrap();
        assert_eq!(d.firm_name.as_deref(), Some("Synthetic Law LLP"));
        assert!(d.firm_address.as_deref().unwrap().contains("Synthetic Street"));
        assert_eq!(d.lawyers.len(), 1);
        assert_eq!(d.lawyers[0].name, "Synthetic Lawyer");
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn restored_copy_of_the_two_backup_files_reopens() {
        // Backup/restore proof at the store layer: copying only
        // firm-settings.bin and firm.key into a scratch directory opens
        // the same settings.
        let dir = tmpdir();
        let store = FirmSettingsStore::open(&dir).unwrap();
        store.set_firm_name("Restored Law LLP", "00112233445566778899aabbccddeeff").unwrap();
        drop(store);
        let scratch = tmpdir();
        // Open first so the directory is created with private permissions,
        // then copy the two backup files in (as a restore would stage them).
        FirmSettingsStore::open(&scratch).unwrap();
        for name in [SETTINGS_FILE, KEY_FILE] {
            fs::copy(dir.join(name), scratch.join(name)).unwrap();
        }
        let d = FirmSettingsStore::open(&scratch).unwrap().read().unwrap();
        assert_eq!(d.firm_name.as_deref(), Some("Restored Law LLP"));
        let _lock = lock_state_dir(&scratch).unwrap();
        assert!(lock_state_dir(&scratch).is_err(), "a second process cannot use the folder");
        fs::remove_dir_all(dir).ok();
        fs::remove_dir_all(scratch).ok();
    }

    #[test]
    fn round_trip_firm_name() {
        let dir = tmpdir();
        let store = FirmSettingsStore::open(&dir).unwrap();
        // Missing file → default.
        let d = store.read().unwrap();
        assert!(d.firm_name.is_none());
        // Write and read back.
        store
            .update(|mut s| {
                s.firm_name = Some("Test Law LLP".to_owned());
                s.firm_name_actor = Some("00112233445566778899aabbccddeeff".to_owned());
                s
            })
            .unwrap();
        let d = store.read().unwrap();
        assert_eq!(d.firm_name.as_deref(), Some("Test Law LLP"));
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn missing_file_returns_default() {
        let dir = tmpdir();
        let store = FirmSettingsStore::open(&dir).unwrap();
        let d = store.read().unwrap();
        assert_eq!(d.firm_name, None);
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn tampered_record_returns_corrupt() {
        let dir = tmpdir();
        let store = FirmSettingsStore::open(&dir).unwrap();
        store
            .update(|mut s| {
                s.firm_name = Some("Original".to_owned());
                s
            })
            .unwrap();
        // Flip a byte in the record.
        let mut record = fs::read(&store.path).unwrap();
        let last = record.len() - 1;
        record[last] ^= 0xff;
        fs::write(&store.path, &record).unwrap();
        assert_eq!(store.read().unwrap_err(), SettingsError::Corrupt);
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn validate_firm_name_ok() {
        assert!(validate_firm_name("Acme Law LLP").is_ok());
        assert!(validate_firm_name("a").is_ok());
        // Exactly 120 chars.
        let s = "x".repeat(120);
        assert!(validate_firm_name(&s).is_ok());
    }

    #[test]
    fn validate_firm_name_errors() {
        assert!(validate_firm_name("").is_err());
        // 121 chars.
        let s = "x".repeat(121);
        assert!(validate_firm_name(&s).is_err());
        // Control char (newline).
        assert!(validate_firm_name("Firm\nName").is_err());
        // Control char (tab).
        assert!(validate_firm_name("Firm\tName").is_err());
        // Null byte.
        assert!(validate_firm_name("Firm\0Name").is_err());
        assert!(validate_firm_name("Firm\u{85}Name").is_err());
        assert!(validate_firm_name("Firm\u{2028}Name").is_err());
    }

    #[test]
    fn set_firm_name_keeps_history_across_reopen() {
        let dir = tmpdir();
        {
            let store = FirmSettingsStore::open(&dir).unwrap();
            store.set_firm_name("First LLP", "actor-a").unwrap();
            store.set_firm_name("Second LLP", "actor-b").unwrap();
        }
        let store = FirmSettingsStore::open(&dir).unwrap();
        let s = store.set_firm_name("Third LLP", "actor-a").unwrap();
        assert_eq!(s.firm_name.as_deref(), Some("Third LLP"));
        assert_eq!(s.firm_name_actor.as_deref(), Some("actor-a"));
        let actors: Vec<&str> = s.firm_name_history.iter().map(|h| h.actor.as_str()).collect();
        assert_eq!(actors, ["actor-a", "actor-b", "actor-a"]);
        // Reopen again: history is durable and the stored record holds no firm names.
        let d = FirmSettingsStore::open(&dir).unwrap().read().unwrap();
        assert_eq!(d.firm_name_history.len(), 3);
        // History stores no names: a superseded name must not appear in the record.
        let history_json = serde_json::to_string(&d.firm_name_history).unwrap();
        assert!(!history_json.contains("First LLP"));
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn set_firm_name_refuses_invalid_input_without_write() {
        let dir = tmpdir();
        let store = FirmSettingsStore::open(&dir).unwrap();
        store.set_firm_name("Kept LLP", "actor-a").unwrap();
        assert!(matches!(store.set_firm_name("", "actor-a"), Err(SettingsError::Invalid(_))));
        assert!(matches!(store.set_firm_name("Ok", ""), Err(SettingsError::Invalid(_))));
        assert!(matches!(store.set_firm_name("Ok", "bad\nactor"), Err(SettingsError::Invalid(_))));
        let d = store.read().unwrap();
        assert_eq!(d.firm_name.as_deref(), Some("Kept LLP"));
        assert_eq!(d.firm_name_history.len(), 1);
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn legacy_record_without_history_decodes() {
        let dir = tmpdir();
        let store = FirmSettingsStore::open(&dir).unwrap();
        // Pre-history payload: only the two original fields.
        let legacy = br#"{"firm_name":"Old LLP","firm_name_actor":"actor-old"}"#;
        let record = store.seal(legacy).unwrap();
        fs::write(&store.path, &record).unwrap();
        let d = store.read().unwrap();
        assert_eq!(d.firm_name.as_deref(), Some("Old LLP"));
        assert!(d.firm_name_history.is_empty());
        // A new change appends to the (empty) history.
        let d = store.set_firm_name("New LLP", "actor-new").unwrap();
        assert_eq!(d.firm_name_history.len(), 1);
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn oversized_file_refused_before_decrypt() {
        let dir = tmpdir();
        let store = FirmSettingsStore::open(&dir).unwrap();
        store.set_firm_name("Safe LLP", "actor-a").unwrap();
        let before = fs::read(&store.path).unwrap();
        let big = vec![VERSION; MAX_RECORD + 1];
        fs::write(&store.path, &big).unwrap();
        assert_eq!(store.read().unwrap_err(), SettingsError::Corrupt);
        assert_eq!(store.set_firm_name("X", "actor-a").unwrap_err(), SettingsError::Corrupt);
        // Restore original bytes: the valid record is still readable after the refusal path.
        fs::write(&store.path, &before).unwrap();
        assert_eq!(store.read().unwrap().firm_name.as_deref(), Some("Safe LLP"));
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn oversized_write_refused_without_clobber() {
        let dir = tmpdir();
        let store = FirmSettingsStore::open(&dir).unwrap();
        // Realistic 32-hex actor ids and whole-second UTC times, so every entry has the same JSON width.
        let actor = |i: usize| format!("{:032x}", i + 1);
        let at = |i: usize| chrono::DateTime::from_timestamp(1_800_000_000 + i as i64 * 60, 0).unwrap();
        let settings = |n: usize| FirmSettings {
            firm_name: Some("Kept LLP".to_owned()),
            firm_name_actor: Some(actor(n.saturating_sub(1))),
            firm_name_history: (0..n).map(|i| FirmNameChange { actor: actor(i), changed_at: at(i) }).collect(),
            ..Default::default()
        };
        let record_len = |n: usize| 1 + NONCE_LEN + GCM_TAG_LEN + serde_json::to_vec(&settings(n)).unwrap().len();
        // Largest history whose record still fits the cap. Computed in memory: no writes.
        let mut n = 0;
        while record_len(n + 1) <= MAX_RECORD {
            n += 1;
        }
        // One write seeds the near-cap audit.
        store.update(|_| settings(n)).unwrap();
        let before = fs::read(&store.path).unwrap();
        assert_eq!(before.len(), record_len(n));
        assert!(before.len() <= MAX_RECORD);
        // The next change adds one entry of the same width, so it must exceed the cap.
        let err = store.set_firm_name("Next LLP", &actor(n)).unwrap_err();
        assert_eq!(err, SettingsError::TooLarge);
        // Refusal leaves the stored bytes and the decoded audit exactly as they were.
        assert_eq!(fs::read(&store.path).unwrap(), before, "refused write must not touch the record");
        let d = store.read().unwrap();
        assert_eq!(d.firm_name_history.len(), n);
        assert_eq!(d.firm_name_history.first().map(|h| h.actor.as_str()), Some(actor(0).as_str()));
        assert_eq!(d.firm_name_history.last().map(|h| h.actor.as_str()), Some(actor(n - 1).as_str()));
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn oversized_update_refused_bytes_unchanged() {
        let dir = tmpdir();
        let store = FirmSettingsStore::open(&dir).unwrap();
        store
            .update(|mut s| {
                s.firm_name = Some("Kept LLP".to_owned());
                s
            })
            .unwrap();
        let before = fs::read(&store.path).unwrap();
        // JSON with an empty name is the base; the name bytes fill the rest of the cap exactly.
        let named = |n: usize| FirmSettings { firm_name: Some("x".repeat(n)), ..FirmSettings::default() };
        let base = to_capped_json(&named(0)).unwrap().len();
        store.update(|_| named(JSON_CAP - base)).unwrap();
        let at_cap = fs::read(&store.path).unwrap();
        assert_eq!(at_cap.len(), MAX_RECORD);
        // One byte over the JSON cap: refused, and the stored record keeps its exact bytes.
        assert_eq!(store.update(|_| named(JSON_CAP - base + 1)).unwrap_err(), SettingsError::TooLarge);
        assert_eq!(fs::read(&store.path).unwrap(), at_cap, "refused update must not touch the record");
        assert_ne!(before, at_cap);
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn system_clock_fails_closed() {
        use std::time::{Duration, UNIX_EPOCH};
        assert!(utc_from_system_time(UNIX_EPOCH - Duration::from_secs(1)).is_err(), "pre-epoch must fail");
        let far = UNIX_EPOCH.checked_add(Duration::from_secs(1_000_000_000_000_000)).expect("representable by SystemTime");
        assert!(utc_from_system_time(far).is_err(), "beyond chrono range must fail");
        assert_eq!(utc_from_system_time(UNIX_EPOCH + Duration::from_secs(60)).unwrap().timestamp(), 60);
    }

    #[test]
    fn set_invitation_keeps_history_across_reopen_and_reset() {
        let dir = tmpdir();
        {
            let store = FirmSettingsStore::open(&dir).unwrap();
            store.set_firm_name("Firm LLP", "actor-n").unwrap();
            store.set_invitation(Some(("Subj".to_owned(), "Msg".to_owned())), "actor-a").unwrap();
        }
        let store = FirmSettingsStore::open(&dir).unwrap();
        let s = store.set_invitation(None, "actor-b").unwrap();
        assert_eq!(s.invite_subject, None);
        assert_eq!(s.invite_message, None);
        assert_eq!(s.invite_actor.as_deref(), Some("actor-b"));
        let actors: Vec<&str> = s.invite_history.iter().map(|h| h.actor.as_str()).collect();
        assert_eq!(actors, ["actor-a", "actor-b"]);
        // Name and its history are untouched by the invitation writes.
        assert_eq!(s.firm_name.as_deref(), Some("Firm LLP"));
        assert_eq!(s.firm_name_history.len(), 1);
        // Reopen: the audit is durable and holds no invitation text.
        let d = FirmSettingsStore::open(&dir).unwrap().read().unwrap();
        assert_eq!(d.invite_history.len(), 2);
        let json = serde_json::to_string(&d.invite_history).unwrap();
        assert!(!json.contains("Subj") && !json.contains("Msg"));
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn set_invitation_refuses_invalid_input_without_write() {
        let dir = tmpdir();
        let store = FirmSettingsStore::open(&dir).unwrap();
        store.set_invitation(Some(("Kept".to_owned(), "Kept".to_owned())), "actor-a").unwrap();
        let before = fs::read(&store.path).unwrap();
        let bad_subject = Some(("".to_owned(), "Ok".to_owned()));
        let bad_field = Some(("Ok".to_owned(), "{unknown}".to_owned()));
        assert!(matches!(store.set_invitation(bad_subject, "actor-a"), Err(SettingsError::Invalid(_))));
        assert!(matches!(store.set_invitation(bad_field, "actor-a"), Err(SettingsError::Invalid(_))));
        assert!(matches!(store.set_invitation(None, ""), Err(SettingsError::Invalid(_))));
        assert_eq!(fs::read(&store.path).unwrap(), before, "refused write must not touch the record");
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn legacy_record_without_invite_history_decodes() {
        let dir = tmpdir();
        let store = FirmSettingsStore::open(&dir).unwrap();
        let legacy = br#"{"firm_name":"Old LLP","invite_subject":"S","invite_message":"M","invite_actor":"a"}"#;
        fs::write(&store.path, store.seal(legacy).unwrap()).unwrap();
        let d = store.read().unwrap();
        assert_eq!(d.invite_subject.as_deref(), Some("S"));
        assert!(d.invite_history.is_empty());
        let d = store.set_invitation(None, "actor-new").unwrap();
        assert_eq!(d.invite_history.len(), 1);
        assert_eq!(d.firm_name.as_deref(), Some("Old LLP"));
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn oversized_invite_write_refused_without_clobber() {
        let dir = tmpdir();
        let store = FirmSettingsStore::open(&dir).unwrap();
        let actor = |i: usize| format!("{:032x}", i + 1);
        let at = |i: usize| chrono::DateTime::from_timestamp(1_800_000_000 + i as i64 * 60, 0).unwrap();
        let settings = |n: usize| FirmSettings {
            firm_name: Some("Kept LLP".to_owned()),
            invite_subject: Some("S".to_owned()),
            invite_message: Some("M".to_owned()),
            invite_actor: Some(actor(n.saturating_sub(1))),
            invite_history: (0..n).map(|i| InviteChange { actor: actor(i), changed_at: at(i) }).collect(),
            ..Default::default()
        };
        let record_len = |n: usize| 1 + NONCE_LEN + GCM_TAG_LEN + serde_json::to_vec(&settings(n)).unwrap().len();
        let mut n = 0;
        while record_len(n + 1) <= MAX_RECORD {
            n += 1;
        }
        store.update(|_| settings(n)).unwrap();
        let before = fs::read(&store.path).unwrap();
        let text = Some(("S".to_owned(), "M".to_owned()));
        assert_eq!(store.set_invitation(text, &actor(n)).unwrap_err(), SettingsError::TooLarge);
        assert_eq!(fs::read(&store.path).unwrap(), before, "refused write must not touch the record");
        let d = store.read().unwrap();
        assert_eq!(d.invite_history.len(), n);
        assert_eq!(d.invite_history.first().map(|h| h.actor.as_str()), Some(actor(0).as_str()));
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn legacy_record_without_details_fields_decodes() {
        let dir = tmpdir();
        let store = FirmSettingsStore::open(&dir).unwrap();
        fs::write(&store.path, store.seal(br#"{"firm_name":"Old LLP"}"#).unwrap()).unwrap();
        let d = store.read().unwrap();
        assert!(d.firm_address.is_none() && d.lawyers.is_empty() && d.details_history.is_empty());
        fs::remove_dir_all(dir).ok();
    }

    fn draft(name: &str, lso: &str, phone: &str, email: &str) -> LawyerDraft {
        LawyerDraft { name: name.into(), lso_number: lso.into(), phone: phone.into(), email: email.into() }
    }

    #[test]
    fn address_and_lawyers_round_trip_and_isolate_edits() {
        let dir = tmpdir();
        let store = FirmSettingsStore::open(&dir).unwrap();
        store.set_firm_address("1 Main St\r\nToronto, ON", &None, "actor-a").unwrap();
        let (_, id1) = store.add_lawyer(&draft("Ada Lovelace", "12345A", "416-555-0100", "ada@example.com"), "actor-a").unwrap();
        let (_, id2) = store.add_lawyer(&draft("Grace Hopper", "P67890", "+1 416 555 0101", "grace@example.com"), "actor-a").unwrap();
        let d = FirmSettingsStore::open(&dir).unwrap().read().unwrap();
        assert_eq!(d.firm_address.as_deref(), Some("1 Main St\nToronto, ON"));
        assert_eq!(d.lawyers.len(), 2);
        assert_eq!(d.details_history.iter().map(|h| h.action.as_str()).collect::<Vec<_>>(), ["address_set", "lawyer_added", "lawyer_added"]);
        assert_eq!(d.details_history[1].lawyer_id.as_deref(), Some(id1.as_str()));
        let first = LawyerDraft::from_lawyer(&d.lawyers[0]);
        store.update_lawyer(&id1, &first, &draft("Ada L.", "12345A", "416-555-0100", "ada@example.com"), "actor-b").unwrap();
        let d = store.read().unwrap();
        assert_eq!(d.lawyers[0].name, "Ada L.");
        assert_eq!(d.lawyers[1].name, "Grace Hopper");
        let current = LawyerDraft::from_lawyer(&d.lawyers[0]);
        assert!(matches!(
            store.update_lawyer(&id1, &first, &draft("X", "12345A", "416-555-0100", "ada@example.com"), "actor-b"),
            Err(SettingsError::Stale)
        ));
        assert!(matches!(store.set_firm_address("2 Other St", &None, "actor-b"), Err(SettingsError::Stale)));
        assert_eq!(store.remove_lawyer(&id2, &LawyerDraft::from_lawyer(&d.lawyers[1]), "actor-b").unwrap().lawyers.len(), 1);
        assert_eq!(LawyerDraft::from_lawyer(&store.read().unwrap().lawyers[0]), current);
        assert_eq!(store.read().unwrap().details_history.last().map(|h| h.action.as_str()), Some("lawyer_removed"));
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn duplicate_lso_refused_case_insensitive() {
        let dir = tmpdir();
        let store = FirmSettingsStore::open(&dir).unwrap();
        let (_, id1) = store.add_lawyer(&draft("Ada", "12345A", "416-555-0100", "ada@example.com"), "actor-a").unwrap();
        assert!(matches!(store.add_lawyer(&draft("Other", "12345A", "416-555-0101", "o@example.com"), "actor-a"), Err(SettingsError::DuplicateLso)));
        let (_, id2) = store.add_lawyer(&draft("Grace", "P67890", "416-555-0101", "g@example.com"), "actor-a").unwrap();
        let d = store.read().unwrap();
        assert!(matches!(
            store.update_lawyer(
                &id2,
                &LawyerDraft::from_lawyer(&d.lawyers[1]),
                &draft("Grace", "12345A", "416-555-0101", "g@example.com"),
                "actor-a"
            ),
            Err(SettingsError::DuplicateLso)
        ));
        // Editing the owner itself to the same number is allowed.
        assert!(
            store
                .update_lawyer(&id1, &LawyerDraft::from_lawyer(&d.lawyers[0]), &draft("Ada", "12345A", "416-555-0100", "ada@example.com"), "actor-a")
                .is_ok()
        );
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn legacy_record_with_name_and_invite_kept_after_lawyer_save() {
        let dir = tmpdir();
        let store = FirmSettingsStore::open(&dir).unwrap();
        fs::write(&store.path, store.seal(br#"{"firm_name":"Old LLP","invite_subject":"Hi","invite_message":"Body"}"#).unwrap()).unwrap();
        store.add_lawyer(&draft("Ada", "12345A", "416-555-0100", "ada@example.com"), "actor-a").unwrap();
        let d = store.read().unwrap();
        assert_eq!(d.firm_name.as_deref(), Some("Old LLP"));
        assert_eq!(d.invite_subject.as_deref(), Some("Hi"));
        assert_eq!(d.lawyers.len(), 1);
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn invalid_details_refused_without_write() {
        let dir = tmpdir();
        let store = FirmSettingsStore::open(&dir).unwrap();
        store.set_firm_address("1 Main St", &None, "actor-a").unwrap();
        let before = fs::read(&store.path).unwrap();
        fn expect_field<T: std::fmt::Debug>(r: Result<T, SettingsError>, field: &str, msg: &str) {
            assert!(matches!(r, Err(SettingsError::InvalidField(ref e)) if e.field == field && e.message == msg), "{r:?}");
        }
        expect_field(store.set_firm_address("", &Some("1 Main St".into()), "actor-a"), "address", "Address is required.");
        expect_field(
            store.set_firm_address("a\nb\nc\nd\ne\nf", &Some("1 Main St".into()), "actor-a"),
            "address",
            "Address must be 5 lines or fewer.",
        );
        expect_field(store.add_lawyer(&draft("", "12345A", "416-555-0100", "a@example.com"), "actor-a"), "name", "Lawyer is required.");
        expect_field(
            store.add_lawyer(&draft("Ada", "bad", "416-555-0100", "a@example.com"), "actor-a"),
            "lso_number",
            "LSO number must be 4 to 8 digits with a leading P or a final capital letter, for example 12345A or P12345.",
        );
        expect_field(
            store.add_lawyer(&draft("Ada", "12345A", "123", "a@example.com"), "actor-a"),
            "phone",
            "Telephone must have 7 to 15 digits before an optional e or x extension, using only digits, spaces, +, parentheses, hyphens and dots.",
        );
        expect_field(
            store.add_lawyer(&draft("Ada", "12345A", "416-555-0100", "not-an-email"), "actor-a"),
            "email",
            "Email must look like name@example.com.",
        );
        assert_eq!(fs::read(&store.path).unwrap(), before);
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn one_save_records_only_the_parts_that_changed() {
        let dir = tmpdir();
        let store = FirmSettingsStore::open(&dir).unwrap();
        let ada = draft("Ada", "12345A", "416-555-0100", "ada@example.com");
        let first = FirmDetails { name: Some("Law LLP".into()), address: Some("1 Main St".into()), lawyers: vec![] };
        store.save_details(&FirmDetails::default(), first, Some(&ada), "actor-a").unwrap();
        let actions = |s: &FirmSettings| s.details_history.iter().map(|h| h.action.clone()).collect::<Vec<_>>();
        let saved = store.read().unwrap();
        assert_eq!((actions(&saved), saved.firm_name_history.len()), (vec!["address_set".to_owned(), "lawyer_added".to_owned()], 1));
        let was = store.details().unwrap();
        let same = store.save_details(&was, was.clone(), None, "actor-b").unwrap();
        assert_eq!((actions(&same).len(), same.firm_name_history.len()), (2, 1), "nothing changed");
        // The form cannot remove a lawyer or the address, also when the request says so.
        for new in [FirmDetails { lawyers: vec![], ..was.clone() }, FirmDetails { address: None, ..was.clone() }] {
            assert_eq!(store.save_details(&was, new, None, "actor-b").unwrap_err(), SettingsError::Stale);
        }
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn an_invitation_stays_until_the_first_visit() {
        let dir = tmpdir();
        let store = FirmSettingsStore::open(&dir).unwrap();
        store.record_invite("ada", false).unwrap();
        store.record_invite("bo", true).unwrap();
        store.record_invite("ada", true).unwrap();
        let invites = store.read().unwrap().member_invites;
        assert_eq!(invites.iter().map(|i| (i.user_id.as_str(), i.sent)).collect::<Vec<_>>(), [("bo", true), ("ada", true)]);
        store.record_visit("bo").unwrap();
        // A member who has no invitation is recorded too.
        store.record_visit("cy").unwrap();
        let before = fs::read(&store.path).unwrap();
        store.record_visit("bo").unwrap();
        assert_eq!(fs::read(&store.path).unwrap(), before, "a later visit writes nothing");
        assert_eq!(store.read().unwrap().member_invites.len(), 1);
        for id in ["bo", "cy"] {
            store.record_invite(id, false).unwrap();
        }
        assert_eq!(fs::read(&store.path).unwrap(), before, "a person who uses Linchpin does not wait for an invitation");
        fs::remove_dir_all(dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn key_file_mode_is_0600() {
        use std::os::unix::fs::MetadataExt as _;
        let dir = tmpdir();
        let store = FirmSettingsStore::open(&dir).unwrap();
        let _ = store.read().unwrap();
        let key_path = dir.join(KEY_FILE);
        let meta = fs::metadata(&key_path).unwrap();
        assert_eq!(meta.mode() & 0o777, 0o600, "firm.key must be mode 0600");
        fs::remove_dir_all(dir).ok();
    }
}
