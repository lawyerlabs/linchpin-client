//! Bounded ZIP and XML validation before a document parser receives an upload.
//! Each XML part is parsed once; errors contain fixed codes, never package text.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read};

use quick_xml::events::{BytesStart, Event};
use quick_xml::name::ResolveResult;
use quick_xml::reader::NsReader;
use zip::ZipArchive;

use crate::Error;

pub const MAX_DOCX_BYTES: usize = 10 * 1024 * 1024;
pub const MAX_EXPANDED_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_ENTRIES: usize = 256;
pub const MAX_ENTRY_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_XML_PART_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_XML_TOTAL_BYTES: usize = 16 * 1024 * 1024;
/// Package-wide budgets bound the downstream document model, not just this parser.
pub const MAX_XML_ELEMENTS: usize = 100_000;
pub const MAX_XML_ATTRIBUTES: usize = 200_000;
pub const MAX_ELEMENT_ATTRIBUTES: usize = 128;
/// Room for a real long link. The document model copies a value into every node that uses it,
/// so this limits the copies but gives no hard memory limit.
pub const MAX_XML_ATTRIBUTE_BYTES: usize = 8192;
pub const MAX_XML_DEPTH: usize = 32;

const WML: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const TYPES_NS: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const RELS_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const MAIN_TYPE: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
const RELS_TYPE: &str = "application/vnd.openxmlformats-package.relationships+xml";
const HYPERLINK_TYPE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink";

/// PNG, JPEG, GIF, BMP, WebP, TIFF (both byte orders) and ICO.
const RASTER_STARTS: [&[u8]; 8] = [b"\x89PNG", b"\xff\xd8", b"GIF8", b"BM", b"RIFF", b"II*\0", b"MM\0*", b"\0\0\x01\0"];

type Types = BTreeMap<String, String>;

fn refused(code: &'static str) -> Error {
    Error::refused(code)
}

pub fn check_docx(docx: &[u8]) -> Result<(), Error> {
    if docx.is_empty() || docx.len() > MAX_DOCX_BYTES {
        return Err(refused("too_large"));
    }
    let mut archive = ZipArchive::new(Cursor::new(docx)).map_err(|_| refused("not_zip"))?;
    if archive.is_empty() || archive.len() > MAX_ENTRIES {
        return Err(refused("too_many_entries"));
    }
    // The archive keeps only the last of two equal names, so the loop below cannot see the first.
    if archive.has_duplicate_names() {
        return Err(refused("duplicate_name"));
    }
    let mut entries = BTreeMap::new();
    let mut names = BTreeSet::new();
    let mut expanded = 0usize;
    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(|_| refused("not_zip"))?;
        if entry.encrypted() {
            return Err(refused("encrypted"));
        }
        let name = entry.name().map_err(|_| refused("bad_name"))?.into_owned();
        check_name(&name)?;
        if !names.insert(name.to_lowercase()) {
            return Err(refused("duplicate_name"));
        }
        let cap = MAX_ENTRY_BYTES.min(MAX_EXPANDED_BYTES - expanded);
        let mut bytes = Vec::new();
        entry.take(cap as u64 + 1).read_to_end(&mut bytes).map_err(|_| refused("bad_entry"))?;
        if bytes.len() > cap {
            return Err(refused("expanded_too_large"));
        }
        expanded += bytes.len();
        entries.insert(name, bytes);
    }
    let mut budget = Budget::default();
    let mut defaults = Types::new();
    let mut overrides = Types::new();
    let types = entries.get("[Content_Types].xml").ok_or_else(|| refused("no_content_types"))?;
    parse_xml(types, &mut budget, |depth, ns, name, attrs| {
        if depth == 1 {
            return expect_root(ns, name, TYPES_NS, "Types");
        }
        if depth != 2 || ns != TYPES_NS {
            return Err(refused("bad_content_types"));
        }
        let ty = required(attrs, "ContentType")?;
        if !known_type(ty) {
            return Err(refused("unknown_type"));
        }
        let replaced = match name {
            "Default" => defaults.insert(required(attrs, "Extension")?.to_ascii_lowercase(), ty.to_owned()),
            "Override" => overrides.insert(required(attrs, "PartName")?.to_owned(), ty.to_owned()),
            _ => return Err(refused("bad_content_types")),
        };
        if replaced.is_some() {
            return Err(refused("bad_content_types"));
        }
        Ok(())
    })?;
    let mut main = false;
    for (name, bytes) in &entries {
        if name == "[Content_Types].xml" {
            continue;
        }
        let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        let ty = overrides.get(&format!("/{name}")).or_else(|| defaults.get(&ext)).ok_or_else(|| refused("part_without_type"))?;
        if !known_type(ty) {
            return Err(refused("unknown_type"));
        }
        if ty == MAIN_TYPE {
            if main {
                return Err(refused("two_main_parts"));
            }
            main = true;
        }
        // A picture is not parsed below, so XML must not pass as one.
        if ty.starts_with("image/") && !RASTER_STARTS.iter().any(|start| bytes.starts_with(start)) {
            return Err(refused("not_a_picture"));
        }
        let rels = ext == "rels" || ty == RELS_TYPE;
        if ext == "xml" || rels || ty.ends_with("+xml") || ty == "application/xml" {
            parse_xml(bytes, &mut budget, |depth, ns, local, attrs| {
                if depth == 1 && ty == MAIN_TYPE {
                    expect_root(ns, local, WML, "document")?;
                }
                if rels {
                    if depth == 1 {
                        return expect_root(ns, local, RELS_NS, "Relationships");
                    }
                    if depth != 2 || ns != RELS_NS || local != "Relationship" {
                        return Err(refused("bad_relationship"));
                    }
                    check_relationship(attrs)?;
                }
                Ok(())
            })?;
        }
    }
    if !main {
        return Err(refused("no_main_part"));
    }
    Ok(())
}

