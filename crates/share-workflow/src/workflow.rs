//! The share state machine (spec §8.1) and the recipient's opening steps (spec §10.3).
//!
//! ```text
//! Composing ──review()──► Reviewed ──prepare_upload()──► Uploading ──committed()──► Ready(link)
//!     ▲                       │                            │   ▲
//!     └──── any edit ─────────┘                 failed()   ▼   │ retry()
//!                                                        Failed
//! ```
//!
//! Any edit clears the review, so what is encrypted is always what the sender reviewed. A retry
//! reuses the same share ID, idempotency key and keys, so the service can recognise a repeated
//! upload instead of creating a second share.

use crate::header::Header;
use crate::keys::{BaseKey, KdfSet, Password, PasswordKdf, Proof, ShareId, ShareKeys, link_proof};
use crate::link::Link;
use crate::manifest::{FileEntry, MAX_TOTAL, Manifest};
use crate::stream::{CHUNK, open_object, seal_object};
use crate::wire::{CreateShareRequest, DEFAULT_EXPIRY, EXPIRY_CHOICES, PART_BYTES};
use crate::{Error, RandomSource, Result, b64};
use sha2::{Digest, Sha256};

/// Share options the sender chooses.
#[derive(Debug, Clone)]
pub struct Options {
    pub expires_in_secs: u64,
    pub read_once: bool,
    pub password: Option<Password>,
}

impl Default for Options {
    /// Seven days and read-once. The caller sets a generated password (spec §9.4): it needs a
    /// random source, which a `Default` cannot take.
    fn default() -> Self {
        Self { expires_in_secs: DEFAULT_EXPIRY, read_once: true, password: None }
    }
}

/// A file the sender added, with the bytes the host read for it.
#[derive(Debug, Clone)]
pub struct SourceFile {
    pub name: String,
    pub media_type: String,
    pub bytes: Vec<u8>,
}

/// What the sender confirms before upload: exact names, sizes and digests, and the options.
#[derive(Debug, Clone)]
pub struct Review {
    pub manifest: Manifest,
    pub expires_in_secs: u64,
    pub read_once: bool,
    pub has_password: bool,
}

/// Everything needed to upload, and to repeat the upload after a failure.
pub struct UploadPlan {
    pub id: ShareId,
    key: BaseKey,
    pub idempotency_key: [u8; 16],
    pub header: Header,
    pub link_proof: Proof,
    pub open_proof: Proof,
    pub expires_in_secs: u64,
    pub read_once: bool,
    sealed: Vec<Vec<u8>>,
}

impl UploadPlan {
    /// The body of `POST /api/v1/shares`.
    pub fn create_request(&self) -> CreateShareRequest {
        CreateShareRequest {
            share_id: self.id.encode(),
            idempotency_key: b64::encode(&self.idempotency_key),
            header: self.header.clone(),
            link_proof: self.link_proof.encode(),
            open_proof: self.open_proof.encode(),
            expires_in_secs: self.expires_in_secs,
            read_once: self.read_once,
        }
    }

    /// The idempotency key as sent on the wire.
    pub fn idempotency_key_text(&self) -> String {
        b64::encode(&self.idempotency_key)
    }

    /// Number of objects (the manifest plus one per file).
    pub fn object_count(&self) -> usize {
        self.sealed.len()
    }

    /// The upload parts of object `index`, in order. Each holds at most 127 whole ciphertext
    /// chunks.
    pub fn parts(&self, index: usize) -> impl Iterator<Item = &[u8]> {
        let part = PART_BYTES as usize;
        self.sealed.get(index).map(|o| o.as_slice()).unwrap_or(&[]).chunks(part)
    }

    /// The link to give the recipient, for an `https://` origin.
    pub fn link(&self, origin: &str) -> Link {
        Link { origin: origin.trim_end_matches('/').to_owned(), id: self.id, key: self.key.clone() }
    }
}

/// Where the workflow is.
pub enum Stage {
    Composing,
    Reviewed(Review),
    Uploading(UploadPlan),
    Failed(UploadPlan),
    Ready(Link),
}

/// One share being composed, reviewed and uploaded.
pub struct Workflow {
    note: String,
    files: Vec<SourceFile>,
    options: Options,
    stage: Stage,
}

impl Default for Workflow {
    fn default() -> Self {
        Self::new()
    }
}

impl Workflow {
    pub fn new() -> Self {
        Self { note: String::new(), files: Vec::new(), options: Options::default(), stage: Stage::Composing }
    }

