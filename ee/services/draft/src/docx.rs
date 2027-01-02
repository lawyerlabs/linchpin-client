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
const MATH: [&str; 2] = ["http://schemas.openxmlformats.org/officeDocument/2006/math", "http://purl.oclc.org/ooxml/officeDocument/math"];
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
    check_links(docx).map(drop)
}

/// The same check. It gives the addresses of the links to other places.
pub(crate) fn check_links(docx: &[u8]) -> Result<BTreeSet<String>, Error> {
    checked_document(docx).map(|(links, _)| links)
}

/// The checked main part, located by its declared content type rather than a fixed ZIP path.
pub(crate) fn checked_document(docx: &[u8]) -> Result<(BTreeSet<String>, Vec<u8>), Error> {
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
    let mut main = None;
    let mut links = BTreeSet::new();
    for (name, bytes) in &entries {
        if name == "[Content_Types].xml" {
            continue;
        }
        let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        let ty = overrides.get(&format!("/{name}")).or_else(|| defaults.get(&ext)).ok_or_else(|| refused("part_without_type"))?;
        if !known_type(ty) {
            return Err(refused("unknown_type"));
        }
        if ty == MAIN_TYPE && main.replace(name.clone()).is_some() {
            return Err(refused("two_main_parts"));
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
                    links.extend(check_relationship(attrs)?);
                }
                Ok(())
            })?;
        }
    }
    let document = main.and_then(|name| entries.remove(&name)).ok_or_else(|| refused("no_main_part"))?;
    Ok((links, document))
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

/// Gives the address if this is a link to another place.
fn check_relationship(attrs: &Types) -> Result<Option<String>, Error> {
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
            if !link_allowed(target) {
                return Err(refused("link_not_allowed"));
            }
        }
        "External" => return Err(refused("external_relationship")),
        "Internal" if !target.contains([':', '\\']) && !target.starts_with("//") => {}
        _ => return Err(refused("bad_relationship")),
    }
    Ok(link.then(|| target.to_owned()))
}

fn required<'a>(attrs: &'a Types, key: &str) -> Result<&'a str, Error> {
    attrs.get(key).filter(|v| !v.is_empty()).map(String::as_str).ok_or_else(|| refused("bad_package_xml"))
}

fn expect_root(ns: &str, local: &str, want_ns: &str, want_local: &str) -> Result<(), Error> {
    if ns != want_ns || local != want_local { Err(refused("bad_root")) } else { Ok(()) }
}

/// Fields that read another file, start a program or query a database.
const ACTIVE_FIELDS: [&str; 9] = ["DDE", "DDEAUTO", "LINK", "INCLUDETEXT", "INCLUDE", "INCLUDEPICTURE", "IMPORT", "DATABASE", "RD"];

/// A field from its begin mark to its end mark.
#[derive(Default)]
struct Field {
    /// The instruction without the space before it.
    instruction: String,
    /// A part of the instruction is not certain: a nested field or another tracked change.
    unsure: bool,
    /// The tracked change that holds the begin mark.
    change: usize,
    /// Something of another change came after the last part of the instruction.
    crossed: bool,
    in_result: bool,
}

impl Field {
    fn push(&mut self, text: &str) {
        self.instruction.push_str(if self.instruction.is_empty() { text.trim_start() } else { text });
    }

    /// The first word, and whether it is complete.
    fn name(&self) -> (&str, bool) {
        // One character more than every known name is enough, and limits the work.
        let len = self.instruction.chars().take(33).take_while(|c| c.is_alphanumeric()).map(char::len_utf8).sum();
        (&self.instruction[..len], self.instruction.len() > len)
    }