fn check_name(name: &str) -> Result<(), Error> {
    if name.contains(['\\', ':', '%', '\0']) || name.starts_with('/') || name.split('/').any(|s| matches!(s, "" | "." | "..")) || forbidden(name) {
        return Err(refused("bad_name"));
    }
    Ok(())
}

fn forbidden(s: &str) -> bool {
    let s = s.to_ascii_lowercase();
    ["vbaproject", "activex", "embeddings", "attachedtoolbar", "altchunk", "afchunk", "oleobject"].iter().any(|bad| s.contains(bad))
}

fn known_type(ty: &str) -> bool {
    if let Some(kind) = ty.strip_prefix("application/vnd.openxmlformats-officedocument.wordprocessingml.") {
        return matches!(
            kind,
            "document.main+xml"
                | "document.glossary+xml"
                | "header+xml"
                | "footer+xml"
                | "styles+xml"
                | "numbering+xml"
                | "settings+xml"
                | "fontTable+xml"
                | "footnotes+xml"
                | "endnotes+xml"
                | "comments+xml"
                | "commentsExtended+xml"
                | "commentsIds+xml"
                | "commentsExtensible+xml"
        );
    }
    matches!(
        ty,
        "application/vnd.openxmlformats-officedocument.theme+xml"
            | "application/vnd.openxmlformats-package.core-properties+xml"
            | "application/vnd.openxmlformats-officedocument.extended-properties+xml"
            | "application/vnd.openxmlformats-officedocument.custom-properties+xml"
            | "application/vnd.openxmlformats-officedocument.customXml+xml"
            | "application/vnd.openxmlformats-officedocument.customXmlProperties+xml"
            | RELS_TYPE
            | "application/xml"
            | "image/png"
            | "image/jpeg"
            | "image/gif"
            | "image/bmp"
            | "image/webp"
            | "image/tiff"
            | "image/x-icon"
    )
}

fn check_relationship(attrs: &Types) -> Result<(), Error> {
    let ty = required(attrs, "Type")?;
    let target = required(attrs, "Target")?;
    required(attrs, "Id")?;
    if forbidden(ty) || forbidden(target) {
        return Err(refused("forbidden_relationship"));
    }
    match attrs.get("TargetMode").map(String::as_str).unwrap_or("Internal") {
        "External" => {
            let lower = target.to_ascii_lowercase();
            if ty != HYPERLINK_TYPE || !["http://", "https://", "mailto:"].iter().any(|s| lower.starts_with(s)) {
                return Err(refused("external_relationship"));
            }
        }
        "Internal" if !target.contains([':', '\\']) && !target.starts_with("//") => {}
        _ => return Err(refused("bad_relationship")),
    }
    Ok(())
}

fn required<'a>(attrs: &'a Types, key: &str) -> Result<&'a str, Error> {
    attrs.get(key).filter(|v| !v.is_empty()).map(String::as_str).ok_or_else(|| refused("bad_package_xml"))
}

fn expect_root(ns: &str, local: &str, want_ns: &str, want_local: &str) -> Result<(), Error> {
    if ns != want_ns || local != want_local { Err(refused("bad_root")) } else { Ok(()) }
}

#[derive(Default)]
struct Budget {
    bytes: usize,
    elements: usize,
    attributes: usize,
}

fn legal_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..='\u{10ffff}')
}

fn name_start(c: char) -> bool {
    matches!(c, '_' | 'A'..='Z' | 'a'..='z' | '\u{c0}'..='\u{d6}' | '\u{d8}'..='\u{f6}' | '\u{f8}'..='\u{2ff}' | '\u{370}'..='\u{37d}' | '\u{37f}'..='\u{1fff}' | '\u{200c}'..='\u{200d}' | '\u{2070}'..='\u{218f}' | '\u{2c00}'..='\u{2fef}' | '\u{3001}'..='\u{d7ff}' | '\u{f900}'..='\u{fdcf}' | '\u{fdf0}'..='\u{fffd}' | '\u{10000}'..='\u{effff}')
}

fn valid_name(name: &str) -> bool {
    name.split(':').count() <= 2
        && name.split(':').all(|part| {
            let mut chars = part.chars();
            chars.next().is_some_and(name_start)
                && chars.all(|c| name_start(c) || matches!(c, '-' | '.' | '0'..='9' | '\u{b7}' | '\u{300}'..='\u{36f}' | '\u{203f}'..='\u{2040}'))
        })
}

