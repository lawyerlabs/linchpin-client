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
const WML_STRICT: &str = "http://purl.oclc.org/ooxml/wordprocessingml/main";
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
                | "webSettings+xml"
                | "people+xml"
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
            | "application/vnd.ms-word.stylesWithEffects+xml"
            | "application/vnd.ms-office.classificationlabels+xml"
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
    let mode = attrs.get("TargetMode").map(String::as_str).unwrap_or("Internal");
    // An external link names no part of this package, so its words do not matter.
    let link = mode == "External" && ty == HYPERLINK_TYPE;
    if forbidden(ty) || (!link && forbidden(target)) {
        return Err(refused("forbidden_relationship"));
    }
    match mode {
        "External" if link => {
            let lower = target.to_ascii_lowercase();
            if !["http://", "https://", "mailto:", "tel:"].iter().any(|s| lower.starts_with(s)) {
                return Err(refused("link_not_allowed"));
            }
        }
        "External" => return Err(refused("external_relationship")),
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

/// Fields that read another file, start a program or query a database.
const ACTIVE_FIELDS: [&str; 8] = ["DDE", "DDEAUTO", "LINK", "INCLUDETEXT", "INCLUDE", "INCLUDEPICTURE", "IMPORT", "DATABASE"];

/// The first word of a field instruction, collected from any number of text parts.
#[derive(Default)]
struct FieldName {
    text: String,
    done: bool,
}

impl FieldName {
    fn push(&mut self, text: &str) -> Result<(), Error> {
        for c in text.chars() {
            if self.done {
                return Ok(());
            }
            if c.is_alphanumeric() {
                self.text.push(c);
                self.done = self.text.len() > 32; // longer than every known name
            } else if !self.text.is_empty() || !c.is_whitespace() {
                self.done = true;
                self.check()?;
            }
        }
        Ok(())
    }

    /// No part of the name was read, or all of it.
    fn can_nest(&self) -> bool {
        self.done || self.text.is_empty()
    }

    fn check(&self) -> Result<(), Error> {
        if ACTIVE_FIELDS.iter().any(|name| self.text.eq_ignore_ascii_case(name)) { Err(refused("active_field")) } else { Ok(()) }
    }
}

/// A complex field between its begin and end marks.
#[derive(Default)]
struct Field {
    name: FieldName,
    /// The name with the text of tracked deletions, which is the name if they are rejected.
    deleted: FieldName,
    in_result: bool,
}

/// Finds active fields in one XML part. A reader can skip an element that it does not know
/// (such as an `mc:Choice`), and a text box is a text of its own. So the marks of a field must
/// not cross the edge of such an element; if they do, the name is not certain and is refused.
struct Fields {
    /// The depth of the element that opened each scope, and the open fields in it.
    scopes: Vec<(usize, Vec<Field>)>,
    /// The depth of the open text element, and whether it is a tracked deletion.
    reading: Option<(usize, bool)>,
}

impl Default for Fields {
    fn default() -> Self {
        Self { scopes: vec![(0, Vec::new())], reading: None }
    }
}

impl Fields {
    fn open(&mut self) -> Option<&mut Vec<Field>> {
        self.scopes.last_mut().map(|(_, fields)| fields)
    }

    /// The innermost open field. None is an error in an inner scope only: there the mark
    /// can belong to a field outside it.
    fn innermost(&mut self) -> Result<Option<&mut Field>, Error> {
        let inner = self.scopes.len() > 1;
        match self.open().and_then(|fields| fields.last_mut()) {
            None if inner => Err(refused("active_field")),
            field => Ok(field),
        }
    }

    /// A field inside an instruction must come after the name, else its result is part of the name.
    fn nested(&mut self) -> Result<(), Error> {
        if let Some(field) = self.open().and_then(|fields| fields.last_mut())
            && !field.in_result
            && !(field.name.can_nest() && field.deleted.can_nest() && (field.name.done || field.deleted.done))
        {
            return Err(refused("active_field"));
        }
        Ok(())
    }

    fn start(&mut self, depth: usize, ns: &str, local: &str, attrs: &Types) -> Result<(), Error> {
        if !matches!(ns, WML | WML_STRICT) {
            self.scopes.push((depth, Vec::new()));
            return Ok(());
        }
        match local {
            "txbxContent" => self.scopes.push((depth, Vec::new())),
            "mailMerge" => return Err(refused("active_field")),
            "fldSimple" => {
                self.nested()?;
                for instr in ["w:instr", "instr"].iter().filter_map(|key| attrs.get(*key)) {
                    let mut name = FieldName::default();
                    name.push(instr)?;
                    name.check()?;
                }
            }
            "fldChar" => match attrs.get("w:fldCharType").map(String::as_str) {
                Some("begin") => {
                    self.nested()?;
                    if let Some(fields) = self.open() {
                        fields.push(Field::default());
                    }
                }
                Some("separate") => {
                    if let Some(field) = self.innermost()? {
                        field.in_result = true;
                    }
                }
                Some("end") => {
                    self.innermost()?;
                    self.open().and_then(Vec::pop);
                }
                _ => return Err(refused("active_field")),
            },
            "instrText" | "delInstrText" => {
                self.innermost()?;
                self.reading = Some((depth, local == "delInstrText"));
            }
            // Word keeps ordinary text before the separator as part of the instruction.
            "t" | "delText" => self.reading = Some((depth, local == "delText")),
            _ => {}
        }
        Ok(())
    }

    fn text(&mut self, text: &str) -> Result<(), Error> {
        let Some((_, deleted)) = self.reading else { return Ok(()) };
        match self.open().and_then(|fields| fields.last_mut()) {
            Some(field) if !field.in_result => {
                field.deleted.push(text)?;
                if deleted { Ok(()) } else { field.name.push(text) }
            }
            _ => Ok(()),
        }
    }

    fn end(&mut self, depth: usize) -> Result<(), Error> {
        if self.reading.is_some_and(|(at, _)| at == depth) {
            self.reading = None;
            // The next part may be in a new paragraph, which also ends a name.
            if let Some(field) = self.open().and_then(|fields| fields.last_mut()) {
                field.name.check()?;
                field.deleted.check()?;
            }
        }
        if self.scopes.last().is_some_and(|(at, _)| *at == depth && depth > 0) && self.scopes.pop().is_some_and(|(_, fields)| !fields.is_empty()) {
            return Err(refused("active_field"));
        }
        Ok(())
    }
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
    let mut fields = Fields::default();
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
                fields.start(depth + 1, ns, local, &attrs)?;
                if matches!(event, Event::Start(_)) {
                    depth += 1;
                } else {
                    fields.end(depth + 1)?;
                }
            }
            Event::End(_) => {
                fields.end(depth)?;
                depth = depth.checked_sub(1).ok_or_else(|| refused("bad_xml"))?;
            }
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
            Event::Text(e) => fields.text(e.as_ref())?,
            Event::CData(e) => fields.text(e.as_ref())?,
            Event::GeneralRef(e) => {
                let c = match e.resolve_char_ref() {
                    Ok(Some(c)) if legal_char(c) => c,
                    // Each of the five named characters ends a field name, as '&' does.
                    Ok(None) if matches!(e.as_ref(), "lt" | "gt" | "amp" | "apos" | "quot") => '&',
                    _ => return Err(refused("bad_xml")),
                };
                if depth == 0 {
                    return Err(refused("bad_xml"));
                }
                fields.text(c.encode_utf8(&mut [0; 4]))?;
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
        // The callers read only plain names and, as "w:name", those of WordprocessingML.
        let key = match ns {
            "" => name.to_owned(),
            WML | WML_STRICT => format!("w:{}", local.into_inner()),
            _ => continue,
        };
        if out.insert(key, value.into_owned()).is_some() {
            return Err(refused("bad_xml"));
        }
    }
    Ok(out)
}