    /// Refuses a name that is active, or that a reader could see in another way.
    fn check_name(&self) -> Result<(), Error> {
        let start = self.instruction.chars().next();
        let mut word = self.instruction.chars().take(33).take_while(|c| c.is_alphanumeric() || invisible(*c));
        if start.is_some_and(|c| !(c.is_alphabetic() || matches!(c, '_' | '='))) || word.any(invisible) {
            return Err(refused("active_field"));
        }
        let (name, _) = self.name();
        if ACTIVE_FIELDS.iter().any(|active| name.eq_ignore_ascii_case(active)) { Err(refused("active_field")) } else { Ok(()) }
    }

    /// The instruction is complete: a link must have an allowed target.
    fn check(&self) -> Result<(), Error> {
        self.check_name()?;
        let (name, _) = self.name();
        if name.eq_ignore_ascii_case("HYPERLINK") && (self.unsure || !link_field_allowed(&self.instruction[name.len()..])) {
            return Err(refused("link_not_allowed"));
        }
        Ok(())
    }
}

/// Characters that a reader does not show: controls, zero-width, direction, fillers and selectors.
fn invisible(c: char) -> bool {
    c.is_control() && !matches!(c, '\t' | '\n' | '\r')
        || matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}'..='\u{1160}' | '\u{17b4}'..='\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
}

fn link_allowed(target: &str) -> bool {
    let lower = target.to_ascii_lowercase();
    ["http://", "https://", "mailto:", "tel:"].iter().any(|scheme| lower.starts_with(scheme))
}

/// Reads the text after the name HYPERLINK. False if the target is not allowed or not certain.
fn link_field_allowed(mut rest: &str) -> bool {
    let mut found = false;
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            return true; // no target, or an allowed one: a bookmark is in this document
        }
        if let Some(switch) = rest.strip_prefix('\\')
            && let Some(c) = switch.chars().next().filter(|c| *c != '\\')
        {
            rest = &switch[c.len_utf8()..];
            match c.to_ascii_lowercase() {
                'h' | 'm' | 'n' => {}
                'l' | 'o' | 't' | '*' => match field_word(rest.trim_start()) {
                    Some((_, after)) => rest = after,
                    None => return false,
                },
                _ => return false,
            }
            continue;
        }
        let Some((target, after)) = field_word(rest) else { return false };
        if found || !(target.is_empty() || link_allowed(&target) && !target.contains(char::is_control)) {
            return false;
        }
        found = true;
        rest = after;
    }
}

/// One word of an instruction, with or without quotes, and the text after it. None if its end or
/// an escape is not certain.
fn field_word(text: &str) -> Option<(String, &str)> {
    let quoted = text.starts_with('"');
    let mut word = String::new();
    let mut chars = text.char_indices().skip(usize::from(quoted));
    while let Some((at, c)) = chars.next() {
        match c {
            '"' if quoted => {
                let after = &text[at + 1..];
                return after.chars().next().is_none_or(|c| c.is_whitespace() || c == '\\').then_some((word, after));
            }
            '"' => return None,
            '\\' => word.push(chars.next().map(|(_, c)| c).filter(|c| matches!(c, '\\' | '"'))?),
            c if !quoted && c.is_whitespace() => return Some((word, &text[at..])),
            c => word.push(c),
        }
    }
    (!quoted && !word.is_empty()).then_some((word, ""))
}

/// An element that a reader can skip or that has a text of its own.
struct Scope {
    depth: usize,
    /// The number of open instructions outside it.
    instructions: usize,
    fields: Vec<Field>,
}

/// An open tracked change.
struct Change {
    depth: usize,
    /// Equal for all elements of one change: the same kinds, persons and times.
    id: usize,
    deleted: bool,
}

