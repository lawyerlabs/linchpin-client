//! DOCX check by content, before any write. Limits are enforced while reading,
//! never from declared sizes.

use std::collections::BTreeSet;
use std::io::{Cursor, Read};

pub const MAX_DOCX_BYTES: usize = 10 * 1024 * 1024;
pub const MAX_EXPANDED_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_ENTRIES: usize = 256;
pub const MAX_ENTRY_BYTES: usize = 32 * 1024 * 1024;

/// Refusal reason codes only; never file content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused(pub &'static str);

pub fn check_docx(bytes: &[u8]) -> Result<(), Refused> {
    if bytes.len() > MAX_DOCX_BYTES {
        return Err(Refused("too_large"));
    }
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| Refused("not_zip"))?;
    if zip.is_empty() || zip.len() > MAX_ENTRIES {
        return Err(Refused("entry_count"));
    }
    let mut seen = BTreeSet::new();
    let mut total = 0usize;
    let mut has_document = false;
    let mut has_content_types = false;
    for i in 0..zip.len() {
        let (name, buf) = {
            let mut entry = zip.by_index(i).map_err(|_| Refused("unreadable"))?;
            let name = entry.name().map_err(|_| Refused("unreadable"))?.into_owned();
            // Read at most one byte past each limit, so a false declared size cannot inflate us.
            let mut buf = Vec::new();
            (&mut entry).take((MAX_ENTRY_BYTES + 1) as u64).read_to_end(&mut buf).map_err(|_| Refused("unreadable"))?;
            (name, buf)
        };
        if name.is_empty() || name.starts_with('/') || name.contains('\\') || name.split('/').any(|p| p == ".." || p == ".") {
            return Err(Refused("traversal"));
        }
        if !seen.insert(name.clone()) {
            return Err(Refused("duplicate"));
        }
        if name == "word/vbaProject.bin" || name.ends_with(".bin") && name.contains("vba") {
            return Err(Refused("macro"));
        }
        if name == "word/document.xml" {
            has_document = true;
        }
        if name == "[Content_Types].xml" {
            has_content_types = true;
        }
        if buf.len() > MAX_ENTRY_BYTES {
            return Err(Refused("entry_too_large"));
        }
        total = total.checked_add(buf.len()).ok_or(Refused("expanded"))?;
        if total > MAX_EXPANDED_BYTES {
            return Err(Refused("expanded"));
        }
        if (name.ends_with(".xml") || name.ends_with(".rels"))
            && (buf.windows(9).any(|w| w == b"<!DOCTYPE") || buf.windows(8).any(|w| w == b"<!ENTITY"))
        {
            return Err(Refused("dtd"));
        }
        if name == "[Content_Types].xml" && (buf.windows(10).any(|w| w == b"macroEnabled") || buf.windows(3).any(|w| w == b"vba")) {
            return Err(Refused("macro"));
        }
    }
    if !has_document || !has_content_types {
        return Err(Refused("not_docx"));
    }
    Ok(())
}
