//! Local-only PDF preparation for #118 and #164. Nothing here sends, uploads or calls a service.
//!
//! This is not `linchpin-sign-workflow`: that crate models the older remote draft flow, and
//! #118 must not use it. Every mutation clears the review, so a review always matches the draft.
//! Saved drafts state their version (`DRAFT_VERSION`); this build never overwrites or discards
//! a draft that states a version it does not support.

use crate::geometry::{MIN_FIELD_PT, PageBox, PdfRect, same_position};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    EmptyPdf,
    NotPdf,
    EmptyName,
    InvalidEmail,
    NoFields,
    UnknownRecipient(u32),
    UnknownField(u32),
    UnassignedField(u32),
    UnplacedField(u32),
    PageGeometryUnavailable(u32),
    PlacementOutsidePage(u32),
    PlacementTooSmall(u32),
    UnsupportedVersion(u64),
    NoReview,
    IdsExhausted,
    DigestMismatch,
    Locked,
    Io(String),
    Format(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::EmptyPdf => write!(f, "The PDF file is empty."),
            Error::NotPdf => write!(f, "The file does not start with a PDF header."),
            Error::EmptyName => write!(f, "The recipient name is empty."),
            Error::InvalidEmail => write!(f, "The recipient email contains unsupported characters or is too long."),
            Error::NoFields => write!(f, "Add at least one field before review."),
            Error::UnknownRecipient(id) => write!(f, "Recipient {id} does not exist."),
            Error::UnknownField(id) => write!(f, "Field {id} does not exist."),
            Error::UnassignedField(id) => write!(f, "Field {id} has no recipient."),
            Error::PageGeometryUnavailable(page) => write!(f, "Page {page} geometry is not available. Load and check the PDF before placing fields."),
            Error::UnplacedField(id) => {
                write!(f, "Field {id} has no placement. Place it on the page before review.")
            }
            Error::PlacementOutsidePage(id) => write!(f, "Field {id} does not fit inside the page."),
            Error::PlacementTooSmall(id) => {
                write!(f, "Field {id} is smaller than the minimum {}x{} points.", MIN_FIELD_PT.0, MIN_FIELD_PT.1)
            }
            Error::UnsupportedVersion(v) => write!(f, "Saved draft version {v} is not supported by this build."),
            Error::NoReview => write!(f, "Review the draft before sending."),
            Error::IdsExhausted => write!(f, "No more ids are available in this draft."),
            Error::DigestMismatch => write!(f, "The PDF does not match the saved draft."),
            Error::Locked => write!(f, "This draft is open in another Linchpin Sign window."),
            Error::Io(e) => write!(f, "Local file error: {e}"),
            Error::Format(e) => write!(f, "Saved draft is not readable: {e}"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

pub type Digest32 = [u8; 32];

/// An immutable local PDF. Only an explicit confirmed submission can upload these bytes.
/// `bytes` is behind an `Arc` so the preview pane can share it without copying.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pdf {
    name: String,
    bytes: Arc<Vec<u8>>,
    digest: Digest32,
}

impl Pdf {
    pub fn from_bytes(name: String, bytes: Vec<u8>) -> Result<Self> {
        if bytes.is_empty() {
            return Err(Error::EmptyPdf);
        }
        if !bytes.starts_with(b"%PDF-") {
            return Err(Error::NotPdf);
        }
        let digest = Sha256::digest(&bytes).into();
        Ok(Self { name, bytes: Arc::new(bytes), digest })
    }

    pub fn load(path: &Path) -> Result<Self> {
        let bytes = fs::read(path).map_err(|e| Error::Io(e.to_string()))?;
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        Self::from_bytes(name, bytes)
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn size(&self) -> usize {
        self.bytes.len()
    }

    pub fn digest(&self) -> Digest32 {
        self.digest
    }

    /// The PDF bytes shared by reference. Use this to pass the bytes to the preview pane
    /// without copying them.
    pub fn bytes(&self) -> &Arc<Vec<u8>> {
        &self.bytes
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recipient {
    pub id: u32,
    pub name: String,
    /// Contact email for the later sending boundary. Empty until set, and an empty email
    /// stays allowed for local preparation.
    #[serde(default)]
    pub email: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FieldKind {
    Signature,
    Initials,
    Date,
}

/// A draft field. `page` is 1-based; this build does not read the PDF page count. A field
/// carries no placement until it is placed, and an unplaced field cannot be reviewed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Field {
    pub id: u32,
    pub page: u32,
    pub kind: FieldKind,
    pub recipient: Option<u32>,
    /// Set once the field sits on its page; `None` until then.
    pub placement: Option<Placement>,
}

/// Where a field sits: a rectangle relative to the page's crop box origin, in unrotated PDF
/// user space (y up), plus the user unit it was stated in. Placement is fully validated when
/// it is set against the page's [`PageBox`]; a saved draft is re-checked only for what is
/// decidable without the page's geometry: finite values, a normalized rectangle and a
/// positive user unit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
    /// User units per point, as stated when the field was placed.
    pub user_unit: f64,
}

/// What the reviewer saw. Any later edit makes it stale and it is dropped.
#[derive(Debug, Clone, PartialEq)]
pub struct Review {
    pub name: String,
    pub size: usize,
    pub digest: Digest32,
    pub recipients: Vec<Recipient>,
    pub fields: Vec<Field>,
    pub message: String,
    pub destination: String,
}

/// The draft format version this build writes. Reading accepts this version, version 2 —
/// whose placements are kept and whose missing email defaults to empty — and the versionless
/// legacy drafts from before #164, which load fields as not placed.
pub const DRAFT_VERSION: u64 = 3;

/// Local byte limit on contact input; full address validation belongs to the service.
const MAX_EMAIL_LEN: usize = 254;

/// Field operations shared by native controls and headless callers. Page metadata is
/// derived from the selected PDF, never supplied by the command itself.
#[derive(Debug, Clone, Copy)]
pub enum FieldCommand {
    Place { field: u32, rect: PdfRect },
    Delete { field: u32 },
    Unplace { field: u32 },
}

/// The saved draft. The PDF itself is not stored; reopen checks it by digest.
#[derive(Debug, Serialize, Deserialize)]
struct Record {
    version: Option<u64>,
    pdf_digest: Digest32,
    recipients: Vec<Recipient>,
    fields: Vec<Field>,
    message: String,
    destination: String,
}

#[derive(Debug)]
pub struct Preparation {
    pdf: Pdf,
    recipients: Vec<Recipient>,
    fields: Vec<Field>,
    message: String,
    destination: String,
    review: Option<Review>,
    next_id: u32,
    draft_path: Option<PathBuf>,
    autosave_error: Option<Error>,
    page_boxes: BTreeMap<u32, PageBox>,
}

impl Preparation {
    pub fn new(pdf: Pdf) -> Self {
        Self {
            pdf,
            recipients: Vec::new(),
            fields: Vec::new(),
            message: String::new(),
            destination: String::new(),
            review: None,
            next_id: 1,
            draft_path: None,
            autosave_error: None,
            page_boxes: BTreeMap::new(),
        }
    }

    /// Autosaves to `path` after every edit. The caller picks the path; the model picks none.
    pub fn with_autosave(mut self, path: PathBuf) -> Self {
        self.draft_path = Some(path);
        self
    }

    /// The last autosave failure, cleared by the next successful autosave.
    pub fn autosave_error(&self) -> Option<&Error> {
        self.autosave_error.as_ref()
    }

    pub fn pdf(&self) -> &Pdf {
        &self.pdf
    }

    pub fn recipients(&self) -> &[Recipient] {
        &self.recipients
    }

    pub fn fields(&self) -> &[Field] {
        &self.fields
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn destination(&self) -> &str {
        &self.destination
    }

    /// The review, only while no edit has happened since it was made.
    pub fn review_snapshot(&self) -> Option<&Review> {
        self.review.as_ref()
    }

    pub fn add_recipient(&mut self, name: &str) -> Result<u32> {
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::EmptyName);
        }
        let id = self.next().ok_or(Error::IdsExhausted)?;
        self.recipients.push(Recipient { id, name: name.to_owned(), email: String::new() });
        self.edited();
        Ok(id)
    }

    /// Sets a recipient's contact email. Input is trimmed; an empty email is allowed for
    /// local preparation (the sending boundary will require a nonempty valid address), but
    /// control characters and more than [`MAX_EMAIL_LEN`] bytes are refused. Like every
    /// edit, it clears the review and autosaves.
    pub fn set_recipient_email(&mut self, id: u32, email: &str) -> Result<()> {
        let recipient = self.recipients.iter_mut().find(|r| r.id == id).ok_or(Error::UnknownRecipient(id))?;
        validate_email_shape(email)?;
        let email = email.trim();
        recipient.email = email.to_owned();
        self.edited();
        Ok(())
    }

    pub fn add_field(&mut self, page: u32, kind: FieldKind) -> Result<u32> {
        if page == 0 {
            return Err(Error::Format("field page must start at 1".to_owned()));
        }
        let id = self.next().ok_or(Error::IdsExhausted)?;
        self.fields.push(Field { id, page, kind, recipient: None, placement: None });
        self.edited();
        Ok(id)
    }

    pub fn assign(&mut self, field: u32, recipient: u32) -> Result<()> {
        if !self.recipients.iter().any(|r| r.id == recipient) {
            return Err(Error::UnknownRecipient(recipient));
        }
        let f = self.fields.iter_mut().find(|f| f.id == field).ok_or(Error::UnknownField(field))?;
        f.recipient = Some(recipient);
        self.edited();
        Ok(())
    }

    pub fn execute_field(&mut self, command: FieldCommand) -> Result<()> {
        match command {
            FieldCommand::Place { field, rect } => {
                let page = self.fields.iter().find(|f| f.id == field).ok_or(Error::UnknownField(field))?.page;
                self.set_placement(field, self.page_geometry(page)?, rect)
            }
            FieldCommand::Delete { field } => self.remove_field(field),
            FieldCommand::Unplace { field } => self.clear_placement(field),
        }
    }

    /// Places a field with the page geometry it must fit. `rect` is absolute PDF user space
    /// (y up); it is stored crop-relative and unrotated, with the page's user unit. The rect
    /// must be finite and normalized, lie inside the page's crop box, and be at least
    /// [`MIN_FIELD_PT`] in displayed points for the page's rotation. The `page_box` must be
    /// the field's own page; the model cannot read the PDF to check that.
    pub fn set_placement(&mut self, field: u32, page_box: PageBox, rect: PdfRect) -> Result<()> {
        let f = self.fields.iter_mut().find(|f| f.id == field).ok_or(Error::UnknownField(field))?;
        let bounded = page_box.clamp(rect).ok_or_else(|| Error::Format("Placement must be a finite positive rectangle.".into()))?;
        if !same_position(page_box.to_percent(rect), page_box.to_percent(bounded)) {
            return Err(Error::PlacementOutsidePage(field));
        }
        let rect = bounded;
        let [cx0, cy0, _, _] = page_box.crop();
        let placement = Placement { x0: rect.x0 - cx0, y0: rect.y0 - cy0, x1: rect.x1 - cx0, y1: rect.y1 - cy0, user_unit: page_box.user_unit() };
        validate_placement(field, &placement, page_box)?;
        let page = f.page;
        f.placement = Some(placement);
        self.page_boxes.insert(page, page_box);
        self.edited();
        Ok(())
    }

    /// Bind page metadata derived from this preparation's immutable PDF. Metadata is not
    /// persisted: a reopened draft must be checked against the PDF again before review.
    pub fn set_page_geometry(&mut self, page: u32, page_box: PageBox) -> Result<()> {
        if page == 0 {
            return Err(Error::Format("page must start at 1".into()));
        }
        if self.page_boxes.insert(page, page_box).is_some_and(|previous| previous != page_box) {
            self.review = None;
        }
        Ok(())
    }

    pub fn page_geometry(&self, page: u32) -> Result<PageBox> {
        self.page_boxes.get(&page).copied().ok_or(Error::PageGeometryUnavailable(page))
    }

    /// Validated absolute PDF rectangle for drawing, review and service conversion.
    pub fn field_rect(&self, field: u32) -> Result<PdfRect> {
        let field = self.fields.iter().find(|f| f.id == field).ok_or(Error::UnknownField(field))?;
        let placement = field.placement.as_ref().ok_or(Error::UnplacedField(field.id))?;
        let page = self.page_geometry(field.page)?;
        validate_placement(field.id, placement, page)?;
        let [x, y, _, _] = page.crop();
        Ok(PdfRect { x0: placement.x0 + x, y0: placement.y0 + y, x1: placement.x1 + x, y1: placement.y1 + y })
    }

    pub fn remove_field(&mut self, field: u32) -> Result<()> {
        let index = self.fields.iter().position(|f| f.id == field).ok_or(Error::UnknownField(field))?;
        self.fields.remove(index);
        self.edited();
        Ok(())
    }

    /// Removes a field's placement. Clearing an unplaced field changes nothing, so it is
    /// not an edit: the review and the autosave are left alone.
    pub fn clear_placement(&mut self, field: u32) -> Result<()> {
        let f = self.fields.iter_mut().find(|f| f.id == field).ok_or(Error::UnknownField(field))?;
        if f.placement.is_some() {
            f.placement = None;
            self.edited();
        }
        Ok(())
    }

    pub fn set_message(&mut self, message: String) {
        self.message = message;
        self.edited();
    }

    pub fn set_destination(&mut self, destination: String) {
        self.destination = destination;
        self.edited();
    }

    /// Makes a review from the current draft. Fails while any field has no recipient or no
    /// placement.
    pub fn review(&mut self) -> Result<&Review> {
        if self.fields.is_empty() {
            return Err(Error::NoFields);
        }
        if let Some(f) = self.fields.iter().find(|f| f.recipient.is_none()) {
            return Err(Error::UnassignedField(f.id));
        }
        if let Some(f) = self.fields.iter().find(|f| f.placement.is_none()) {
            return Err(Error::UnplacedField(f.id));
        }
        for field in &self.fields {
            let page = self.page_geometry(field.page)?;
            if let Some(placement) = &field.placement {
                validate_placement(field.id, placement, page)?;
            }
        }
        self.review = Some(Review {
            name: self.pdf.name().to_owned(),
            size: self.pdf.size(),
            digest: self.pdf.digest(),
            recipients: self.recipients.clone(),
            fields: self.fields.clone(),
            message: self.message.clone(),
            destination: self.destination.clone(),
        });
        self.review.as_ref().ok_or(Error::NoReview)
    }

    /// Writes the draft to a local file: temp file, then rename. No review is needed.
    /// Refuses to replace an existing draft that states an unsupported version.
    pub fn save(&self, path: &Path) -> Result<()> {
        refuse_unsupported_draft(path)?;
        validate(&self.recipients, &self.fields)?;
        let record = Record {
            version: Some(DRAFT_VERSION),
            pdf_digest: self.pdf.digest(),
            recipients: self.recipients.clone(),
            fields: self.fields.clone(),
            message: self.message.clone(),
            destination: self.destination.clone(),
        };
        let json = serde_json::to_vec_pretty(&record).map_err(|e| Error::Format(e.to_string()))?;
        write_replace(path, &json)
    }

    /// Retries the autosave to the draft path. Clears `autosave_error` on success; sets it on failure.
    pub fn retry_autosave(&mut self) -> Result<()> {
        let Some(path) = self.draft_path.clone() else {
            return Err(Error::Format("no autosave path is set".to_owned()));
        };
        match self.save(&path) {
            Ok(()) => {
                self.autosave_error = None;
                Ok(())
            }
            Err(error) => {
                self.autosave_error = Some(error.clone());
                Err(error)
            }
        }
    }

    /// Reopens a saved draft for the given PDF. The review is not restored: review again.
    /// The reopened draft keeps autosaving to `path`. Legacy drafts (versionless or 1) load
    /// with their fields not placed; version 2 keeps its placements and defaults a missing
    /// email to empty; drafts that state an unsupported version are refused.
    pub fn reopen(pdf: Pdf, path: &Path) -> Result<Self> {
        let bytes = fs::read(path).map_err(|e| Error::Io(e.to_string()))?;
        let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| Error::Format(e.to_string()))?;
        check_version(&value)?;
        let mut record: Record = serde_json::from_value(value).map_err(|e| Error::Format(e.to_string()))?;
        if record.version.is_none_or(|v| v < 2) {
            for field in &mut record.fields {
                field.placement = None;
            }
        }
        if record.pdf_digest != pdf.digest() {
            return Err(Error::DigestMismatch);
        }
        let next_id = validate(&record.recipients, &record.fields)?;
        Ok(Self {
            pdf,
            recipients: record.recipients,
            fields: record.fields,
            message: record.message,
            destination: record.destination,
            review: None,
            next_id,
            draft_path: Some(path.to_path_buf()),
            autosave_error: None,
            page_boxes: BTreeMap::new(),
        })
    }

    /// Deletes the local draft file. The PDF is not touched. Refuses to remove a draft that
    /// states an unsupported version, so a newer build's draft is never deleted here.
    pub fn discard(path: &Path) -> Result<()> {
        refuse_unsupported_draft(path)?;
        fs::remove_file(path).map_err(|e| Error::Io(e.to_string()))
    }

    /// `None` once every id is used. Ids start at 1, so 0 marks exhaustion and is never issued.
    fn next(&mut self) -> Option<u32> {
        let id = self.next_id;
        if id == 0 {
            return None;
        }
        self.next_id = id.checked_add(1).unwrap_or(0);
        Some(id)
    }

    fn edited(&mut self) {
        self.review = None;
        if let Some(path) = &self.draft_path {
            self.autosave_error = self.save(path).err();
        }
    }
}

/// An operating-system exclusive lock on a draft's `<draft>.lock` sidecar. Drop releases it.
/// The sidecar is never deleted: existence is not ownership, the live lock is.
#[derive(Debug)]
pub struct DraftLock {
    /// Held only so dropping the struct closes the file and releases the OS lock.
    _file: fs::File,
}

impl DraftLock {
    /// Takes ownership of `draft`. A live lock elsewhere returns `Error::Locked`; any other
    /// failure returns `Error::Io`, so callers fail closed.
    pub fn acquire(draft: &Path) -> Result<Self> {
        let sidecar = lock_path(draft);
        let file = fs::OpenOptions::new().create(true).read(true).write(true).truncate(false).open(&sidecar).map_err(|e| Error::Io(e.to_string()))?;
        match file.try_lock() {
            Ok(()) => Ok(Self { _file: file }),
            Err(std::fs::TryLockError::WouldBlock) => Err(Error::Locked),
            Err(std::fs::TryLockError::Error(e)) => Err(Error::Io(e.to_string())),
        }
    }
}

/// Appends `.lock` to the full draft file name.
fn lock_path(draft: &Path) -> PathBuf {
    let mut path = draft.as_os_str().to_os_string();
    path.push(".lock");
    PathBuf::from(path)
}

/// The per-user draft path for an opened PDF, in the platform data folder. Never beside the PDF.
/// The folder is created if missing. Fails with `Error::Io` when no home or data folder is set.
pub fn local_draft_path(pdf_path: &Path, digest: Digest32) -> Result<PathBuf> {
    local_draft_path_in_data_dir(&draft_data_root()?, pdf_path, digest)
}

/// The legacy and current paths for one canonical PDF and its bytes, without filesystem changes.
pub fn local_draft_paths(pdf_path: &Path, digest: Digest32) -> Result<[PathBuf; 2]> {
    let canonical = fs::canonicalize(pdf_path).map_err(|e| Error::Io(e.to_string()))?;
    let data_dir = draft_data_root()?;
    Ok([
        draft_file(&data_dir.join("LinchpinSign").join("drafts"), &canonical, digest),
        draft_file(&data_dir.join("Linchpin Sign").join("drafts"), &canonical, digest),
    ])
}

/// Resolves and exclusively owns a local draft. The legacy lock also guards path selection.
pub fn lock_local_draft(pdf_path: &Path, digest: Digest32) -> Result<(PathBuf, DraftLock)> {
    lock_local_draft_in_data_dir(&draft_data_root()?, pdf_path, digest)
}

fn lock_local_draft_in_data_dir(data_dir: &Path, pdf_path: &Path, digest: Digest32) -> Result<(PathBuf, DraftLock)> {
    let canonical = fs::canonicalize(pdf_path).map_err(|e| Error::Io(e.to_string()))?;
    let legacy_root = data_dir.join("LinchpinSign").join("drafts");
    fs::create_dir_all(&legacy_root).map_err(|e| Error::Io(e.to_string()))?;
    let legacy = draft_file(&legacy_root, &canonical, digest);
    let selection = DraftLock::acquire(&legacy)?;
    if legacy.try_exists().map_err(|e| Error::Io(e.to_string()))? {
        return Ok((legacy, selection));
    }

    let new_root = data_dir.join("Linchpin Sign").join("drafts");
    fs::create_dir_all(&new_root).map_err(|e| Error::Io(e.to_string()))?;
    let draft = draft_file(&new_root, &canonical, digest);
    let lock = DraftLock::acquire(&draft)?;
    drop(selection);
    Ok((draft, lock))
}

fn local_draft_path_in_data_dir(data_dir: &Path, pdf_path: &Path, digest: Digest32) -> Result<PathBuf> {
    let canonical = fs::canonicalize(pdf_path).map_err(|e| Error::Io(e.to_string()))?;
    let legacy = draft_file(&data_dir.join("LinchpinSign").join("drafts"), &canonical, digest);
    if legacy.try_exists().map_err(|e| Error::Io(e.to_string()))? {
        return Ok(legacy);
    }
    let root = data_dir.join("Linchpin Sign").join("drafts");
    fs::create_dir_all(&root).map_err(|e| Error::Io(e.to_string()))?;
    Ok(draft_file(&root, &canonical, digest))
}

/// Like `local_draft_path`, but under `root`. The name is the SHA-256 of the canonical PDF path
/// plus the PDF digest, so the same file and bytes always map to the same draft.
pub fn local_draft_path_in(root: &Path, pdf_path: &Path, digest: Digest32) -> Result<PathBuf> {
    let canonical = fs::canonicalize(pdf_path).map_err(|e| Error::Io(e.to_string()))?;
    fs::create_dir_all(root).map_err(|e| Error::Io(e.to_string()))?;
    Ok(draft_file(root, &canonical, digest))
}

fn draft_file(root: &Path, canonical_pdf: &Path, digest: Digest32) -> PathBuf {
    let path_id = Sha256::digest(canonical_pdf.as_os_str().as_encoded_bytes());
    root.join(format!("{}-{}.json", hex(&path_id), hex(&digest)))
}

fn draft_data_root() -> Result<PathBuf> {
    let base = if cfg!(target_os = "macos") {
        env_dir("HOME")?.join("Library").join("Application Support")
    } else if cfg!(windows) {
        env_dir("LOCALAPPDATA")?
    } else {
        // XDG says a relative XDG_DATA_HOME is invalid and must be ignored.
        match env_dir("XDG_DATA_HOME").ok().filter(|d| d.is_absolute()) {
            Some(dir) => dir,
            None => env_dir("HOME")?.join(".local").join("share"),
        }
    };
    Ok(base)
}

fn env_dir(name: &str) -> Result<PathBuf> {
    match std::env::var_os(name) {
        Some(value) if !value.is_empty() => Ok(PathBuf::from(value)),
        _ => Err(Error::Io(format!("{name} is not set"))),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Write an owner-only staging file, sync it, then rename it into place. A failed write or
/// rename leaves the existing draft untouched.
pub(crate) fn write_replace(path: &Path, bytes: &[u8]) -> Result<()> {
    let name = path.file_name().and_then(|name| name.to_str()).ok_or_else(|| Error::Io("draft path has no file name".to_owned()))?;
    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let (temp, mut file) = create_staging(path, name)?;
    let staged = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = staged {
        let _ = fs::remove_file(&temp);
        return Err(Error::Io(error.to_string()));
    }
    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(Error::Io(error.to_string()));
    }
    sync_dir(parent)
}

/// Creates a new staging file next to `path`. On Unix it is created owner-only (0600).
fn create_staging(path: &Path, name: &str) -> Result<(PathBuf, fs::File)> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    for attempt in 0..100 {
        let candidate = path.with_file_name(format!(".{name}.{}.{attempt}.tmp", std::process::id()));
        match options.open(&candidate) {
            Ok(file) => return Ok((candidate, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(Error::Io(error.to_string())),
        }
    }
    Err(Error::Io("could not create local draft staging file".to_owned()))
}

/// Makes a rename durable on Unix.
#[cfg(unix)]
fn sync_dir(dir: &Path) -> Result<()> {
    let handle = fs::File::open(dir).map_err(|e| Error::Io(e.to_string()))?;
    handle.sync_all().map_err(|e| Error::Io(e.to_string()))
}

#[cfg(not(unix))]
fn sync_dir(_dir: &Path) -> Result<()> {
    Ok(())
}

/// Refuses to replace or remove an existing draft that states a version this build does not
/// support, so a draft written by a newer build is never overwritten or discarded — including
/// through the autosave and the UI recovery paths, which all save and discard through here.
/// Missing files, bytes that are not JSON, and legacy drafts with no stated version pass; a
/// stated version passes when it is between 1 and [`DRAFT_VERSION`]. A stated version that is not a
/// plain integer is refused and reported as 0.
fn refuse_unsupported_draft(path: &Path) -> Result<()> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(Error::Io(error.to_string())),
    };
    let value: serde_json::Value = match serde_json::from_slice(&bytes) {
        Ok(value) => value,
        Err(_) => return Ok(()), // not recognisably a draft of any version
    };
    check_version(&value)
}

fn check_version(value: &serde_json::Value) -> Result<()> {
    match value.get("version") {
        None => Ok(()),
        Some(serde_json::Value::Number(n)) if n.as_u64().is_some_and(|v| (1..=DRAFT_VERSION).contains(&v)) => Ok(()),
        Some(serde_json::Value::Number(n)) => Err(Error::UnsupportedVersion(n.as_u64().unwrap_or(0))),
        Some(_) => Err(Error::UnsupportedVersion(0)),
    }
}

fn validate_shape(field: u32, placement: &Placement) -> Result<()> {
    let p = placement;
    if [p.x0, p.y0, p.x1, p.y1, p.user_unit].iter().any(|v| !v.is_finite())
        || p.x0 < 0.0
        || p.y0 < 0.0
        || p.x0 >= p.x1
        || p.y0 >= p.y1
        || p.user_unit <= 0.0
    {
        return Err(Error::Format(format!("field {field} placement must be a finite, positive crop-relative rectangle with a positive user unit")));
    }
    Ok(())
}

fn validate_placement(field: u32, placement: &Placement, page: PageBox) -> Result<()> {
    validate_shape(field, placement)?;
    let p = placement;
    let [cx0, cy0, cx1, cy1] = page.crop();
    if p.user_unit != page.user_unit() || p.x1 > cx1 - cx0 || p.y1 > cy1 - cy0 {
        return Err(Error::PlacementOutsidePage(field));
    }
    let display = page.to_display(PdfRect { x0: p.x0 + cx0, y0: p.y0 + cy0, x1: p.x1 + cx0, y1: p.y1 + cy0 });
    if display.w < MIN_FIELD_PT.0 || display.h < MIN_FIELD_PT.1 {
        return Err(Error::PlacementTooSmall(field));
    }
    Ok(())
}

/// Checks ids are unique, names are set, pages start at 1 and recipient links exist.
/// Returns the next free id, or an error when the id space is full.
fn validate(recipients: &[Recipient], fields: &[Field]) -> Result<u32> {
    let mut ids = HashSet::new();
    let mut max = 0u32;
    for id in recipients.iter().map(|r| r.id).chain(fields.iter().map(|f| f.id)) {
        if !ids.insert(id) {
            return Err(Error::Format(format!("id {id} is used twice")));
        }
        max = max.max(id);
    }
    if let Some(r) = recipients.iter().find(|r| r.name.trim().is_empty()) {
        return Err(Error::Format(format!("recipient {} has no name", r.id)));
    }
    for recipient in recipients {
        validate_email_shape(&recipient.email)?;
    }
    for f in fields {
        if f.page == 0 {
            return Err(Error::Format(format!("field {} is on page 0", f.id)));
        }
        if let Some(p) = &f.placement {
            validate_shape(f.id, p)?;
        }
        if let Some(r) = f.recipient
            && !recipients.iter().any(|x| x.id == r)
        {
            return Err(Error::Format(format!("field {} names unknown recipient {r}", f.id)));
        }
    }
    max.checked_add(1).ok_or_else(|| Error::Format("id space is full".to_owned()))
}

fn validate_email_shape(email: &str) -> Result<()> {
    if email.trim().len() > MAX_EMAIL_LEN || email.chars().any(char::is_control) {
        return Err(Error::InvalidEmail);
    }
    Ok(())
}

#[cfg(test)]
mod draft_path_tests {
    use super::*;

    fn fixture(name: &str) -> (PathBuf, PathBuf, Pdf) {
        let data_dir = std::env::temp_dir().join(format!("linchpin-sign-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&data_dir);
        fs::create_dir_all(&data_dir).expect("create synthetic data directory");
        let pdf_path = data_dir.join("input.pdf");
        fs::write(&pdf_path, b"%PDF-1.4\n% synthetic draft-path fixture\n%%EOF\n").expect("write synthetic PDF");
        let pdf = Pdf::load(&pdf_path).expect("load synthetic PDF");
        (data_dir, pdf_path, pdf)
    }

    #[test]
    fn new_drafts_use_the_spaced_product_directory() {
        let (data_dir, pdf_path, pdf) = fixture("new-draft-root");
        let draft = local_draft_path_in_data_dir(&data_dir, &pdf_path, pdf.digest()).expect("resolve new draft");

        assert_eq!(draft.parent(), Some(data_dir.join("Linchpin Sign").join("drafts").as_path()));
        assert!(draft.parent().expect("draft parent").is_dir());
        assert!(!data_dir.join("LinchpinSign").exists());

        let prep = Preparation::new(pdf.clone());
        prep.save(&draft).expect("save new draft");
        assert_eq!(Preparation::reopen(pdf, &draft).expect("reopen new draft").pdf().digest(), prep.pdf().digest());
        Preparation::discard(&draft).expect("discard new draft");
        fs::remove_dir_all(data_dir).expect("clean synthetic data directory");
    }

    #[test]
    fn an_existing_legacy_draft_wins_without_moving_or_merging_the_new_draft() {
        let (data_dir, pdf_path, pdf) = fixture("legacy-draft-root");
        let legacy = local_draft_path_in(&data_dir.join("LinchpinSign").join("drafts"), &pdf_path, pdf.digest()).expect("legacy path");
        let new = local_draft_path_in(&data_dir.join("Linchpin Sign").join("drafts"), &pdf_path, pdf.digest()).expect("new path");

        let mut legacy_prep = Preparation::new(pdf.clone());
        legacy_prep.set_message("legacy".into());
        legacy_prep.save(&legacy).expect("save legacy draft");
        let mut new_prep = Preparation::new(pdf.clone());
        new_prep.set_message("new".into());
        new_prep.save(&new).expect("save new draft");

        let resolved = local_draft_path_in_data_dir(&data_dir, &pdf_path, pdf.digest()).expect("resolve existing legacy draft");
        assert_eq!(resolved, legacy);
        assert_eq!(Preparation::reopen(pdf.clone(), &resolved).expect("reopen legacy draft").message(), "legacy");

        let lock = DraftLock::acquire(&resolved).expect("lock legacy draft");
        assert_eq!(DraftLock::acquire(&resolved).map(|_| ()), Err(Error::Locked));
        Preparation::discard(&resolved).expect("discard resolved legacy draft");
        assert!(!legacy.exists());
        assert!(new.exists());
        drop(lock);

        let resolved = local_draft_path_in_data_dir(&data_dir, &pdf_path, pdf.digest()).expect("resolve remaining new draft");
        assert_eq!(resolved, new);
        assert_eq!(Preparation::reopen(pdf, &resolved).expect("reopen new draft").message(), "new");
        fs::remove_dir_all(data_dir).expect("clean synthetic data directory");
    }

    #[test]
    fn a_new_draft_is_owned_atomically_and_can_be_relocked_after_release() {
        let (data_dir, pdf_path, pdf) = fixture("new-draft-ownership");
        let new = local_draft_path_in(&data_dir.join("Linchpin Sign").join("drafts"), &pdf_path, pdf.digest()).expect("new path");

        let (draft, owner) = lock_local_draft_in_data_dir(&data_dir, &pdf_path, pdf.digest()).expect("own new draft");
        assert_eq!(draft, new);
        assert!(matches!(lock_local_draft_in_data_dir(&data_dir, &pdf_path, pdf.digest()), Err(Error::Locked)));
        drop(owner);

        let (retry, owner) = lock_local_draft_in_data_dir(&data_dir, &pdf_path, pdf.digest()).expect("retry after release");
        assert_eq!(retry, new);
        drop(owner);
        fs::remove_dir_all(data_dir).expect("clean synthetic data directory");
    }

    #[test]
    fn an_existing_legacy_draft_returns_its_live_lock() {
        let (data_dir, pdf_path, pdf) = fixture("legacy-draft-ownership");
        let legacy = local_draft_path_in(&data_dir.join("LinchpinSign").join("drafts"), &pdf_path, pdf.digest()).expect("legacy path");
        Preparation::new(pdf.clone()).save(&legacy).expect("save legacy draft");

        let (draft, owner) = lock_local_draft_in_data_dir(&data_dir, &pdf_path, pdf.digest()).expect("own legacy draft");
        assert_eq!(draft, legacy);
        assert!(matches!(lock_local_draft_in_data_dir(&data_dir, &pdf_path, pdf.digest()), Err(Error::Locked)));

        drop(owner);
        fs::remove_dir_all(data_dir).expect("clean synthetic data directory");
    }

    #[test]
    fn legacy_lock_residue_does_not_select_or_block_the_new_draft() {
        let (data_dir, pdf_path, pdf) = fixture("legacy-lock-residue");
        let legacy = local_draft_path_in(&data_dir.join("LinchpinSign").join("drafts"), &pdf_path, pdf.digest()).expect("legacy path");
        let new = local_draft_path_in(&data_dir.join("Linchpin Sign").join("drafts"), &pdf_path, pdf.digest()).expect("new path");
        drop(DraftLock::acquire(&legacy).expect("create lock residue"));
        assert!(lock_path(&legacy).exists());

        let (draft, owner) = lock_local_draft_in_data_dir(&data_dir, &pdf_path, pdf.digest()).expect("own new draft despite residue");
        assert_eq!(draft, new);

        drop(owner);
        fs::remove_dir_all(data_dir).expect("clean synthetic data directory");
    }

    #[test]
    fn a_locked_legacy_selection_guard_blocks_without_locking_the_new_draft() {
        let (data_dir, pdf_path, pdf) = fixture("locked-legacy-selection");
        let legacy = local_draft_path_in(&data_dir.join("LinchpinSign").join("drafts"), &pdf_path, pdf.digest()).expect("legacy path");
        let new = local_draft_path_in(&data_dir.join("Linchpin Sign").join("drafts"), &pdf_path, pdf.digest()).expect("new path");
        let selection = DraftLock::acquire(&legacy).expect("first opener's selection guard");

        assert!(matches!(lock_local_draft_in_data_dir(&data_dir, &pdf_path, pdf.digest()), Err(Error::Locked)));
        let new_lock = DraftLock::acquire(&new).expect("blocked opener must not own the new draft");

        drop(new_lock);
        drop(selection);
        fs::remove_dir_all(data_dir).expect("clean synthetic data directory");
    }
}
