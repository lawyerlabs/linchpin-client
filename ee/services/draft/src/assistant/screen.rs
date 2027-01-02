//! The check of a template file and of a correction before it leaves the firm.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};
use quick_xml::name::ResolveResult;
use quick_xml::reader::NsReader;
use regex::Regex;
use serde::Serialize;

use crate::Error;
use crate::docx::{MAIN_TYPE, Package};

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Hit {
    pub kind: &'static str,
    /// Where in the file it is, in words for the person.
    pub place: &'static str,
    pub sentence: String,
}

const WORD: [&str; 2] = ["http://schemas.openxmlformats.org/wordprocessingml/2006/main", "http://purl.oclc.org/ooxml/wordprocessingml/main"];
const MAX_REPORT_BYTES: usize = 2 * 1024 * 1024;

#[derive(Default)]
struct Control {
    content: bool,
    field: bool,
    inline: bool,
    label: bool,
    prompt: bool,
    fixed: bool,
}

#[derive(Default)]
struct Paragraph {
    text: String,
    /// The field codes, apart from the text: "Dear { MERGEFIELD Name }" holds no name.
    codes: String,
}

/// What an open element means for the text in it.
#[derive(Clone, Copy, PartialEq)]
enum Open {
    Paragraph,
    Text,
    Code,
    Control,
    ControlSettings,
    Other,
}

const RULES: [(&str, &str); 5] = [
    ("money", r"(?i)(?:[$€£]\s*\d|\b(?:CAD|USD|EUR|GBP)\s*\d|\d[\d,.]*\s*(?:dollars?|CAD|USD|EUR|GBP)\b)"),
    ("email", r"(?i)[a-z0-9.!#$%&'*+/=?^_`{|}~-]+@[a-z0-9](?:[a-z0-9.-]*[a-z0-9])?\.[a-z]{2,}"),
    ("telephone", r"(?:\+?1[ .-]?)?(?:\([0-9]{3}\)|\b[0-9]{3})[ .-]?[0-9]{3}[ .-]?[0-9]{4}\b"),
    ("postal_code", r"(?i)\b[A-Z][0-9][A-Z][ -]?[0-9][A-Z][0-9]\b"),
    ("likely_name", r"\b(?:Mr|Mrs|Ms|Miss|Dr)\.?\s+\p{Lu}[\p{L}'’-]+|\bDear\s+\p{Lu}[\p{L}'’-]+"),
];

/// Check a correction that a person typed.
pub(crate) fn check_text(text: &str) -> Result<Vec<Hit>, Error> {
    let mut screen = Screen::new()?;
    screen.text("correction", text)?;
    Ok(screen.hits)
}

/// Check every part of a Word file, and give the copy to send. The copy has no document
/// properties, preview picture, people, labels or custom XML data. A hit means: do not send it.
pub(crate) fn prepare(docx: &[u8]) -> Result<(Vec<Hit>, Vec<u8>), Error> {
    let mut package = Package::open(docx)?;
    package.remove_file_details();
    let mut screen = Screen::new()?;
    for link in &package.links {
        screen.text("link", &link.replace("%20", " ").replace("%40", "@"))?;
    }
    for (ty, bytes) in package.parts.values() {
        let place = place(ty);
        if ty.starts_with("image/") {
            screen.hit("picture", "file", "")?;
        } else {
            screen.part(place, bytes, ty == MAIN_TYPE)?;
        }
    }
    if !screen.placeholder {
        screen.hit("no_placeholder", "body", "")?;
    }
    Ok((screen.hits, package.write()?))
}

fn place(ty: &str) -> &'static str {
    match ty.strip_prefix("application/vnd.openxmlformats-officedocument.wordprocessingml.").unwrap_or("") {
        "document.main+xml" => "body",
        "header+xml" => "header",
        "footer+xml" => "footer",
        "footnotes+xml" => "footnote",
        "endnotes+xml" => "endnote",
        "document.glossary+xml" => "saved text block",
        _ => "document settings",
    }
}

struct Screen {
    patterns: &'static [Regex],
    marker: &'static Regex,
    hits: Vec<Hit>,
    /// A text box is in the file twice, once for older programs. Report it once.
    seen: BTreeSet<(&'static str, &'static str, String)>,
    reported: usize,
    placeholder: bool,
}

