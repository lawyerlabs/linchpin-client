//! Pure, in-memory package snapshots for Signing's package input. No I/O is performed.
//!
//! `snapshot` allows missing signatures for draft saves; `review` additionally requires
//! a signature for every recipient. The server remains authoritative for validation and
//! provides the package digest used for sending after it reads a saved draft back.

use crate::placement::{FieldKind, PlacedField};
use crate::recipient::{self, RecipError};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Longest title in characters; matches `maxlength` on `#sign-pkg-title` in `assets/sign-workspace.html`.
pub const MAX_TITLE_CHARS: usize = 255;
/// Longest message in characters; matches `maxlength` on `#sign-pkg-message` in `assets/sign-workspace.html`.
pub const MAX_MESSAGE_CHARS: usize = 5000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SigningOrder {
    Parallel,
    Sequential,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recipient {
    pub name: String,
    pub email: String,
}

/// Editable form state; invalid and incomplete values are retained on errors.
#[derive(Clone, Debug, PartialEq)]
pub struct PackageDraft {
    pub title: String,
    pub message: String,
    pub order: SigningOrder,
    pub recipients: Vec<Recipient>,
    pub fields: Vec<PlacedField>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PackageError {
    MissingPdf,
    InvalidTitle,
    MessageTooLong,
    InvalidRecipientCount,
    InvalidRecipient(usize, RecipError),
    TooManyFields,
    InvalidField(usize),
    MissingSignature(usize),
    InvalidStoredPackage,
}

impl std::fmt::Display for PackageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingPdf => f.write_str("Choose a PDF."),
            Self::InvalidTitle => write!(f, "Enter a title of at most {MAX_TITLE_CHARS} characters."),
            Self::MessageTooLong => write!(f, "The message must be at most {MAX_MESSAGE_CHARS} characters."),
            Self::InvalidRecipientCount => write!(f, "Add between 1 and {} recipients.", recipient::MAX_RECIPIENTS),
            Self::InvalidRecipient(i, error) => write!(f, "Recipient {}: {}", i + 1, error.message()),
            Self::TooManyFields => f.write_str("A request can have at most 50 fields."),
            Self::InvalidField(i) => write!(f, "Field {} has an invalid page, recipient or placement.", i + 1),
            Self::MissingSignature(i) => write!(f, "Add a signature field for recipient {}.", i + 1),
            Self::InvalidStoredPackage => f.write_str("The saved package is invalid or does not match the PDF."),
        }
    }
}

impl std::error::Error for PackageError {}

/// Immutable, validated snapshot in the Signing `packageInput` wire shape.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PackageSnapshot {
    sha256: String,
    title: String,
    message: String,
    signing_order: SigningOrder,
    recipients: Vec<Recipient>,
    fields: Vec<PackageField>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