/// Finds active fields in one XML part. The name of a field must be certain, whichever parts a
/// reader skips and whichever tracked changes a person accepts. Two rules give that:
/// - A reader can skip an element that it does not know (such as an `mc:Choice`), and a text box
///   is a text of its own. So a field must not cross the edge of such an element.
/// - All marks of a field, and its text up to the end of the name, must be in one tracked change
///   or in none. Then they are all there or all gone. `start` allows one harmless exception.
#[derive(Default)]
struct Fields {
    /// The fields in no scope, then the open scopes.
    fields: Vec<Field>,
    scopes: Vec<Scope>,
    /// The number of open fields that are not in their result.
    instructions: usize,
    changes: Vec<Change>,
    change_ids: BTreeMap<(usize, String), usize>,
    /// The depths of the open runs.
    runs: Vec<usize>,
    /// The depth of the open text element.
    reading: Option<usize>,
}

impl Fields {
    fn open(&mut self) -> &mut Vec<Field> {
        self.scopes.last_mut().map_or(&mut self.fields, |scope| &mut scope.fields)
    }

    fn change(&self) -> usize {
        self.changes.last().map_or(0, |change| change.id)
    }

    /// The innermost open field. None is an error in a scope only: there the mark can belong
    /// to a field outside it.
    fn innermost(&mut self) -> Result<Option<&mut Field>, Error> {
        let inner = !self.scopes.is_empty();
        match self.open().last_mut() {
            None if inner => Err(refused("active_field")),
            field => Ok(field),
        }
    }

    /// Some readers take text in a scope as a part of the instruction around it, others do not.
    fn not_in_outer_instruction(&self) -> Result<(), Error> {
        if self.scopes.last().is_some_and(|scope| scope.instructions > 0) { Err(refused("active_field")) } else { Ok(()) }
    }

    /// A field inside an instruction must come after the name, else its result is part of the name.
    fn nested(&mut self) -> Result<(), Error> {
        self.not_in_outer_instruction()?;
        if let Some(field) = self.open().last_mut()
            && !field.in_result
        {
            field.unsure = true;
            if !field.name().1 {
                return Err(refused("active_field"));
            }
        }
        Ok(())
    }

    fn cross(&mut self) {
        let change = self.change();
        if let Some(field) = self.open().last_mut() {
            field.crossed |= field.change != change;
        }
    }

    /// The instruction goes on. If something of another change is between its parts, a person
    /// can accept one part and reject the other, so only a complete name is certain.
    fn continued(&mut self) -> Result<(), Error> {
        let change = self.change();
        if let Some(field) = self.open().last_mut()
            && !field.in_result
            && (field.crossed || field.change != change)
        {
            field.unsure = true;
            if !field.name().1 {
                return Err(refused("active_field"));
            }
        }
        Ok(())
    }

    /// Something that is not text ends a word. In a name it is ignored, so that a name in
    /// parts is still found; but after HYPERLINK the next word is the target.
    fn divide(&mut self) {
        if let Some(field) = self.open().last_mut()
            && !field.in_result
            && (field.name().1 || field.name().0.eq_ignore_ascii_case("HYPERLINK"))
        {
            field.push("\n");
        }
    }

    fn start_change(&mut self, depth: usize, local: &str, attrs: &Types) {
        let text = |key: &str| attrs.get(key).map_or("", String::as_str);
        let key = (self.change(), format!("{local}\n{}\n{}", text("w:author"), text("w:date")));
        let next = self.change_ids.len() + 1;
        let id = *self.change_ids.entry(key).or_insert(next);
        let deleted = local == "del" || self.changes.last().is_some_and(|change| change.deleted);
        self.changes.push(Change { depth, id, deleted });
    }

    fn start_text(&mut self, depth: usize, deleted: bool) -> Result<(), Error> {
        self.not_in_outer_instruction()?;
        self.reading = Some(depth);
        let in_deletion = self.changes.last().is_some_and(|change| change.deleted);
        self.continued()?;
        // Readers do not agree on deleted text outside a deletion, or the other way round.
        if deleted != in_deletion && self.open().last().is_some_and(|field| !field.in_result) {
            return Err(refused("active_field"));
        }
        Ok(())
    }

