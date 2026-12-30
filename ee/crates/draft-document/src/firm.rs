//! Fills a `firm-template/v1` package. `linchpin/contracts/draft/firm-template-v1.md` has the rules.
//!
//! The Word file of a firm must keep its layout, so this module does not read it into a document
//! model and write it again. It changes bytes: the content of each field control in the body,
//! headers and footers. All other bytes of those parts, and all other parts, stay as they are.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read as _, Write as _};
use std::ops::Range;

use linchpin_draft_contract::firm::{Manifest, TrustedKey};
use linchpin_draft_contract::{FieldType, Problem, Refused, Values, field_tag};
use quick_xml::XmlVersion;
use quick_xml::escape::escape;
use quick_xml::events::{BytesStart, Event};
use quick_xml::name::ResolveResult;
use quick_xml::reader::NsReader;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const MAX_ENTRIES: usize = 256;
const MAX_ENTRY_BYTES: usize = 16 * 1024 * 1024;
const MAX_EXPANDED_BYTES: usize = 64 * 1024 * 1024;
const CONTENT_TYPES: &str = "[Content_Types].xml";
const WML: [&str; 2] = ["http://schemas.openxmlformats.org/wordprocessingml/2006/main", "http://purl.oclc.org/ooxml/wordprocessingml/main"];
const BOM: char = '\u{feff}';

/// A package that passed each check.
#[derive(Debug)]
pub struct Package {
    manifest: Manifest,
    docx: Vec<u8>,
    /// The parts with field controls.
    stories: Vec<Story>,
}

#[derive(Debug)]
struct Story {
    name: String,
    xml: String,
    controls: Vec<Control>,
}

/// One field control, with what filling needs.
#[derive(Debug, Default)]
struct Control {
    tag: String,
    locked: bool,
    /// Word takes the value from another part, or removes the control at the first edit.
    bound: bool,
    /// Accepts one line only.
    single_line: bool,
    /// Text before the control in its paragraph ends with `$`.
    after_dollar: bool,
    /// The bytes between the tags of `w:sdtContent`.
    content: Range<usize>,
    /// `w:showingPlcHdr`, which must go: Word would treat the value as a placeholder.
    placeholder_flag: Option<Range<usize>>,
    /// The namespace prefix of the file, with its colon.
    prefix: String,
    /// The formatting of the first run.
    run_props: String,
    mixed_formatting: bool,
    keep_content: bool,
    bookmark_starts: String,
    bookmark_ends: String,
}

