//! The manifest (object 0) and the file-name sanitiser (share-v1 §1.4, §1.7).

use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Most files in one share.
pub const MAX_FILES: usize = 20;
/// Largest note, in UTF-8 bytes.
pub const MAX_NOTE: usize = 1 << 20;
/// Largest total plaintext of the files, in bytes. A firm may set a lower limit.
pub const MAX_TOTAL: u64 = 100 << 20;
/// Longest sanitised file name, in UTF-8 bytes.
const MAX_NAME: usize = 200;
/// Longest extension kept when a name is shortened.
const MAX_EXT: usize = 16;

/// The decrypted manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub note: String,
    pub files: Vec<FileEntry>,
}

/// One file as the manifest describes it. `name` and `media_type` are untrusted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileEntry {
    pub name: String,
    pub size: u64,
    pub media_type: String,
    pub sha256: String,
}

impl Manifest {
    /// Parses and checks limits and digest syntax.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let manifest: Manifest = crate::strict_json::from_slice(bytes)?;
        manifest.check(MAX_TOTAL)?;
        Ok(manifest)
    }

    /// Checks the limits. `max_total` is the firm's limit, at most [`MAX_TOTAL`].
    pub fn check(&self, max_total: u64) -> Result<()> {
        if self.note.len() > MAX_NOTE {
            return Err(Error::Limit("note is larger than 1 MiB"));
        }
        if self.files.len() > MAX_FILES {
            return Err(Error::Limit("more than 20 files"));
        }
        let mut total: u64 = 0;
        for f in &self.files {
            total = total.checked_add(f.size).ok_or(Error::Limit("total size"))?;
            if f.sha256.len() != 64 || !f.sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
                return Err(Error::InvalidManifest("sha256 must be 64 lowercase hex digits"));
            }
        }
        if total > max_total.min(MAX_TOTAL) {
            return Err(Error::Limit("files are larger than the limit"));
        }
        Ok(())
    }

    /// Safe, unique names for writing the files, in manifest order.
    pub fn safe_names(&self) -> Vec<String> {
        sanitise_all(self.files.iter().map(|f| f.name.as_str()))
    }
}

fn is_removed(c: char) -> bool {
    // Contract rule 2: controls, bidi controls, and invisible characters with no use in names.
    // U+200C and U+200D stay: Persian, Indic scripts and emoji sequences need them.
    matches!(
        c,
        '\u{1}'..='\u{1f}'
            | '\u{7f}'..='\u{9f}'
            | '\u{200b}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'
            | '\u{2066}'..='\u{2069}'
            | '\u{feff}'
    )
}

fn is_reserved(stem: &str) -> bool {
    let upper = stem.to_ascii_uppercase();
    match upper.as_str() {
        "CON" | "PRN" | "AUX" | "NUL" => true,
        _ => {
            // Byte slicing is safe here: a match needs four ASCII bytes, and `get` refuses a
            // cut inside a multi-byte character.
            matches!(upper.get(..3), Some("COM" | "LPT")) && matches!(upper.as_bytes().get(3..), Some([b'1'..=b'9']))
        }
    }
}

/// Cuts `s` to at most `max` bytes on a character boundary.
fn cut(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Sanitises one name (rules 1–6 of share-v1 §1.7). `None` means the name is rejected.
pub fn sanitise(name: &str) -> Option<String> {
    if name.contains(['/', '\\', ':', '\0']) {
        return None;
    }
    let cleaned: String = name.chars().filter(|&c| !is_removed(c)).collect();
    let mut s = cleaned.trim_matches(' ').trim_end_matches(['.', ' ']).to_owned();
    if s.is_empty() || s == "." || s == ".." {
        s = "file".into();
    }
    let stem = s.split('.').next().unwrap_or("");
    if is_reserved(stem) {
        s.insert(0, '_');
    }
    if s.len() > MAX_NAME {
        s = match s.rfind('.') {
            Some(dot) if dot > 0 && s.len() - dot <= MAX_EXT + 1 => {
                let ext = &s[dot..];
                format!("{}{}", cut(&s[..dot], MAX_NAME - ext.len()), ext)
            }
            _ => cut(&s, MAX_NAME).to_owned(),
        };
    }
    Some(s)
}

/// Sanitises a list of names and makes them unique (rule 7). A rejected name becomes
/// `file-<index>`, counting from 1 like the objects.
pub fn sanitise_all<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (k, name) in names.into_iter().enumerate() {
        let base = sanitise(name).unwrap_or_else(|| format!("file-{}", k + 1));
        let mut candidate = base.clone();
        let mut n = 2;
        while !seen.insert(candidate.to_lowercase()) {
            candidate = match base.rfind('.') {
                Some(dot) if dot > 0 => format!("{} ({n}){}", &base[..dot], &base[dot..]),
                _ => format!("{base} ({n})"),
            };
            n += 1;
        }
        out.push(candidate);
    }
    out
}