impl Screen {
    fn new() -> Result<Self, Error> {
        static PATTERNS: OnceLock<Option<(Vec<Regex>, Regex)>> = OnceLock::new();
        let (patterns, marker) = PATTERNS
            .get_or_init(|| {
                let rules = RULES.iter().map(|(_, rule)| Regex::new(rule)).collect::<Result<Vec<_>, _>>().ok()?;
                let marker = Regex::new(r"\[[^\[\]\r\n]*\p{L}[^\[\]\r\n]*\]|\$\{[a-zA-Z][a-zA-Z0-9_]*\}").ok()?;
                Some((rules, marker))
            })
            .as_ref()
            .ok_or(Error::Unavailable)?;
        Ok(Self { patterns, marker, hits: Vec::new(), seen: BTreeSet::new(), reported: 0, placeholder: false })
    }

    fn hit(&mut self, kind: &'static str, place: &'static str, sentence: &str) -> Result<(), Error> {
        if self.seen.insert((kind, place, sentence.to_owned())) {
            self.reported += sentence.len() + 32;
            if self.reported > MAX_REPORT_BYTES {
                return Err(Error::refused("screening_too_large"));
            }
            self.hits.push(Hit { kind, place, sentence: sentence.to_owned() });
        }
        Ok(())
    }

    fn text(&mut self, place: &'static str, text: &str) -> Result<(), Error> {
        for ((kind, _), rule) in RULES.iter().zip(self.patterns) {
            for found in rule.find_iter(text) {
                let before = &text[..found.start()];
                let after = &text[found.end()..];
                let previous = before.rfind(['!', '?', '\n']).map(|i| i + 1);
                let previous_period = before.rfind(". ").map(|i| i + 2);
                let start = previous.max(previous_period).unwrap_or(0);
                let next = after.find(['!', '?', '\n']).into_iter().chain(after.find(". ")).min();
                let end = next.map_or(text.len(), |i| found.end() + i + 1);
                self.hit(kind, place, text[start..end].trim())?;
            }
        }
        Ok(())
    }

    /// Check the text, field codes, labels and descriptions of one XML part.
    fn part(&mut self, place: &'static str, xml: &[u8], main: bool) -> Result<(), Error> {
        let bad = || Error::refused("bad_xml");
        let mut reader = NsReader::from_reader(xml);
        reader.config_mut().expand_empty_elements = true;
        let mut stack = Vec::new();
        let mut controls = Vec::<Control>::new();
        let mut paragraphs = Vec::<Paragraph>::new();
        loop {
            match reader.read_event().map_err(|_| bad())? {
                Event::Start(element) => {
                    let (ns, local) = reader.resolver().resolve_element(element.name());
                    let word = matches!(ns, ResolveResult::Bound(ns) if WORD.contains(&ns.into_inner()));
                    let local = local.into_inner();
                    if word
                        && (matches!(local, "ins" | "del" | "moveFrom" | "moveTo" | "cellIns" | "cellDel" | "cellMerge") || local.ends_with("Change"))
                    {
                        self.hit("tracked_change", place, "")?;
                    }
                    if word && local == "comment" {
                        self.hit("comment", "file", "")?;
                    }
                    for (name, value) in attributes(&element)? {
                        if wording(local, &name) {
                            self.text(place, &value)?;
                        }
                    }
                    if stack.last() == Some(&Open::ControlSettings)
                        && let Some(control) = controls.last_mut()
                    {
                        control.read(word, local, &attributes(&element)?);
                    }
                    let open = match local {
                        "p" if word => {
                            paragraphs.push(Paragraph::default());
                            Open::Paragraph
                        }
                        "t" | "delText" => Open::Text,
                        "instrText" | "delInstrText" if word => Open::Code,
                        "fldChar" | "tab" | "br" | "cr" if word => {
                            if let Some(paragraph) = paragraphs.last_mut() {
                                if local == "fldChar" { &mut paragraph.codes } else { &mut paragraph.text }.push(' ');
                            }
                            Open::Other
                        }
                        "sdt" if word => {
                            controls.push(Control { inline: !paragraphs.is_empty(), ..Control::default() });
                            Open::Control
                        }
                        "sdtPr" if word && stack.last() == Some(&Open::Control) => Open::ControlSettings,
                        "sdtContent" if word && stack.last() == Some(&Open::Control) => {
                            controls.last_mut().ok_or_else(bad)?.content = true;
                            Open::Other
                        }
                        _ => Open::Other,
                    };
                    stack.push(open);
                }
                Event::Text(text) => self.characters(place, &stack, &mut paragraphs, &text.xml10_content())?,
                Event::CData(text) => self.characters(place, &stack, &mut paragraphs, text.as_ref())?,
                Event::GeneralRef(reference) => {
                    let encoded = format!("&{};", reference.as_ref());
                    self.characters(place, &stack, &mut paragraphs, &quick_xml::escape::unescape(&encoded).map_err(|_| bad())?)?;
                }
                // A person cannot see these in Word.
                Event::Comment(text) => self.text(place, text.as_ref())?,
                Event::PI(text) => self.text(place, text.as_ref())?,
                Event::End(_) => match stack.pop() {
                    Some(Open::Control) => {
                        let control = controls.pop().ok_or_else(bad)?;
                        self.placeholder |= main && control.placeholder();
                    }
                    Some(Open::Paragraph) => {
                        let paragraph = paragraphs.pop().ok_or_else(bad)?;
                        self.placeholder |= main && self.marker.is_match(&paragraph.text);
                        self.text(place, &paragraph.text)?;
                        self.text(place, &paragraph.codes)?;
                    }
                    _ => {}
                },
                Event::Eof => break,
                _ => {}
            }
        }
        Ok(())
    }