    fn start(&mut self, depth: usize, ns: &str, local: &str, attrs: &Types) -> Result<(), Error> {
        // An empty run is nothing: Word drops it, so the changes around it are still one.
        if self.runs.last().is_some_and(|run| run + 1 == depth) && local != "rPr" {
            self.cross();
        }
        // Word puts the marks of a field in the runs of an equation, so an equation is no scope.
        let math = MATH.contains(&ns);
        if math && !matches!(local, "r" | "t") {
            return Ok(());
        }
        if !(math || matches!(ns, WML | WML_STRICT)) || local == "txbxContent" {
            self.scopes.push(Scope { depth, instructions: self.instructions, fields: Vec::new() });
            return Ok(());
        }
        match local {
            "mailMerge" => return Err(refused("active_field")),
            // A person can delete a row or a cell with the part of an instruction that is in it.
            "tbl" | "tr" | "tc" => self.nested()?,
            "ins" | "del" | "moveFrom" | "moveTo" => self.start_change(depth, local, attrs),
            "fldSimple" => {
                self.nested()?;
                for instr in ["w:instr", "instr"].iter().filter_map(|key| attrs.get(*key)) {
                    let mut field = Field::default();
                    field.push(instr);
                    field.check()?;
                }
            }
            "fldChar" => {
                let change = self.change();
                match attrs.get("w:fldCharType").map(String::as_str) {
                    Some("begin") => {
                        self.nested()?;
                        self.open().push(Field { change, ..Field::default() });
                        self.instructions += 1;
                    }
                    Some(kind @ ("separate" | "end")) => {
                        // Word writes the separator of an inserted field outside the insertion, and the
                        // document library the end of a table of contents. If the rest goes, such a mark
                        // is one of a field around it. That changes no name if all of those, also
                        // outside a text box, are in their result: then no instruction is open.
                        let open = self.instructions;
                        let Some(field) = self.innermost()? else { return Ok(()) };
                        let (separate, in_result) = (kind == "separate", field.in_result);
                        let stays = change == 0 && open == usize::from(!in_result) && separate != in_result;
                        if (separate && in_result) || (field.change != change && !stays) {
                            return Err(refused("active_field"));
                        }
                        if !in_result {
                            if !stays {
                                self.continued()?;
                            }
                            self.innermost()?.map_or(Ok(()), |field| field.check())?;
                            self.instructions -= 1;
                        }
                        if separate {
                            self.innermost()?.into_iter().for_each(|field| field.in_result = true);
                        } else {
                            self.open().pop();
                        }
                    }
                    _ => return Err(refused("active_field")),
                }
            }
            "instrText" | "delInstrText" => {
                self.innermost()?;
                self.start_text(depth, local == "delInstrText")?;
            }
            // Word keeps ordinary text before the separator as part of the instruction.
            "t" | "delText" => self.start_text(depth, local == "delText")?,
            "r" => self.runs.push(depth),
            "p" => {
                self.cross();
                self.divide();
            }
            "tab" | "br" | "cr" | "sym" | "noBreakHyphen" | "softHyphen" => self.divide(),
            _ => {}
        }
        Ok(())
    }

    fn text(&mut self, text: &str) {
        if self.reading.is_some()
            && let Some(field) = self.open().last_mut()
            && !field.in_result
        {
            field.push(text);
        }
    }