/// A filled Word file.
#[derive(Clone, Debug)]
pub struct FilledDocument {
    pub docx: Vec<u8>,
    /// Required fields without a value. Their places show a blank line.
    pub missing: Vec<String>,
    /// Fields that have no place in the file any more, because staff removed it.
    pub absent: Vec<String>,
    /// Fields with text that staff changed by hand, and that this fill replaced. Only
    /// [`Package::refill`] finds them.
    pub edited: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FillError {
    Values(Vec<Problem>),
    Document(Refused),
}

fn refused(code: &'static str, at: impl Into<String>) -> Refused {
    Refused { code, at: at.into() }
}

impl Package {
    /// Check the signature, manifest, digest and each field control of the Word file.
    ///
    /// This does not look for macros, external content or other active parts. The Draft service
    /// applies its upload check for those before it stores a file.
    pub fn open(manifest: &[u8], signature: &[u8], docx: &[u8], keys: &[TrustedKey]) -> Result<Package, Refused> {
        let manifest = Manifest::read(manifest, signature, docx, keys)?;
        let kinds: BTreeMap<String, FieldType> = manifest.fields().map(|f| (field_tag(&f.key), f.kind)).collect();
        let parts = read_parts(docx)?;
        let story_names = story_names(&parts)?;

        let mut stories = Vec::new();
        let mut placed = BTreeSet::new();
        let mut marked = BTreeSet::new();
        let mut referenced = BTreeSet::new();
        for (name, bytes) in &parts {
            if !(name.starts_with("word/") && name.ends_with(".xml")) {
                continue;
            }
            let xml = std::str::from_utf8(bytes).map_err(|_| refused("not_utf8", name))?;
            let scan = scan(xml.strip_prefix(BOM).unwrap_or(xml), name)?;
            if !story_names.contains(name) {
                if !scan.controls.is_empty() {
                    return Err(refused("field_place", name));
                }
                continue;
            }
            if scan.tracked {
                return Err(refused("tracked_changes", name));
            }
            for control in &scan.controls {
                let kind = kinds.get(&control.tag).ok_or_else(|| refused("unknown_tag", name))?;
                let code = if !control.locked {
                    Some("field_unlocked")
                } else if control.after_dollar && *kind == FieldType::Money {
                    Some("double_currency")
                } else if control.single_line && *kind == FieldType::Lines {
                    Some("single_line_control")
                } else {
                    None
                };
                if let Some(code) = code {
                    return Err(refused(code, format!("{name} {}", control.tag)));
                }
                placed.insert(control.tag.clone());
            }
            marked.extend(scan.marked_bookmarks);
            referenced.extend(scan.references);
            if !scan.controls.is_empty() {
                stories.push(Story { name: name.clone(), xml: xml.to_owned(), controls: scan.controls });
            }
        }
        if let Some(tag) = kinds.keys().find(|tag| !placed.contains(*tag)) {
            return Err(refused("field_not_placed", tag));
        }
        // A cross-reference to the text of a field keeps the old text. The converter puts a second
        // control there.
        if !marked.is_disjoint(&referenced) {
            return Err(refused("repeated_field", "template.docx"));
        }
        Ok(Package { manifest, docx: docx.to_vec(), stories })
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// A copy of the Word file with these values in each place of their fields.
    pub fn fill(&self, values: &Values) -> Result<FilledDocument, FillError> {
        self.fill_stories(&self.docx, &self.stories, values)
    }

    /// The same, in a document that was made from this template and that staff edited. Their
    /// text stays. A field whose places they removed is in [`FilledDocument::absent`].
    /// `saved` has the values that the last fill used, to find text that staff changed in a field.
    pub fn refill(&self, docx: &[u8], saved: &Values, values: &Values) -> Result<FilledDocument, FillError> {
        let parts = read_parts(docx).map_err(FillError::Document)?;
        let story_names = story_names(&parts).map_err(FillError::Document)?;
        let mut stories = Vec::new();
        for name in story_names {
            let Some(bytes) = parts.get(&name) else { continue };
            let story = || -> Result<Story, Refused> {
                let xml = std::str::from_utf8(bytes).map_err(|_| refused("not_utf8", &name))?;
                let scan = scan(xml.strip_prefix(BOM).unwrap_or(xml), &name)?;
                if scan.tracked {
                    return Err(refused("tracked_changes", &name));
                }
                Ok(Story { name: name.clone(), xml: xml.to_owned(), controls: scan.controls })
            };
            stories.push(story().map_err(FillError::Document)?);
        }
        let before = self.manifest.text(saved).map_err(FillError::Values)?.text;
        let after = self.manifest.text(values).map_err(FillError::Values)?.text;
        let keys: BTreeMap<_, _> = self.manifest.fields().map(|field| (field_tag(&field.key), &field.key)).collect();
        let mut edited = BTreeSet::new();
        for story in &mut stories {
            let xml = story.xml.strip_prefix(BOM).unwrap_or(&story.xml);
            for control in &mut story.controls {
                let Some(&key) = keys.get(&control.tag) else { continue };
                let now = xml.get(control.content.clone()).and_then(content_text);
                control.keep_content = control.placeholder_flag.is_none() && now.as_ref().is_some_and(|now| after.get(key) == Some(now));
                if !control.keep_content && (control.mixed_formatting || now.as_ref().is_none_or(|now| before.get(key) != Some(now))) {
                    edited.insert(key.clone());
                }
            }
        }
        let filled = self.fill_stories(docx, &stories, values)?;
        Ok(FilledDocument { edited: edited.into_iter().collect(), ..filled })
    }

    fn fill_stories(&self, docx: &[u8], stories: &[Story], values: &Values) -> Result<FilledDocument, FillError> {
        let filled = self.manifest.text(values).map_err(FillError::Values)?;
        let text: BTreeMap<String, &str> = filled.text.iter().map(|(key, text)| (field_tag(key), text.as_str())).collect();
        let placed: BTreeSet<&str> = stories.iter().flat_map(|s| &s.controls).map(|c| c.tag.as_str()).collect();
        let absent = self.manifest.fields().filter(|f| !placed.contains(field_tag(&f.key).as_str())).map(|f| f.key.clone()).collect();
        let changed: BTreeMap<&str, String> = stories.iter().filter(|s| !s.controls.is_empty()).map(|s| (s.name.as_str(), s.fill(&text))).collect();
        let docx = rewrite(docx, &changed).map_err(FillError::Document)?;
        Ok(FilledDocument { docx, missing: filled.missing, absent, edited: Vec::new() })
    }
}

/// The text of one part of a template, for a person who reads it before publishing.
#[derive(Clone, Debug)]
pub struct Section {
    /// `header`, `body`, `footer`, `footnotes` or `endnotes`.
    pub part: &'static str,
    pub paragraphs: Vec<Vec<Piece>>,
}

#[derive(Clone, Debug)]
pub struct Piece {
    pub text: String,
    /// The key of the field that this text is in.
    pub field: Option<String>,
}

impl Package {
    /// All the text of the Word file, with each field marked. Numbering and pictures are not text,
    /// so they are not in it.
    pub fn outline(&self) -> Result<Vec<Section>, Refused> {
        let parts = read_parts(&self.docx)?;
        let stories = story_names(&parts)?;
        let kind = |name: &str| match name {
            "word/footnotes.xml" => Some("footnotes"),
            "word/endnotes.xml" => Some("endnotes"),
            name if !stories.contains(name) => None,
            name if name.starts_with("word/header") => Some("header"),
            name if name.starts_with("word/footer") => Some("footer"),
            _ => Some("body"),
        };
        let mut out = Vec::new();
        for (name, bytes) in &parts {
            let Some(part) = kind(name) else { continue };
            let xml = std::str::from_utf8(bytes).map_err(|_| refused("not_utf8", name))?;
            let paragraphs = paragraphs(xml.strip_prefix(BOM).unwrap_or(xml), name)?;
            if !paragraphs.is_empty() {
                out.push(Section { part, paragraphs });
            }
        }
        let order = ["header", "body", "footnotes", "endnotes", "footer"];
        out.sort_by_key(|s| order.iter().position(|p| *p == s.part));
        Ok(out)
    }
}

/// The paragraphs with text, in the order that they end.
fn paragraphs(xml: &str, part: &str) -> Result<Vec<Vec<Piece>>, Refused> {
    let bad = || refused("bad_xml", part);
    let mut reader = NsReader::from_str(xml);
    reader.config_mut().expand_empty_elements = true;
    let (mut out, mut open) = (Vec::new(), Vec::<Vec<Piece>>::new());
    // The open elements: the local name in WordprocessingML, and the field that a control starts.
    let mut elements: Vec<(String, Option<String>)> = Vec::new();
    let mut fallback = 0;
    loop {
        let event = reader.read_event().map_err(|_| bad())?;
        let mut text = None;
        match event {
            Event::Start(e) => {
                let (ns, local) = reader.resolver().resolve_element(e.name());
                let word = matches!(ns, ResolveResult::Bound(ns) if WML.contains(&ns.into_inner()));
                // A text box has its text twice: the second copy is for old programs.
                if local.into_inner() == "Fallback" {
                    fallback += 1;
                }
                let name = if word { local.into_inner().to_owned() } else { String::new() };
                match name.as_str() {
                    "p" => open.push(Vec::new()),
                    "tab" if elements.last().is_some_and(|(parent, _)| parent == "r") => text = Some("\t".to_owned()),
                    "br" | "cr" => text = Some("\n".to_owned()),
                    "tag" => {
                        let field = attribute(&reader, &e, "val").and_then(|v| v.strip_prefix("field:").map(str::to_owned));
                        // `w:sdt`, then `w:sdtPr`, then this.
                        if let Some((_, marks)) = elements.iter_mut().rev().find(|(name, _)| name == "sdt") {
                            *marks = field;
                        }
                    }
                    _ => {}
                }
                elements.push((name, None));
            }
            Event::End(e) => {
                if e.local_name().into_inner() == "Fallback" {
                    fallback -= 1;
                }
                if elements.pop().ok_or_else(bad)?.0 == "p" {
                    out.extend(open.pop().filter(|p| !p.is_empty()));
                }
            }
            Event::Text(e) if elements.last().is_some_and(|(name, _)| name == "t") => text = Some(e.as_ref().to_owned()),
            Event::GeneralRef(e) if elements.last().is_some_and(|(name, _)| name == "t") => {
                text = Some(reference(e.as_ref()).ok_or_else(bad)?);
            }
            Event::Eof => return Ok(out),
            _ => {}
        }
        let Some((text, paragraph)) = text.filter(|_| fallback == 0).zip(open.last_mut()) else { continue };
        let field = elements.iter().rev().find_map(|(_, field)| field.clone());
        match paragraph.last_mut() {
            Some(last) if last.field == field => last.text += &text,
            _ => paragraph.push(Piece { text, field }),
        }
    }
}

/// The character that an XML reference stands for, such as `amp` or `#x27`.
fn reference(name: &str) -> Option<String> {
    let character = match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        other => {
            let number = other.strip_prefix('#')?;
            let code = number.strip_prefix('x').map_or_else(|| number.parse().ok(), |hex| u32::from_str_radix(hex, 16).ok())?;
            char::from_u32(code)?
        }
    };
    Some(character.to_string())
}

/// The text that the runs of a control show. `None` if it cannot be read.
fn content_text(content: &str) -> Option<String> {
    let mut reader = quick_xml::Reader::from_str(content);
    reader.config_mut().expand_empty_elements = true;
    let (mut out, mut open) = (String::new(), Vec::<String>::new());
    loop {
        match reader.read_event().ok()? {
            Event::Start(e) => {
                let name = e.local_name().into_inner().to_owned();
                match name.as_str() {
                    "tab" if open.last().is_some_and(|parent| parent == "r") => out.push('\t'),
                    "br" | "cr" => out.push('\n'),
                    "softHyphen" => out.push('\u{ad}'),
                    "noBreakHyphen" => out.push('\u{2011}'),
                    _ => {}
                }
                open.push(name);
            }
            Event::End(_) => {
                open.pop();
            }
            Event::Text(e) if open.last().is_some_and(|name| name == "t") => out.push_str(e.as_ref()),
            Event::GeneralRef(e) if open.last().is_some_and(|name| name == "t") => out.push_str(&reference(e.as_ref())?),
            Event::Eof => return Some(out),
            _ => {}
        }
    }
}

impl Story {
    fn fill(&self, text: &BTreeMap<String, &str>) -> String {
        let (bom, xml) = match self.xml.strip_prefix(BOM) {
            Some(xml) => ("\u{feff}", xml),
            None => ("", self.xml.as_str()),
        };
        let mut edits: Vec<(Range<usize>, String)> = Vec::new();
        for c in &self.controls {
            if c.keep_content {
                continue;
            }
            // `open` accepted each tag, and the manifest gives each field a text.
            let Some(value) = text.get(&c.tag) else { continue };
            if let Some(flag) = &c.placeholder_flag {
                edits.push((flag.clone(), String::new()));
            }
            let p = &c.prefix;
            let lines: Vec<String> = value.split('\n').map(|line| format!(r#"<{p}t xml:space="preserve">{}</{p}t>"#, escape(line))).collect();
            let run = format!("<{p}r>{}{}</{p}r>", c.run_props, lines.join(&format!("<{p}br/>")));
            edits.push((c.content.clone(), format!("{}{run}{}", c.bookmark_starts, c.bookmark_ends)));
        }
        edits.sort_by_key(|(range, _)| range.start);
        let mut out = String::from(bom);
        let mut at = 0;
        for (range, new) in edits {
            out.push_str(&xml[at..range.start]);
            out.push_str(&new);
            at = range.end;
        }
        out.push_str(&xml[at..]);
        out
    }
}

fn read_parts(docx: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, Refused> {
    let bad = |code| refused(code, "template.docx");
    let mut archive = ZipArchive::new(Cursor::new(docx)).map_err(|_| bad("not_zip"))?;
    if archive.len() > MAX_ENTRIES || archive.has_duplicate_names() {
        return Err(bad("entries"));
    }
    let mut parts = BTreeMap::new();
    let mut expanded = 0;
    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(|_| bad("not_zip"))?;
        let name = entry.name().map_err(|_| bad("not_zip"))?.into_owned();
        let cap = MAX_ENTRY_BYTES.min(MAX_EXPANDED_BYTES - expanded);
        let mut bytes = Vec::new();
        entry.take(cap as u64 + 1).read_to_end(&mut bytes).map_err(|_| bad("not_zip"))?;
        if bytes.len() > cap {
            return Err(bad("too_large"));
        }
        expanded += bytes.len();
        parts.insert(name, bytes);
    }
    Ok(parts)
}

/// The main part, headers and footers, from the content types of the file.
fn story_names(parts: &BTreeMap<String, Vec<u8>>) -> Result<BTreeSet<String>, Refused> {
    let bad = || refused("content_types", CONTENT_TYPES);
    let types = parts.get(CONTENT_TYPES).and_then(|b| std::str::from_utf8(b).ok()).ok_or_else(bad)?;
    let mut reader = NsReader::from_str(types);
    let mut names = BTreeSet::new();
    let mut main = false;
    loop {
        match reader.read_event().map_err(|_| bad())? {
            Event::Start(e) | Event::Empty(e) if e.local_name().into_inner() == "Override" => {
                let (Some(part), Some(kind)) = (plain_attribute(&e, "PartName"), plain_attribute(&e, "ContentType")) else {
                    return Err(bad());
                };
                let is_main = kind.ends_with("wordprocessingml.document.main+xml");
                main |= is_main;
                if is_main || kind.ends_with("wordprocessingml.header+xml") || kind.ends_with("wordprocessingml.footer+xml") {
                    names.insert(part.trim_start_matches('/').to_owned());
                }
            }
            Event::Eof => return if main { Ok(names) } else { Err(bad()) },
            _ => {}
        }
    }
}

fn plain_attribute(e: &BytesStart<'_>, name: &str) -> Option<String> {
    let attribute = e.attributes().filter_map(Result::ok).find(|a| a.key.into_inner() == name)?;
    attribute.normalized_value(XmlVersion::Implicit1_0).ok().map(|v| v.into_owned())
}

/// An attribute in the WordprocessingML namespace.
fn attribute(reader: &NsReader<&[u8]>, e: &BytesStart<'_>, name: &str) -> Option<String> {
    let attribute = e.attributes().filter_map(Result::ok).find(|a| {
        let (ns, local) = reader.resolver().resolve_attribute(a.key);
        matches!(ns, ResolveResult::Bound(ns) if WML.contains(&ns.into_inner())) && local.into_inner() == name
    })?;
    attribute.normalized_value(XmlVersion::Implicit1_0).ok().map(|v| v.into_owned())
}

#[derive(Default)]
struct Scan {
    controls: Vec<Control>,
    tracked: bool,
    /// Bookmarks that hold a field control, or are inside one.
    marked_bookmarks: BTreeSet<String>,
    /// Bookmarks that a field code reads.
    references: BTreeSet<String>,
}

/// An open element.
struct Open {
    /// The local name in WordprocessingML, or empty.
    name: String,
    start: usize,
}

/// The field control that the scan is inside.
struct Inside {
    control: Control,
    /// The number of open elements, `w:sdtContent` included.
    depth: usize,
    runs: usize,
    placeholder_style: Option<Range<usize>>,
    next_run_props: Option<Range<usize>>,
}

fn scan(xml: &str, part: &str) -> Result<Scan, Refused> {
    let bad = |code| refused(code, part);
    let mut reader = NsReader::from_str(xml);
    reader.config_mut().expand_empty_elements = true;
    let mut scanner = Scanner { xml, ..Default::default() };
    loop {
        let before = reader.buffer_position() as usize;
        let event = reader.read_event().map_err(|_| bad("bad_xml"))?;
        let after = reader.buffer_position() as usize;
        match event {
            Event::Start(e) => scanner.start(&reader, &e, before..after).map_err(bad)?,
            Event::End(_) => scanner.end(before..after).map_err(bad)?,
            Event::Text(e) => scanner.text(e.as_ref()),
            // Preserve the dollar check; other references retain their existing placeholder.
            Event::GeneralRef(e) => scanner.text(if e.resolve_char_ref().ok().flatten() == Some('$') { "$" } else { "x" }),
            Event::DocType(_) => return Err(bad("dtd")),
            Event::Eof => return if scanner.open.is_empty() { Ok(scanner.out) } else { Err(bad("bad_xml")) },
            _ => {}
        }
    }
}

/// The state of one pass over a part.
#[derive(Default)]
struct Scanner<'a> {
    xml: &'a str,
    out: Scan,
    open: Vec<Open>,
    /// The properties of each open control, the innermost last.
    controls: Vec<Control>,
    inside: Option<Inside>,
    /// The text of each open paragraph.
    paragraphs: Vec<String>,
    /// Each open field code, with "was read".
    codes: Vec<(String, bool)>,
    /// The open bookmarks by id.
    bookmarks: BTreeMap<String, String>,
}

impl Scanner<'_> {
    fn start(&mut self, reader: &NsReader<&[u8]>, e: &BytesStart<'_>, at: Range<usize>) -> Result<(), &'static str> {
        let (ns, local) = reader.resolver().resolve_element(e.name());
        let word = matches!(ns, ResolveResult::Bound(ns) if WML.contains(&ns.into_inner()));
        let name = if word { local.into_inner().to_owned() } else { String::new() };
        if matches!(name.as_str(), "ins" | "del" | "moveFrom" | "moveTo") || name.ends_with("Change") {
            self.out.tracked = true;
        }
        self.check_content(reader, e, &name)?;
        let parent = self.open.last().map_or("", |o| o.name.as_str());
        match name.as_str() {
            "p" => self.paragraphs.push(String::new()),
            "sdt" => self.controls.push(Control::default()),
            "sdtContent" if self.inside.is_none() => self.enter(e, at.end)?,
            "r" => {
                if let Some(field) = self.inside.as_mut().filter(|f| f.depth == self.open.len()) {
                    field.runs += 1;
                }
            }
            "bookmarkStart" => self.bookmark(reader, e),
            "bookmarkEnd" => {
                if let Some(id) = attribute(reader, e, "id") {
                    self.bookmarks.remove(&id);
                }
            }
            "fldSimple" => read_code(&attribute(reader, e, "instr").unwrap_or_default(), &mut self.out.references),
            "fldChar" => self.field_char(attribute(reader, e, "fldCharType").as_deref()),
            property if parent == "sdtPr" => {
                if let Some(control) = self.controls.last_mut() {
                    control.property(property, reader, e);
                }
            }
            _ => {}
        }
        self.open.push(Open { name, start: at.start });
        Ok(())
    }

    /// Inside a field, only runs of text and their bookmarks can be replaced without loss.
    fn check_content(&self, reader: &NsReader<&[u8]>, e: &BytesStart<'_>, name: &str) -> Result<(), &'static str> {
        let Some(field) = &self.inside else { return Ok(()) };
        let parent = self.open.last().map_or("", |o| o.name.as_str());
        let allowed = match self.open.len() - field.depth {
            0 => matches!(name, "r" | "bookmarkStart" | "bookmarkEnd" | "proofErr"),
            1 if parent == "r" => match name {
                "br" => attribute(reader, e, "type").is_none_or(|t| t == "textWrapping"),
                n => matches!(n, "rPr" | "t" | "tab" | "cr" | "noBreakHyphen" | "softHyphen" | "lastRenderedPageBreak"),
            },
            // Formatting, also with elements of other namespaces.
            _ => self.open[field.depth..].iter().any(|o| o.name == "rPr"),
        };
        if allowed { Ok(()) } else { Err("field_content") }
    }

    /// The start of `w:sdtContent`, which ends at `end`.
    fn enter(&mut self, e: &BytesStart<'_>, end: usize) -> Result<(), &'static str> {
        let Some(mut control) = self.controls.last_mut().filter(|c| c.tag.starts_with("field:")).map(std::mem::take) else {
            return Ok(());
        };
        if control.bound {
            return Err("field_binding");
        }
        if self.xml[..end].ends_with("/>") {
            return Err("field_content");
        }
        control.content = end..end;
        control.after_dollar = self.paragraphs.last().is_some_and(|t| t.trim_end().ends_with('$'));
        control.prefix = e.name().into_inner().strip_suffix("sdtContent").unwrap_or_default().to_owned();
        // An open bookmark is marked once, so many controls and bookmarks stay fast.
        self.out.marked_bookmarks.extend(std::mem::take(&mut self.bookmarks).into_values());
        self.inside = Some(Inside { control, depth: self.open.len() + 1, runs: 0, placeholder_style: None, next_run_props: None });
        Ok(())
    }

    fn bookmark(&mut self, reader: &NsReader<&[u8]>, e: &BytesStart<'_>) {
        if let (Some(id), Some(mark)) = (attribute(reader, e, "id"), attribute(reader, e, "name")) {
            if self.inside.is_some() {
                self.out.marked_bookmarks.insert(mark.clone());
            }
            self.bookmarks.insert(id, mark);
        }
    }

    fn field_char(&mut self, kind: Option<&str>) {
        match kind {
            Some("begin") => self.codes.push((String::new(), false)),
            Some("separate" | "end") => {
                if let Some((code, read)) = self.codes.last_mut().filter(|(_, read)| !*read) {
                    read_code(code, &mut self.out.references);
                    *read = true;
                }
                if kind == Some("end") {
                    self.codes.pop();
                }
            }
            _ => {}
        }
    }

    fn end(&mut self, at: Range<usize>) -> Result<(), &'static str> {
        let element = self.open.pop().ok_or("bad_xml")?;
        let range = element.start..at.end;
        match element.name.as_str() {
            "p" => {
                self.paragraphs.pop();
            }
            "sdt" => {
                self.controls.pop();
            }
            "showingPlcHdr" => {
                if let Some(control) = self.controls.last_mut() {
                    control.placeholder_flag = Some(range.clone());
                }
            }
            _ => {}
        }
        let Some(field) = self.inside.as_mut() else { return Ok(()) };
        if self.open.len() + 1 == field.depth {
            field.control.content.end = at.start;
            self.out.controls.extend(self.inside.take().map(|f| f.control));
        } else {
            field.keep(self.xml, &element.name, self.open.len() - field.depth, range);
        }
        Ok(())
    }

    fn text(&mut self, text: &str) {
        match self.open.last().map(|o| o.name.as_str()) {
            Some("t") if self.inside.is_none() => {
                if let Some(paragraph) = self.paragraphs.last_mut() {
                    paragraph.push_str(text);
                }
            }
            Some("instrText") => {
                if let Some((code, _)) = self.codes.last_mut() {
                    code.push_str(text);
                }
            }
            _ => {}
        }
    }
}

impl Control {
    /// One element of `w:sdtPr`.
    fn property(&mut self, name: &str, reader: &NsReader<&[u8]>, e: &BytesStart<'_>) {
        let value = |name| attribute(reader, e, name);
        match name {
            "tag" => self.tag = value("val").unwrap_or_default(),
            "lock" => self.locked = matches!(value("val").as_deref(), Some("contentLocked" | "sdtContentLocked")),
            "text" => self.single_line = !matches!(value("multiLine").as_deref(), Some("1" | "true" | "on")),
            "dataBinding" | "temporary" => self.bound = true,
            _ => {}
        }
    }
}

impl Inside {
    /// Keep what the new content takes over from an element that ends inside the field.
    fn keep(&mut self, xml: &str, name: &str, level: usize, range: Range<usize>) {
        match name {
            "bookmarkStart" if level == 0 => self.control.bookmark_starts.push_str(&xml[range]),
            "bookmarkEnd" if level == 0 => self.control.bookmark_ends.push_str(&xml[range]),
            "rStyle" if self.runs == 1 && xml[range.clone()].contains("\"PlaceholderText\"") => self.placeholder_style = Some(range),
            "rPr" if level == 1 && self.runs == 1 => {
                self.control.run_props = match self.placeholder_style.take() {
                    Some(style) => format!("{}{}", &xml[range.start..style.start], &xml[style.end..range.end]),
                    None => xml[range].to_owned(),
                };
            }
            "rPr" if level == 1 => self.next_run_props = Some(range),
            "r" if level == 0 && self.runs > 1 => {
                let props = self.next_run_props.take().map_or("", |at| &xml[at]);
                self.control.mixed_formatting |= props != self.control.run_props;
            }
            _ => {}
        }
    }
}

/// The bookmark that a field code such as ` REF ClientName \h ` or ` ClientName ` reads, if the
/// code shows its text. With `\r`, `\n`, `\w` or `\p` it shows only a number or position.
fn read_code(code: &str, references: &mut BTreeSet<String>) {
    let mut words = code.split_whitespace();
    let target = match words.next() {
        Some(word) if word.eq_ignore_ascii_case("REF") => words.next(),
        word => word,
    };
    if words.any(|w| [r"\r", r"\n", r"\w", r"\p"].iter().any(|switch| w.eq_ignore_ascii_case(switch))) {
        return;
    }
    references.extend(target.map(|t| t.trim_matches('"').to_owned()));
}

/// The archive with the changed parts. The other parts keep their compressed bytes.
fn rewrite(docx: &[u8], changed: &BTreeMap<&str, String>) -> Result<Vec<u8>, Refused> {
    let bad = || refused("zip", "template.docx");
    let mut archive = ZipArchive::new(Cursor::new(docx)).map_err(|_| bad())?;
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for i in 0..archive.len() {
        let entry = archive.by_index_raw(i).map_err(|_| bad())?;
        let name = entry.name().map_err(|_| bad())?.into_owned();
        match changed.get(name.as_str()) {
            Some(xml) => {
                out.start_file(name, options).map_err(|_| bad())?;
                out.write_all(xml.as_bytes()).map_err(|_| bad())?;
            }
            None => out.raw_copy_file(entry).map_err(|_| bad())?,
        }
    }
    Ok(out.finish().map_err(|_| bad())?.into_inner())
}