struct PackageField {
    recipient: usize,
    #[serde(rename = "type")]
    kind: &'static str,
    page: usize,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl PackageSnapshot {
    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    /// JSON for `PUT /v1/drafts/{reference}/package` (not a send authorization).
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredPackage {
    sha256: String,
    title: String,
    message: String,
    signing_order: SigningOrder,
    recipients: Vec<Recipient>,
    fields: Vec<StoredField>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredField {
    recipient: usize,
    #[serde(rename = "type")]
    kind: String,
    page: usize,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl PackageDraft {
    /// Restores a server snapshot, rejecting malformed metadata or a PDF hash mismatch.
    pub fn from_json(value: serde_json::Value, pdf: &[u8], pages: usize) -> Result<Self, PackageError> {
        let stored: StoredPackage = serde_json::from_value(value).map_err(|_| PackageError::InvalidStoredPackage)?;
        if stored.title != stored.title.trim() {
            return Err(PackageError::InvalidStoredPackage);
        }
        let mut fields = Vec::with_capacity(stored.fields.len());
        for f in stored.fields {
            let kind = match f.kind.as_str() {
                "signature" => FieldKind::Signature,
                "initials" => FieldKind::Initials,
                "date" => FieldKind::Date,
                _ => return Err(PackageError::InvalidStoredPackage),
            };
            let placed = PlacedField {
                page: f.page.checked_sub(1).ok_or(PackageError::InvalidStoredPackage)?,
                kind,
                recipient: f.recipient,
                x: f.x,
                y: f.y,
                w: f.width,
                h: f.height,
            };
            if placed.canonical() != (f.x, f.y, f.width, f.height) {
                return Err(PackageError::InvalidStoredPackage);
            }
            fields.push(placed);
        }
        let draft = Self { title: stored.title, message: stored.message, order: stored.signing_order, recipients: stored.recipients, fields };
        if draft.snapshot(pdf, pages)?.sha256 != stored.sha256 {
            return Err(PackageError::InvalidStoredPackage);
        }
        Ok(draft)
    }

    /// Builds a valid saveable snapshot, even when signatures are missing. `page_count`
    /// is the loaded PDF's page count; `pdf` must be the exact selected PDF bytes.
    pub fn snapshot(&self, pdf: &[u8], page_count: usize) -> Result<PackageSnapshot, PackageError> {
        if pdf.is_empty() {
            return Err(PackageError::MissingPdf);
        }
        let title = self.title.trim();
        if title.is_empty() || title.chars().count() > MAX_TITLE_CHARS {
            return Err(PackageError::InvalidTitle);
        }
        if self.message.chars().count() > MAX_MESSAGE_CHARS {
            return Err(PackageError::MessageTooLong);
        }
        if self.recipients.is_empty() || self.recipients.len() > recipient::MAX_RECIPIENTS {
            return Err(PackageError::InvalidRecipientCount);
        }
        for (i, r) in self.recipients.iter().enumerate() {
            if r.name.trim().is_empty() {
                return Err(PackageError::InvalidRecipient(i, RecipError::NameEmpty));
            }
            recipient::validate(&r.name, &r.email, self.recipients[..i].iter().map(|other| other.email.as_str()))
                .map_err(|e| PackageError::InvalidRecipient(i, e))?;
        }
        if self.fields.len() > 50 {
            return Err(PackageError::TooManyFields);
        }
        let mut fields = Vec::with_capacity(self.fields.len());
        for (i, f) in self.fields.iter().enumerate() {
            if f.recipient >= self.recipients.len() || f.page >= page_count || f.page >= 1000 || !f.is_valid_canonical() {
                return Err(PackageError::InvalidField(i));
            }
            let (x, y, width, height) = f.canonical();
            if ![x, y, width, height].iter().all(|v| v.is_finite()) {
                return Err(PackageError::InvalidField(i));
            }
            fields.push(PackageField { recipient: f.recipient, kind: f.kind.as_str(), page: f.page + 1, x, y, width, height });
        }
        Ok(PackageSnapshot {
            sha256: Sha256::digest(pdf).iter().map(|byte| format!("{byte:02x}")).collect(),
            title: title.to_owned(),
            message: self.message.clone(),
            signing_order: self.order,
            recipients: self.recipients.clone(),
            fields,
        })
    }

    /// Builds a reviewable snapshot only when each recipient has an assigned signature.
    pub fn review(&self, pdf: &[u8], page_count: usize) -> Result<PackageSnapshot, PackageError> {
        let snapshot = self.snapshot(pdf, page_count)?;
        for i in 0..self.recipients.len() {
            if !self.fields.iter().any(|f| f.recipient == i && f.kind == FieldKind::Signature) {
                return Err(PackageError::MissingSignature(i));
            }
        }
        Ok(snapshot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::placement::{FieldKind, PlacedField};

    fn draft() -> PackageDraft {
        PackageDraft {
            title: "  Agreement  ".into(),
            message: "Hello\nworld".into(),
            order: SigningOrder::Sequential,
            recipients: vec![
                Recipient { name: "A".into(), email: "a@example.test".into() },
                Recipient { name: "B".into(), email: "b@example.test".into() },
            ],
            fields: vec![PlacedField { page: 1, kind: FieldKind::Signature, recipient: 1, x: 12.345, y: 7.891, w: 15.005, h: 6.004 }],
        }
    }

    #[test]
    fn snapshot_serializes_service_shape_and_review_requires_each_signature() -> Result<(), Box<dyn std::error::Error>> {
        let mut draft = draft();
        let snapshot = draft.snapshot(b"abc", 2)?;
        let json = snapshot.to_json()?;
        let value: serde_json::Value = serde_json::from_str(&json)?;
        assert_eq!(
            value,
            serde_json::json!({"sha256":"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad", "title":"Agreement", "message":"Hello\nworld", "signing_order":"sequential", "recipients":[{"name":"A","email":"a@example.test"},{"name":"B","email":"b@example.test"}], "fields":[{"recipient":1,"type":"signature","page":2,"x":12.35,"y":7.89,"width":15.01,"height":6.0}]})
        );
        assert_eq!(draft.review(b"abc", 2).err(), Some(PackageError::MissingSignature(0)));
        draft.fields.push(PlacedField::new(0, FieldKind::Signature, 0, 50.0, 50.0));
        assert!(draft.review(b"abc", 2).is_ok());
        assert_ne!(snapshot.sha256, draft.snapshot(b"abcd", 2)?.sha256);
        Ok(())
    }

    #[test]
    fn restores_only_the_same_pdf_and_canonical_placements() -> Result<(), Box<dyn std::error::Error>> {
        let original = draft();
        let value = serde_json::to_value(original.snapshot(b"abc", 2)?)?;
        let restored = PackageDraft::from_json(value.clone(), b"abc", 2)?;
        assert_eq!(serde_json::to_value(restored.snapshot(b"abc", 2)?)?, value);
        assert!(PackageDraft::from_json(value.clone(), b"other", 2).is_err());
        let mut malformed = value;
        malformed["fields"][0]["page"] = serde_json::json!(0);
        assert!(PackageDraft::from_json(malformed, b"abc", 2).is_err());
        Ok(())
    }

    #[test]
    fn draft_without_fields_is_saveable_but_initials_do_not_satisfy_review() {
        let mut draft = draft();
        draft.fields.clear();
        assert!(draft.snapshot(b"abc", 2).is_ok());
        assert_eq!(draft.review(b"abc", 2).err(), Some(PackageError::MissingSignature(0)));
        draft.fields.push(PlacedField::new(0, FieldKind::Initials, 0, 50.0, 50.0));
        assert_eq!(draft.review(b"abc", 2).err(), Some(PackageError::MissingSignature(0)));
        draft.fields[0].kind = FieldKind::Signature;
        assert_eq!(draft.review(b"abc", 2).err(), Some(PackageError::MissingSignature(1)));
    }

    #[test]
    fn rejects_invalid_inputs_without_mutating_the_editable_draft() {
        let mut draft = draft();
        draft.fields[0].recipient = 2;
        assert_eq!(draft.snapshot(b"abc", 2).err(), Some(PackageError::InvalidField(0)));
        draft.fields[0].recipient = 1;
        draft.fields[0].page = 2;
        assert_eq!(draft.snapshot(b"abc", 2).err(), Some(PackageError::InvalidField(0)));
        draft.fields[0].page = 1;
        draft.fields[0].x = f64::NAN;
        assert_eq!(draft.snapshot(b"abc", 2).err(), Some(PackageError::InvalidField(0)));
        draft.fields.clear();
        draft.recipients[1].email = "A@example.test".into();
        assert!(matches!(draft.snapshot(b"abc", 2), Err(PackageError::InvalidRecipient(1, _))));
        assert_eq!(draft.recipients[1].email, "A@example.test");
    }
}