fn parse_xml(data: &[u8], budget: &mut Budget, mut element: impl FnMut(usize, &str, &str, &Types) -> Result<(), Error>) -> Result<(), Error> {
    budget.bytes += data.len();
    if data.len() > MAX_XML_PART_BYTES || budget.bytes > MAX_XML_TOTAL_BYTES {
        return Err(refused("xml_too_large"));
    }
    let text = std::str::from_utf8(data).map_err(|_| refused("not_utf8"))?;
    if !text.chars().all(legal_char) {
        return Err(refused("bad_xml"));
    }
    let mut reader = NsReader::from_reader(data);
    reader.config_mut().check_comments = true;
    let mut depth = 0usize;
    let mut root = false;
    let mut first = true;
    loop {
        let event = reader.read_event().map_err(|_| refused("bad_xml"))?;
        let was_first = std::mem::replace(&mut first, false);
        match &event {
            Event::Start(e) | Event::Empty(e) => {
                if depth == 0 {
                    if root {
                        return Err(refused("bad_xml"));
                    }
                    root = true;
                }
                budget.elements += 1;
                if depth + 1 > MAX_XML_DEPTH || budget.elements > MAX_XML_ELEMENTS {
                    return Err(refused("xml_limits"));
                }
                let (ns, local) = reader.resolver().resolve_element(e.name());
                let ns = match ns {
                    ResolveResult::Bound(ns) => ns.into_inner(),
                    ResolveResult::Unbound => "",
                    ResolveResult::Unknown(_) => return Err(refused("bad_xml")),
                };
                let local = local.into_inner();
                let attrs = attributes(e, &reader, budget)?;
                element(depth + 1, ns, local, &attrs)?;
                if matches!(event, Event::Start(_)) {
                    depth += 1;
                }
            }
            Event::End(_) => depth = depth.checked_sub(1).ok_or_else(|| refused("bad_xml"))?,
            Event::DocType(_) => return Err(refused("dtd")),
            Event::Decl(e) => {
                if !was_first
                    || root
                    || depth != 0
                    || e.version().map_or(true, |v| v != "1.0")
                    || e.encoding().is_some_and(|v| v.map_or(true, |v| !v.eq_ignore_ascii_case("UTF-8")))
                {
                    return Err(refused("not_utf8"));
                }
            }
            Event::Text(e) if depth == 0 && !e.as_ref().bytes().all(|b| b.is_ascii_whitespace()) => return Err(refused("bad_xml")),
            Event::CData(_) if depth == 0 => return Err(refused("bad_xml")),
            Event::GeneralRef(e) => {
                if depth == 0
                    || match e.resolve_char_ref() {
                        Ok(Some(c)) => !legal_char(c),
                        Ok(None) => !matches!(e.as_ref(), "lt" | "gt" | "amp" | "apos" | "quot"),
                        Err(_) => true,
                    }
                {
                    return Err(refused("bad_xml"));
                }
            }
            Event::Eof => return if root && depth == 0 { Ok(()) } else { Err(refused("bad_xml")) },
            _ => {}
        }
    }
}

fn attributes(e: &BytesStart<'_>, reader: &NsReader<&[u8]>, budget: &mut Budget) -> Result<Types, Error> {
    let qname = e.name().into_inner();
    if !valid_name(qname) {
        return Err(refused("bad_xml"));
    }
    let mut out = Types::new();
    let mut expanded = BTreeSet::new();
    for (count, attr) in e.attributes().enumerate() {
        budget.attributes += 1;
        if count >= MAX_ELEMENT_ATTRIBUTES || budget.attributes > MAX_XML_ATTRIBUTES {
            return Err(refused("xml_limits"));
        }
        let attr = attr.map_err(|_| refused("bad_xml"))?;
        let name = attr.key.into_inner();
        if !valid_name(name) || attr.value.contains('<') {
            return Err(refused("bad_xml"));
        }
        if attr.value.len() > MAX_XML_ATTRIBUTE_BYTES {
            return Err(refused("xml_limits"));
        }
        let value = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0).map_err(|_| refused("bad_xml"))?;
        if value.len() > MAX_XML_ATTRIBUTE_BYTES {
            return Err(refused("xml_limits"));
        }
        if !value.chars().all(legal_char) {
            return Err(refused("bad_xml"));
        }
        if name == "xmlns" || name.starts_with("xmlns:") {
            continue;
        }
        let (ns, local) = reader.resolver().resolve_attribute(attr.key);
        let ns = match ns {
            ResolveResult::Bound(ns) => ns.into_inner(),
            ResolveResult::Unbound => "",
            ResolveResult::Unknown(_) => return Err(refused("bad_xml")),
        };
        if !expanded.insert((ns.to_owned(), local.into_inner().to_owned())) {
            return Err(refused("bad_xml"));
        }
        out.insert(name.to_owned(), value.into_owned());
    }
    Ok(out)
}