    /// Word can split one word over many runs, so the text of a paragraph is joined first.
    fn characters(&mut self, place: &'static str, stack: &[Open], paragraphs: &mut [Paragraph], text: &str) -> Result<(), Error> {
        match (stack.last(), paragraphs.last_mut()) {
            (Some(Open::Text), Some(paragraph)) => paragraph.text.push_str(text),
            (Some(Open::Code), Some(paragraph)) => paragraph.codes.push_str(text),
            _ => self.text(place, text)?,
        }
        Ok(())
    }
}

/// The attributes by local name.
fn attributes(element: &BytesStart<'_>) -> Result<Vec<(String, String)>, Error> {
    let bad = || Error::refused("bad_xml");
    element
        .attributes()
        .map(|attr| {
            let attr = attr.map_err(|_| bad())?;
            let value = attr.normalized_value(XmlVersion::Implicit1_0).map_err(|_| bad())?;
            Ok((attr.key.local_name().into_inner().to_owned(), value.into_owned()))
        })
        .collect()
}

/// An attribute that can hold words of a person. Others hold numbers, colours and ids, which
/// can look like a telephone number or a postal code.
fn wording(element: &str, attribute: &str) -> bool {
    match attribute {
        // Descriptions of drawings, screen tips, the text of a watermark, and names of things.
        "descr" | "title" | "alt" | "tooltip" | "string" | "name" | "instr" | "displayText" | "author" | "initials" => true,
        "val" => matches!(
            element,
            "alias"
                | "tag"
                | "docVar"
                | "name"
                | "aliases"
                | "lvlText"
                | "default"
                | "helpText"
                | "statusText"
                | "listEntry"
                | "query"
                | "connectString"
                | "mailSubject"
                | "addressFieldName"
        ),
        "value" => element == "listItem",
        _ => false,
    }
}

impl Control {
    fn read(&mut self, word: bool, local: &str, attributes: &[(String, String)]) {
        if word
            && matches!(local, "alias" | "tag")
            && let Some((_, value)) = attributes.iter().find(|(name, _)| name == "val")
        {
            self.label |= !value.trim().is_empty();
            self.field |= local == "tag" && value.strip_prefix("field:").is_some_and(|key| !key.is_empty());
        }
        self.prompt |= word && local == "showingPlcHdr";
        self.fixed |= matches!(
            local,
            "checkbox"
                | "picture"
                | "docPartObj"
                | "docPartList"
                | "bibliography"
                | "citation"
                | "group"
                | "repeatingSection"
                | "repeatingSectionItem"
        );
    }