    pub fn stage(&self) -> &Stage {
        &self.stage
    }

    pub fn note(&self) -> &str {
        &self.note
    }

    pub fn files(&self) -> &[SourceFile] {
        &self.files
    }

    pub fn options(&self) -> &Options {
        &self.options
    }

    fn edit(&mut self) -> Result<()> {
        match self.stage {
            Stage::Uploading(_) => Err(Error::State("an upload is in progress")),
            Stage::Ready(_) => Err(Error::State("this share is finished; start a new one")),
            _ => {
                self.stage = Stage::Composing;
                Ok(())
            }
        }
    }

    pub fn set_note(&mut self, note: impl Into<String>) -> Result<()> {
        self.edit()?;
        self.note = note.into();
        Ok(())
    }

    pub fn add_file(&mut self, file: SourceFile) -> Result<()> {
        self.edit()?;
        self.files.push(file);
        Ok(())
    }

    pub fn remove_file(&mut self, index: usize) -> Result<()> {
        if index >= self.files.len() {
            return Err(Error::State("no file at that position"));
        }
        self.edit()?;
        self.files.remove(index);
        Ok(())
    }

    pub fn set_options(&mut self, options: Options) -> Result<()> {
        if !EXPIRY_CHOICES.contains(&options.expires_in_secs) {
            return Err(Error::Limit("expiry must be 1 hour, 1 day, 7 days or 30 days"));
        }
        self.edit()?;
        self.options = options;
        Ok(())
    }

    /// Freezes the current note, files and options for the sender to confirm. `max_total` is
    /// the firm's size limit, at most 100 MiB.
    pub fn review(&mut self, max_total: u64) -> Result<&Review> {
        if !matches!(self.stage, Stage::Composing | Stage::Reviewed(_)) {
            return Err(Error::State("review is only possible while composing"));
        }
        if self.note.is_empty() && self.files.is_empty() {
            return Err(Error::State("add a note or a file first"));
        }
        let manifest = Manifest {
            note: self.note.clone(),
            files: self
                .files
                .iter()
                .map(|f| FileEntry {
                    name: f.name.clone(),
                    size: f.bytes.len() as u64,
                    media_type: f.media_type.clone(),
                    sha256: hex(&Sha256::digest(&f.bytes)),
                })
                .collect(),
        };
        manifest.check(max_total.min(MAX_TOTAL))?;
        self.stage = Stage::Reviewed(Review {
            manifest,
            expires_in_secs: self.options.expires_in_secs,
            read_once: self.options.read_once,
            has_password: self.options.password.is_some(),
        });
        match &self.stage {
            Stage::Reviewed(r) => Ok(r),
            _ => Err(Error::State("review was not recorded")),
        }
    }

    /// Generates the share's secrets and encrypts the reviewed snapshot. With a password this
    /// runs Argon2id; call it off the UI thread.
    pub fn prepare_upload(&mut self, rng: RandomSource<'_>) -> Result<&UploadPlan> {
        let Stage::Reviewed(review) = &self.stage else {
            return Err(Error::State("review the share before uploading"));
        };
        let id = ShareId::random(rng)?;
        let key = BaseKey::random(rng)?;
        let mut idempotency_key = [0u8; 16];
        rng(&mut idempotency_key)?;
        let kdf = match &self.options.password {
            Some(_) => Some(PasswordKdf::random(KdfSet::V1A, rng)?),
            None => None,
        };
        let keys = ShareKeys::derive(&id, &key, self.options.password.as_ref().zip(kdf.as_ref()))?;
        let manifest_json = serde_json::to_vec(&review.manifest).map_err(|e| Error::Json(e.to_string()))?;
        let mut sealed = Vec::with_capacity(self.files.len() + 1);
        sealed.push(seal_object(&keys.object_key(0)?, &id, 0, &manifest_json)?);
        for (k, file) in self.files.iter().enumerate() {
            let index = u32::try_from(k + 1).map_err(|_| Error::Limit("too many files"))?;
            sealed.push(seal_object(&keys.object_key(index)?, &id, index, &file.bytes)?);
        }
        let sizes: Vec<u64> = sealed.iter().map(|o| o.len() as u64).collect();
        let plan = UploadPlan {
            id,
            link_proof: link_proof(&id, &key)?,
            open_proof: keys.open_proof()?,
            key,
            idempotency_key,
            header: Header::new(kdf.as_ref(), &sizes),
            expires_in_secs: review.expires_in_secs,
            read_once: review.read_once,
            sealed,
        };
        self.stage = Stage::Uploading(plan);
        match &self.stage {
            Stage::Uploading(p) => Ok(p),
            _ => Err(Error::State("upload was not recorded")),
        }
    }