    fn end(&mut self, depth: usize) -> Result<(), Error> {
        if self.reading == Some(depth) {
            self.reading = None;
            // The next part may be in a new paragraph, which also ends a name.
            if let Some(field) = self.open().last_mut()
                && !field.in_result
            {
                field.check_name()?;
            }
        }
        if self.runs.last() == Some(&depth) {
            self.runs.pop();
        }
        if self.changes.last().is_some_and(|change| change.depth == depth) {
            self.changes.pop();
        }
        if self.scopes.last().is_some_and(|scope| scope.depth == depth) && self.scopes.pop().is_some_and(|scope| !scope.fields.is_empty()) {
            return Err(refused("active_field"));
        }
        // An instruction that never ends.
        if depth == 1 {
            self.fields.iter().filter(|field| !field.in_result).try_for_each(Field::check)?;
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
            Event::Text(e) => fields.text(e.as_ref()),
            Event::CData(e) => fields.text(e.as_ref()),
            Event::GeneralRef(e) => {
                let c = match e.resolve_char_ref() {
                    Ok(Some(c)) if legal_char(c) => c,
                    Ok(None) => match e.as_ref() {
                        "lt" => '<',
                        "gt" => '>',
                        "amp" => '&',
                        "apos" => '\'',
                        "quot" => '"',
                        _ => return Err(refused("bad_xml")),
                    },
                    _ => return Err(refused("bad_xml")),
                };
                if depth == 0 {
                    return Err(refused("bad_xml"));
                }
                fields.text(c.encode_utf8(&mut [0; 4]));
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

/// Results of screening analysis.
pub struct ScreenedParts {
    /// Text extracted from non-body parts: (part_name, text).
    pub other_texts: Vec<(String, String)>,
    /// Whether the package contains image entries.
    pub has_images: bool,
    /// Whether a comments part exists.
    pub has_comments: bool,
    /// Whether tracked changes exist in the main document.
    pub has_tracked_changes: bool,
    /// Whether custom XML data parts exist.
    pub has_custom_xml: bool,
    /// Targets of external relationships (mailto:, http:, etc.).
    pub relationship_targets: Vec<String>,
}

const IMAGE_TYPES: [&str; 7] = [
    "image/png",
    "image/jpeg",
    "image/gif",
    "image/bmp",
    "image/webp",
    "image/tiff",
    "image/x-icon",
];

/// Extract screening information from a DOCX package.
/// Validates the package and returns text from all parts, part metadata, and relationship targets.
/// Fails closed if any part cannot be read.
pub fn screen_parts(docx: &[u8]) -> Result<ScreenedParts, Error> {
    if docx.is_empty() || docx.len() > MAX_DOCX_BYTES {
        return Err(refused("too_large"));
    }
    let mut archive = ZipArchive::new(Cursor::new(docx)).map_err(|_| refused("not_zip"))?;
    if archive.is_empty() || archive.len() > MAX_ENTRIES {
        return Err(refused("too_many_entries"));
    }
    if archive.has_duplicate_names() {
        return Err(refused("duplicate_name"));
    }
    let mut entries = BTreeMap::new();
    let mut names = BTreeSet::new();
    let mut expanded = 0usize;
    let mut has_images = false;
    let mut has_comments = false;
    let mut has_custom_xml = false;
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
        entries.insert(name.clone(), bytes);
        // Classify entry while iterating
        let lower = name.to_ascii_lowercase();
        if lower.contains("customxml") || name.starts_with("customXml/") {
            has_custom_xml = true;
        }
        if lower.contains("/comments") && !lower.contains("commentsIds") && !lower.contains("commentsExtended") && !lower.contains("commentsExtensible") {
            has_comments = true;
        }
        if IMAGE_TYPES.iter().any(|t| lower.ends_with(t.trim_start_matches("image/")))
            || matches!(name.rsplit('.').next(), Some("png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "tiff" | "tif" | "ico"))
        {
            has_images = true;
        }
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
        if IMAGE_TYPES.contains(&ty) {
            has_images = true;
        }
        if ty.ends_with("comments+xml") && !ty.contains("Ids") && !ty.contains("Extended") && !ty.contains("Extensible") {
            has_comments = true;
        }
        if ty.contains("customXml") {
            has_custom_xml = true;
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

    // Validate all entries, collect relationship targets and detect tracked changes
    let mut other_texts = Vec::new();
    let mut has_tracked_changes = false;
    let mut relationship_targets = Vec::new();

    let text_parts: [&str; 6] = ["header", "footer", "footnotes", "endnotes", "glossary", "document"];

    for (name, bytes) in &entries {
        if name == "[Content_Types].xml" {
            continue;
        }
        let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        let ty = overrides.get(&format!("/{name}")).or_else(|| defaults.get(&ext)).ok_or_else(|| refused("part_without_type"))?;
        if !known_type(ty) {
            return Err(refused("unknown_type"));
        }
        if ty.starts_with("image/") && !RASTER_STARTS.iter().any(|start| bytes.starts_with(start)) {
            return Err(refused("not_a_picture"));
        }
        let rels = ext == "rels" || ty == RELS_TYPE;
        let is_text_part = text_parts.iter().any(|p| name.contains(p));
        if ext == "xml" || rels || ty.ends_with("+xml") || ty == "application/xml" {
            // First pass: validate and collect high-level structure
            parse_xml(bytes, &mut budget, |depth, ns, local, attrs| {
                if depth == 1 && !rels && is_text_part && name.contains("document") && !name.contains("glossary") {
                    expect_root(ns, local, WML, "document")?;
                }
                if rels {
                    if depth == 1 {
                        return expect_root(ns, local, RELS_NS, "Relationships");
                    }
                    if depth != 2 || ns != RELS_NS || local != "Relationship" {
                        return Err(refused("bad_relationship"));
                    }
                    let rty = required(attrs, "Type")?;
                    let target = required(attrs, "Target")?;
                    let mode = attrs.get("TargetMode").map(String::as_str).unwrap_or("Internal");
                    if mode == "External" && rty == HYPERLINK_TYPE && link_allowed(target) {
                        relationship_targets.push(target.to_owned());
                    }
                }
                if is_text_part && !rels && matches!(ns, WML | WML_STRICT)
                    && matches!(local, "ins" | "del" | "moveFrom" | "moveTo")
                {
                    has_tracked_changes = true;
                }
                Ok(())
            })?;

            // Second pass: extract text from text-bearing parts (not the main document)
            if is_text_part && !rels && !name.contains("document") {
                let mut inner = NsReader::from_reader(bytes.as_slice());
                inner.config_mut().expand_empty_elements = true;
                let mut part_text = String::new();
                let mut in_t = false;
                loop {
                    match inner.read_event().map_err(|_| refused("bad_xml"))? {
                        Event::Start(e) | Event::Empty(e) => {
                            let (ns, local) = inner.resolver().resolve_element(e.name());
                            let local = local.into_inner();
                            if matches!(ns, ResolveResult::Bound(ns) if matches!(ns.into_inner(), WML | WML_STRICT))
                                && matches!(local, "t" | "delText" | "instrText" | "delInstrText")
                            {
                                in_t = true;
                            }
                            if matches!(ns, ResolveResult::Bound(ns) if matches!(ns.into_inner(), WML | WML_STRICT))
                                && matches!(local, "ins" | "del" | "moveFrom" | "moveTo")
                            {
                                has_tracked_changes = true;
                            }
                        }
                        Event::Text(text) if in_t => {
                            part_text.push_str(&text.xml10_content());
                        }
                        Event::CData(text) if in_t => {
                            part_text.push_str(text.as_ref());
                        }
                        Event::GeneralRef(reference) if in_t => {
                            let encoded = format!("&{};", reference.as_ref());
                            if let Ok(decoded) = quick_xml::escape::unescape(&encoded) {
                                part_text.push_str(&decoded);
                            }
                        }
                        Event::End(_) => {
                            in_t = false;
                        }
                        Event::Eof => break,
                        _ => {}
                    }
                }
                if !part_text.is_empty() {
                    let kind = if name.contains("header") {
                        "header"
                    } else if name.contains("footer") {
                        "footer"
                    } else if name.contains("footnotes") {
                        "footnote"
                    } else if name.contains("endnotes") {
                        "endnote"
                    } else if name.contains("glossary") {
                        "glossary"
                    } else {
                        "other"
                    };
                    other_texts.push((kind.to_owned(), part_text));
                }
            }
        }
    }

    Ok(ScreenedParts {
        other_texts,
        has_images,
        has_comments,
        has_tracked_changes,
        has_custom_xml,
        relationship_targets,
    })
}

/// Remove document properties (core, extended, custom) and people.xml from a DOCX package.
/// Returns a new byte vector with those entries stripped and their content type overrides removed.
pub fn strip_document_properties(docx: &[u8]) -> Result<Vec<u8>, Error> {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    // Validate first
    check_docx(docx)?;

    let prop_prefixes: [&str; 4] = ["docProps/core", "docProps/extended", "docProps/custom", "word/people"];
    let mut source = ZipArchive::new(Cursor::new(docx)).map_err(|_| refused("not_zip"))?;
    let mut output = zip::ZipWriter::new(Cursor::new(Vec::new()));
    output.set_raw_comment(source.comment().to_vec().into_boxed_slice()).map_err(|_| refused("bad_entry"))?;

    for index in 0..source.len() {
        let mut file = source.by_index(index).map_err(|_| refused("bad_entry"))?;
        let name = file.name().map_err(|_| refused("bad_name"))?.into_owned();
        let is_prop = prop_prefixes.iter().any(|p| name.starts_with(p) || name.to_ascii_lowercase().starts_with(p));
        if is_prop {
            continue;
        }
        if name == "[Content_Types].xml" {
            let mut types_bytes = Vec::new();
            file.read_to_end(&mut types_bytes).map_err(|_| refused("bad_entry"))?;
            let types_str = std::str::from_utf8(&types_bytes).map_err(|_| refused("not_utf8"))?;
            // Remove Override entries for property parts
            let cleaned = types_str
                .lines()
                .filter(|line| {
                    !prop_prefixes.iter().any(|p| {
                        let part = format!("/{p}");
                        line.contains(&part) && line.contains("Override")
                    })
                })
                .collect::<Vec<_>>()
                .join("\n");
            // Re-join may change the line count slightly; ensure well-formed
            let options = SimpleFileOptions::default()
                .compression_method(file.compression())
                .last_modified_time(file.last_modified().unwrap_or_default());
            output.start_file(name, options).map_err(|_| refused("bad_entry"))?;
            output.write_all(cleaned.as_bytes()).map_err(|_| refused("bad_entry"))?;
        } else {
            output.raw_copy_file(file).map_err(|_| refused("bad_entry"))?;
        }
    }
    let result = output.finish().map_err(|_| refused("bad_entry"))?.into_inner();
    Ok(result)
}

/// Append reviewed text after the saved body and before its final section properties.
/// Untouched package entries retain their original compressed bytes.
pub(crate) fn append_proposal(docx: &[u8], text: &str) -> Result<Vec<u8>, Error> {
    use std::io::Write;
    use zip::{ZipWriter, write::SimpleFileOptions};

    let bad = || refused("proposal_not_supported");
    if text.trim().is_empty()
        || text.len() > 8192
        || text.chars().any(|c| (c.is_control() && !matches!(c, '\n' | '\r' | '\t')) || matches!(c, '\u{fffe}' | '\u{ffff}'))
    {
        return Err(refused("invalid_proposal"));
    }
    check_docx(docx)?;
    let mut source = ZipArchive::new(Cursor::new(docx)).map_err(|_| bad())?;
    let mut xml = Vec::new();
    {
        let file = source.by_name("word/document.xml").map_err(|_| bad())?;
        file.take(MAX_XML_PART_BYTES as u64 + 1).read_to_end(&mut xml).map_err(|_| bad())?;
    }
    if xml.len() > MAX_XML_PART_BYTES || std::str::from_utf8(&xml).is_err() {
        return Err(bad());
    }
    let mut reader = NsReader::from_reader(xml.as_slice());
    let mut depth = 0usize;
    let mut body = false;
    let mut seen_body = false;
    let mut section = false;
    let mut insertion = None;
    loop {
        let at = usize::try_from(reader.buffer_position()).map_err(|_| bad())?;
        let event = reader.read_event().map_err(|_| bad())?;
        match &event {
            Event::Start(e) | Event::Empty(e) => {
                let (namespace, local) = reader.resolver().resolve_element(e.name());
                let is_word = matches!(namespace, ResolveResult::Bound(ns) if ns.into_inner() == WML);
                if depth == 1 && is_word && local.into_inner() == "body" {
                    if seen_body || !matches!(event, Event::Start(_)) || e.name().as_ref() != "w:body" {
                        return Err(bad());
                    }
                    seen_body = true;
                    body = true;
                } else if body && depth == 2 {
                    if section {
                        return Err(bad());
                    }
                    if is_word && local.into_inner() == "sectPr" {
                        section = true;
                        insertion = Some(at);
                    }
                }
                if matches!(event, Event::Start(_)) {
                    depth += 1;
                }
            }
            Event::End(e) => {
                if body && depth == 2 && e.name().as_ref() == "w:body" {
                    if insertion.is_none() {
                        insertion = Some(at);
                    }
                    body = false;
                }
                depth = depth.checked_sub(1).ok_or_else(bad)?;
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let insertion = insertion.filter(|_| seen_body && !body && depth == 0).ok_or_else(bad)?;
    let text = text.replace("\r\n", "\n");
    if text.contains('\r') {
        return Err(refused("invalid_proposal"));
    }
    let mut updated = xml[..insertion].to_vec();
    for line in text.split('\n') {
        write!(updated, "<w:p><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>", quick_xml::escape::escape(line)).map_err(|_| bad())?;
    }
    updated.extend_from_slice(&xml[insertion..]);
    if updated.len() > MAX_XML_PART_BYTES {
        return Err(bad());
    }
    let mut output = ZipWriter::new(Cursor::new(Vec::new()));
    output.set_raw_comment(source.comment().to_vec().into_boxed_slice()).map_err(|_| bad())?;
    for index in 0..source.len() {
        let mut file = source.by_index(index).map_err(|_| bad())?;
        let name = file.name().map_err(|_| bad())?.into_owned();
        if name.to_ascii_lowercase().starts_with("_xmlsignatures/") {
            return Err(bad());
        }
        if name == "word/settings.xml" {
            let mut settings = Vec::new();
            file.by_ref().take(MAX_XML_PART_BYTES as u64 + 1).read_to_end(&mut settings).map_err(|_| bad())?;
            let mut settings_reader = NsReader::from_reader(settings.as_slice());
            loop {
                match settings_reader.read_event().map_err(|_| bad())? {
                    Event::Start(e) | Event::Empty(e) => {
                        let (ns, local) = settings_reader.resolver().resolve_element(e.name());
                        if matches!(ns, ResolveResult::Bound(ns) if ns.into_inner() == WML)
                            && matches!(local.into_inner(), "documentProtection" | "writeProtection" | "trackRevisions")
                        {
                            return Err(bad());
                        }
                    }
                    Event::Eof => break,
                    _ => {}
                }
            }
            drop(file);
            file = source.by_index(index).map_err(|_| bad())?;
        }
        if name == "word/document.xml" {
            let options =
                SimpleFileOptions::default().compression_method(file.compression()).last_modified_time(file.last_modified().unwrap_or_default());
            output.start_file(name, options).map_err(|_| bad())?;
            output.write_all(&updated).map_err(|_| bad())?;
        } else {
            output.raw_copy_file(file).map_err(|_| bad())?;
        }
    }
    let result = output.finish().map_err(|_| bad())?.into_inner();
    check_docx(&result)?;
    Ok(result)
}