    fn placeholder(&self) -> bool {
        self.content && (self.field || (self.inline && self.label && self.prompt && !self.fixed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    const EMAIL: &str = "synthetic@example.invalid";

    fn para(text: &str) -> String {
        format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
    }
    fn doc(body: &str) -> Vec<u8> {
        format!("<w:document xmlns:w=\"{W}\"><w:body>{body}</w:body></w:document>").into_bytes()
    }
    /// A package whose main part holds a placeholder, plus extra parts by name and type.
    fn package(body: &str, extra: &[(&str, &str, Vec<u8>)]) -> Vec<u8> {
        let mut types = String::from(
            "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/>",
        );
        types += &format!("<Override PartName=\"/word/document.xml\" ContentType=\"{MAIN_TYPE}\"/>");
        for (name, ty, _) in extra {
            types += &format!("<Override PartName=\"/{name}\" ContentType=\"{ty}\"/>");
        }
        types += "</Types>";
        let mut entries: Vec<(&str, Vec<u8>)> = vec![("[Content_Types].xml", types.into_bytes()), ("word/document.xml", doc(body))];
        entries.extend(extra.iter().map(|(name, _, bytes)| (*name, bytes.clone())));
        let mut out = Vec::new();
        {
            let mut z = zip::ZipWriter::new(std::io::Cursor::new(&mut out));
            for (name, bytes) in entries {
                z.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
                z.write_all(&bytes).unwrap();
            }
            z.finish().unwrap();
        }
        out
    }
    fn hits(body: &str, extra: &[(&str, &str, Vec<u8>)]) -> Vec<Hit> {
        prepare(&package(body, extra)).unwrap().0
    }
    fn found(hits: &[Hit], kind: &str, place: &str) -> bool {
        hits.iter().any(|hit| hit.kind == kind && hit.place == place)
    }
    const CLEAN: &str = "<w:p><w:r><w:t>[Field]</w:t></w:r></w:p>";

    #[test]
    fn header_with_unusual_name_is_found_by_content_type() {
        let header = format!("<w:hdr xmlns:w=\"{W}\">{}</w:hdr>", para(&format!("Write to {EMAIL}.")));
        let ty = "application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml";
        assert!(found(&hits(CLEAN, &[("word/odd-header.xml", ty, header.into_bytes())]), "email", "header"));
    }

    #[test]
    fn footer_footnote_endnote_and_glossary_are_checked() {
        let footer = format!("<w:ftr xmlns:w=\"{W}\">{}</w:ftr>", para(&format!("Write to {EMAIL}.")));
        let foot = format!("<w:footnotes xmlns:w=\"{W}\"><w:footnote w:id=\"1\">{}</w:footnote></w:footnotes>", para(&format!("Write to {EMAIL}.")));
        let end = format!("<w:endnotes xmlns:w=\"{W}\"><w:endnote w:id=\"1\">{}</w:endnote></w:endnotes>", para(&format!("Write to {EMAIL}.")));
        let gloss = format!("<w:glossaryDocument xmlns:w=\"{W}\"><w:body>{}</w:body></w:glossaryDocument>", para(&format!("Write to {EMAIL}.")));
        let base = "application/vnd.openxmlformats-officedocument.wordprocessingml.";
        assert!(found(&hits(CLEAN, &[("word/footer1.xml", &format!("{base}footer+xml"), footer.into_bytes())]), "email", "footer"));
        assert!(found(&hits(CLEAN, &[("word/footnotes.xml", &format!("{base}footnotes+xml"), foot.into_bytes())]), "email", "footnote"));
        assert!(found(&hits(CLEAN, &[("word/endnotes.xml", &format!("{base}endnotes+xml"), end.into_bytes())]), "email", "endnote"));
        assert!(found(
            &hits(CLEAN, &[("word/glossary/document.xml", &format!("{base}document.glossary+xml"), gloss.into_bytes())]),
            "email",
            "saved text block"
        ));
    }

    #[test]
    fn email_split_over_runs_is_found() {
        let body = format!("{CLEAN}<w:p><w:r><w:t>syn</w:t></w:r><w:r><w:t>thetic@exam</w:t></w:r><w:r><w:t>ple.invalid</w:t></w:r></w:p>");
        assert!(found(&hits(&body, &[]), "email", "body"));
    }

    #[test]
    fn text_in_a_text_box_is_checked() {
        let body = format!(
            "{CLEAN}<w:p><w:r><w:pict xmlns:v=\"urn:schemas-microsoft-com:vml\"><v:shape><w:txbxContent>{}</w:txbxContent></v:shape></w:pict></w:r></w:p>",
            para(&format!("Write to {EMAIL}."))
        );
        assert!(found(&hits(&body, &[]), "email", "body"));
    }

    #[test]
    fn picture_alternative_text_is_checked() {
        let body = format!(
            "{CLEAN}<w:p><w:r><w:drawing xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\"><wp:inline><wp:docPr id=\"1\" name=\"Picture 1\" descr=\"{EMAIL}\"/></wp:inline></w:drawing></w:r></w:p>"
        );
        assert!(found(&hits(&body, &[]), "email", "body"));
    }

    #[test]
    fn email_in_a_field_code_is_checked() {
        let body = format!(
            "{CLEAN}<w:p><w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText xml:space=\"preserve\"> HYPERLINK \"mailto:{EMAIL}\" </w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"separate\"/></w:r><w:r><w:t>mail</w:t></w:r><w:r><w:fldChar w:fldCharType=\"end\"/></w:r></w:p>"
        );
        assert!(found(&hits(&body, &[]), "email", "body"));
    }

    #[test]
    fn email_in_a_doc_var_is_checked() {
        let settings = format!("<w:settings xmlns:w=\"{W}\"><w:docVar w:name=\"ClientEmail\" w:val=\"{EMAIL}\"/></w:settings>");
        let ty = "application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml";
        assert!(found(&hits(CLEAN, &[("word/settings.xml", ty, settings.into_bytes())]), "email", "document settings"));
    }

    #[test]
    fn link_with_encoded_at_sign_is_checked() {
        let rels = "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"r1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink\" Target=\"mailto:synthetic%40example.invalid\" TargetMode=\"External\"/></Relationships>";
        let ty = "application/vnd.openxmlformats-package.relationships+xml";
        assert!(found(&hits(CLEAN, &[("word/_rels/document.xml.rels", ty, rels.as_bytes().to_vec())]), "email", "link"));
    }

    #[test]
    fn a_comment_is_reported_even_with_clean_text() {
        let comments = format!(
            "<w:comments xmlns:w=\"{W}\"><w:comment w:id=\"0\" w:author=\"Synthetic Author\"><w:p><w:r><w:t>Nothing here.</w:t></w:r></w:p></w:comment></w:comments>"
        );
        let ty = "application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml";
        let found_hits = hits(CLEAN, &[("word/comments.xml", ty, comments.into_bytes())]);
        assert!(found(&found_hits, "comment", "file"), "{found_hits:?}");
    }

    #[test]
    fn tracked_formatting_is_reported() {
        let body = format!(
            "{CLEAN}<w:p><w:r><w:rPr><w:rPrChange w:id=\"1\" w:author=\"Synthetic Author\" w:date=\"2027-01-01T00:00:00Z\"/></w:rPr><w:t>Clean.</w:t></w:r></w:p>"
        );
        assert!(found(&hits(&body, &[]), "tracked_change", "body"));
    }

    #[test]
    fn a_picture_part_is_reported() {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend_from_slice(b"synthetic");
        let found_hits = hits(CLEAN, &[("word/media/image1.png", "image/png", png)]);
        assert!(found(&found_hits, "picture", "file"), "{found_hits:?}");
    }

    #[test]
    fn realistic_file_is_accepted_and_copy_drops_file_details() {
        let rels_ns = "http://schemas.openxmlformats.org/package/2006/relationships";
        let root_rels = format!(
            "<Relationships xmlns=\"{rels_ns}\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/><Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/><Relationship Id=\"rId3\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties\" Target=\"docProps/app.xml\"/><Relationship Id=\"rId4\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/thumbnail\" Target=\"docProps/thumbnail.jpeg\"/></Relationships>"
        );
        let doc_rels = format!(
            "<Relationships xmlns=\"{rels_ns}\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/customXml\" Target=\"../customXml/item1.xml\"/><Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/></Relationships>"
        );
        let core = format!(
            "<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:creator>{EMAIL}</dc:creator><dc:title>Synthetic template</dc:title></cp:coreProperties>"
        );
        let app = "<Properties xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/extended-properties\"><Application>Synthetic Word</Application></Properties>";
        let custom = format!(
            "<Properties xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/custom-properties\"><property name=\"ClientEmail\" lcid=\"1033\">{EMAIL}</property></Properties>"
        );
        let item = format!("<data><email>{EMAIL}</email></data>");
        let body = format!("{CLEAN}<w:p><w:r><w:t>Dear [Client Name], this letter is clean.</w:t></w:r></w:p>");
        let extra: Vec<(&str, &str, Vec<u8>)> = vec![
            ("_rels/.rels", "application/vnd.openxmlformats-package.relationships+xml", root_rels.into_bytes()),
            ("word/_rels/document.xml.rels", "application/vnd.openxmlformats-package.relationships+xml", doc_rels.into_bytes()),
            ("docProps/core.xml", "application/vnd.openxmlformats-package.core-properties+xml", core.into_bytes()),
            ("docProps/app.xml", "application/vnd.openxmlformats-officedocument.extended-properties+xml", app.as_bytes().to_vec()),
            ("docProps/custom.xml", "application/vnd.openxmlformats-officedocument.custom-properties+xml", custom.into_bytes()),
            ("docProps/thumbnail.jpeg", "image/jpeg", vec![0xff, 0xd8, 0xff, 0x00]),
            ("customXml/item1.xml", "application/vnd.openxmlformats-officedocument.customXml+xml", item.into_bytes()),
            ("customXml/itemProps1.xml", "application/vnd.openxmlformats-officedocument.customXmlProperties+xml", b"<itemProps/>".to_vec()),
            (
                "word/styles.xml",
                "application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml",
                format!("<w:styles xmlns:w=\"{W}\"/>").into_bytes(),
            ),
        ];
        let original = package(&body, &extra);
        let (first_hits, first) = prepare(&original).unwrap();
        let (second_hits, second) = prepare(&original).unwrap();
        assert!(first_hits.is_empty() && second_hits.is_empty(), "{first_hits:?}");
        assert_eq!(first, second, "two runs give the same bytes");
        let names = |bytes: &[u8]| {
            let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes.to_vec())).unwrap();
            let mut out = Vec::new();
            for i in 0..z.len() {
                out.push(z.by_index(i).unwrap().name().unwrap().into_owned());
            }
            out
        };
        let text_of = |bytes: &[u8]| {
            let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes.to_vec())).unwrap();
            let mut xml = String::new();
            std::io::Read::read_to_string(&mut z.by_name("word/document.xml").unwrap(), &mut xml).unwrap();
            xml.split("<w:t").skip(1).filter_map(|part| part.split_once('>')?.1.split('<').next().map(str::to_owned)).collect::<Vec<_>>()
        };
        let copy_names = names(&first);
        assert!(copy_names.iter().all(|name| !name.starts_with("docProps/") && !name.starts_with("customXml/")), "{copy_names:?}");
        assert_eq!(text_of(&original), text_of(&first));
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(first.clone())).unwrap();
        for i in 0..z.len() {
            let mut entry = z.by_index(i).unwrap();
            if entry.name().unwrap().ends_with(".rels") {
                let mut xml = String::new();
                std::io::Read::read_to_string(&mut entry, &mut xml).unwrap();
                assert!(!xml.contains("docProps") && !xml.contains("customXml"), "{xml}");
            }
        }
    }

    #[test]
    fn merge_field_after_dear_is_not_a_name() {
        let body = format!(
            "{CLEAN}<w:p><w:r><w:t>Dear </w:t></w:r><w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText xml:space=\"preserve\"> MERGEFIELD ClientName </w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"separate\"/></w:r><w:r><w:fldChar w:fldCharType=\"end\"/></w:r></w:p>"
        );
        let found_hits = hits(&body, &[]);
        assert!(!found_hits.iter().any(|hit| hit.kind == "likely_name"), "{found_hits:?}");
        assert!(found_hits.is_empty(), "{found_hits:?}");
    }
}