    /// The upload failed; keep the plan so a retry repeats it exactly.
    pub fn failed(&mut self) -> Result<()> {
        match std::mem::replace(&mut self.stage, Stage::Composing) {
            Stage::Uploading(plan) => {
                self.stage = Stage::Failed(plan);
                Ok(())
            }
            other => {
                self.stage = other;
                Err(Error::State("no upload is in progress"))
            }
        }
    }

    /// Repeats a failed upload with the same share ID, idempotency key and keys.
    pub fn retry(&mut self) -> Result<&UploadPlan> {
        match std::mem::replace(&mut self.stage, Stage::Composing) {
            Stage::Failed(plan) => {
                self.stage = Stage::Uploading(plan);
                match &self.stage {
                    Stage::Uploading(p) => Ok(p),
                    _ => Err(Error::State("retry was not recorded")),
                }
            }
            other => {
                self.stage = other;
                Err(Error::State("only a failed upload can be retried"))
            }
        }
    }

    /// The service committed the share. Returns the link, which exists only in memory.
    pub fn committed(&mut self, origin: &str) -> Result<&Link> {
        match std::mem::replace(&mut self.stage, Stage::Composing) {
            Stage::Uploading(plan) => {
                self.stage = Stage::Ready(plan.link(origin));
                match &self.stage {
                    Stage::Ready(link) => Ok(link),
                    _ => Err(Error::State("commit was not recorded")),
                }
            }
            other => {
                self.stage = other;
                Err(Error::State("no upload is in progress"))
            }
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The recipient's side: from a link, a validated header and an optional password to the
/// proofs and object keys.
pub struct Recipient {
    pub id: ShareId,
    keys: ShareKeys,
    pub link_proof: Proof,
    pub open_proof: Proof,
}

impl Recipient {
    /// The link proof alone, for `info`, before the recipient types a password.
    pub fn link_proof(link: &Link) -> Result<Proof> {
        link_proof(&link.id, &link.key)
    }

    /// Derives the keys. `password` is required exactly when the header names a KDF.
    pub fn new(link: &Link, header: &Header, password: Option<&Password>) -> Result<Self> {
        let kdf = header.validate()?;
        let keys = match (&kdf, password) {
            (Some(kdf), Some(pw)) => ShareKeys::derive(&link.id, &link.key, Some((pw, kdf)))?,
            (None, None) => ShareKeys::derive(&link.id, &link.key, None)?,
            (Some(_), None) => return Err(Error::State("this share needs a password")),
            (None, Some(_)) => return Err(Error::State("this share has no password")),
        };
        Ok(Self { id: link.id, link_proof: link_proof(&link.id, &link.key)?, open_proof: keys.open_proof()?, keys })
    }

    /// Decrypts object 0 and checks the header against it.
    pub fn manifest(&self, header: &Header, sealed: &[u8]) -> Result<Manifest> {
        let size = header.objects.first().map(|o| o.size).ok_or(Error::InvalidHeader("no manifest"))?;
        if sealed.len() as u64 != size {
            return Err(Error::Length);
        }
        let plain = open_object(&self.keys.object_key(0)?, &self.id, 0, sealed)?;
        let manifest = Manifest::parse(&plain)?;
        header.check_against(&manifest)?;
        Ok(manifest)
    }

    /// The key for file object `index` (1-based), for streaming with [`crate::stream::Opener`].
    pub fn object_key(&self, index: u32) -> Result<crate::keys::ObjectKey> {
        self.keys.object_key(index)
    }

    /// Decrypts a whole file object and checks its digest against the manifest.
    pub fn file(&self, manifest: &Manifest, index: u32, sealed: &[u8]) -> Result<Vec<u8>> {
        let entry = manifest.files.get((index as usize).wrapping_sub(1)).ok_or(Error::InvalidManifest("no such file"))?;
        let plain = open_object(&self.keys.object_key(index)?, &self.id, index, sealed)?;
        if plain.len() as u64 != entry.size || hex(&Sha256::digest(&plain)) != entry.sha256 {
            return Err(Error::Decrypt);
        }
        Ok(plain)
    }
}

/// Plaintext bytes per chunk, for hosts that stream.
pub const PLAIN_CHUNK: usize = CHUNK;
