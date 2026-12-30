//! `firm-template/v1`: a template of one firm. It is a Word file, a manifest that names its fields,
//! and a signature over the manifest. `linchpin/contracts/draft/firm-template-v1.md` has the rules.
//!
//! The fields are the firm's own. A firm template has no proceeding, shared fields or layout parts,
//! so none of the court rules apply to its keys.

use std::collections::{BTreeMap, BTreeSet};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::Deserialize;

use crate::template::sha256;
use crate::values::{BLANK_LINE, Problem, Values, check, unknown};
use crate::{Contract, Field, FieldType, Group, Limits, Refused, is_key, text_is_safe};

/// The signature covers these bytes and then the bytes of the manifest.
pub const SIGNATURE_DOMAIN: &[u8] = b"linchpin-firm-template/v1\n";
pub const MAX_DOCX_BYTES: usize = 10 * 1024 * 1024;
pub const MAX_MANIFEST_BYTES: usize = 256 * 1024;
const MAX_SIGNATURE_BYTES: usize = 4096;
const MAX_GROUPS: usize = 20;
const MAX_FIELDS: usize = 100;
const MAX_OPTIONS: usize = 20;
const MAX_LABEL_CHARS: usize = 120;

/// A public key that may sign packages.
#[derive(Clone, Debug)]
pub struct TrustedKey {
    pub id: String,
    pub key: [u8; 32],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Signature {
    key_id: String,
    signature: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WordFile {
    /// Lowercase hex.
    pub sha256: String,
    pub bytes: usize,
}

/// The JSON file of a package. [`Manifest::read`] is the only way to make one.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    schema: String,
    pub name: String,
    pub document: WordFile,
    pub groups: Vec<Group>,
}

/// The text of each field of a template.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Filled {
    /// A field without a value has [`BLANK_LINE`], so no placeholder stays in the document.
    pub text: BTreeMap<String, String>,
    /// Required fields without a value, in form order.
    pub missing: Vec<String>,
}

/// Check the values for the fields of these groups, and give the text of each field.
pub fn fill_text(groups: &[Group], values: &Values) -> Result<Filled, Vec<Problem>> {
    let fields = || groups.iter().flat_map(|g| &g.fields);
    let mut problems = unknown(values, fields());
    let mut out = Filled { text: BTreeMap::new(), missing: Vec::new() };
    for f in fields() {
        let mut text = check(f, values.get(&f.key), &f.key, &mut problems);
        if text.is_empty() {
            if f.required {
                out.missing.push(f.key.clone());
            }
            text = BLANK_LINE.into();
        }
        out.text.insert(f.key.clone(), text);
    }
    if problems.is_empty() { Ok(out) } else { Err(problems) }
}

impl Manifest {
    /// Check the signature, then the manifest, then the digest of the Word file. This does not look
    /// inside the Word file.
    pub fn read(manifest: &[u8], signature: &[u8], docx: &[u8], keys: &[TrustedKey]) -> Result<Manifest, Refused> {
        if manifest.len() > MAX_MANIFEST_BYTES || signature.len() > MAX_SIGNATURE_BYTES || docx.len() > MAX_DOCX_BYTES {
            return Err(Refused::new("too_large", "package"));
        }
        let envelope: Signature = serde_json::from_slice(signature).map_err(|_| Refused::new("shape", "signature.json"))?;
        let key = keys.iter().find(|k| k.id == envelope.key_id).ok_or_else(|| Refused::new("unknown_key", "signature.json"))?;
        let bad_signature = || Refused::new("signature", "signature.json");
        let signature = URL_SAFE_NO_PAD.decode(envelope.signature).map_err(|_| bad_signature())?;
        let signed = [SIGNATURE_DOMAIN, manifest].concat();
        UnparsedPublicKey::new(&ED25519, key.key).verify(&signed, &signature).map_err(|_| bad_signature())?;

        let out: Manifest = serde_json::from_slice(manifest).map_err(|e| Refused::new("shape", format!("template.json line {}", e.line())))?;
        out.check(&Contract::load()?.limits)?;
        if out.document.bytes != docx.len() || out.document.sha256 != sha256(docx) {
            return Err(Refused::new("digest", "template.docx"));
        }
        Ok(out)
    }

    pub fn fields(&self) -> impl Iterator<Item = &Field> {
        self.groups.iter().flat_map(|g| &g.fields)
    }

    /// Check the values that staff entered, and give the text of each field.
    pub fn text(&self, values: &Values) -> Result<Filled, Vec<Problem>> {
        fill_text(&self.groups, values)
    }

    fn check(&self, limits: &Limits) -> Result<(), Refused> {
        let label = |t: &str| !t.trim().is_empty() && t.chars().count() <= MAX_LABEL_CHARS && text_is_safe(t, false);
        if self.schema != "firm-template/v1" {
            return Err(Refused::new("schema", "schema"));
        }
        if !label(&self.name) {
            return Err(Refused::new("label", "name"));
        }
        if self.groups.is_empty() || self.groups.len() > MAX_GROUPS || self.fields().count() > MAX_FIELDS {
            return Err(Refused::new("count", "groups"));
        }
        let mut keys = BTreeSet::new();
        for (i, group) in self.groups.iter().enumerate() {
            if !label(&group.label) || group.fields.is_empty() {
                return Err(Refused::new("label", format!("groups.{i}")));
            }
            for (j, f) in group.fields.iter().enumerate() {
                let at = format!("groups.{i}.fields.{j}");
                if matches!(f.kind, FieldType::Party | FieldType::Records) {
                    return Err(Refused::new("field_type", at));
                }
                if !label(&f.label) || !field_is_sound(f, limits) {
                    return Err(Refused::new("field", at));
                }
                if !keys.insert(f.key.as_str()) {
                    return Err(Refused::new("duplicate_key", at));
                }
            }
        }
        Ok(())
    }
}

fn field_is_sound(f: &Field, limits: &Limits) -> bool {
    let within = |value: Option<usize>, max: usize| value.is_none_or(|v| v >= 1 && v <= max);
    let chars = if f.kind == FieldType::Lines { limits.lines_chars } else { limits.text_chars };
    // An option prints its `text`, with the article that the sentence needs.
    let option = |text: &Option<String>| {
        text.as_deref().is_some_and(|t| !t.trim().is_empty() && t.chars().count() <= limits.text_chars && text_is_safe(t, false))
    };
    let ids: BTreeSet<&str> = f.options.iter().map(|o| o.id.as_str()).collect();
    is_key(&f.key)
        && f.is_sound()
        && f.applies_when.is_empty()
        && f.columns.is_empty()
        && f.help.chars().count() <= limits.text_chars
        && text_is_safe(&f.help, false)
        && within(f.max_chars, chars)
        && within(f.max_lines, limits.lines)
        && within(f.max_items, limits.names)
        && f.options.len() <= MAX_OPTIONS
        && ids.len() == f.options.len()
        && f.options.iter().all(|o| is_key(&o.id) && !o.label.trim().is_empty() && text_is_safe(&o.label, false) && option(&o.text))
}
