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
use crate::docx::{MAIN_TYPE, Package, percent_decoded};

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Hit {
    pub kind: &'static str,
    /// Where in the file it is, in words for the person.
    pub place: &'static str,
    pub sentence: String,
}

/// Whether a hit of this kind can be confirmed by a person, so the upload
/// continues with the cleaned copy. Every other kind stops the file, and an
/// unknown kind stops by default.
pub(crate) fn confirmable(kind: &str) -> bool {
    matches!(kind, "picture" | "money" | "email" | "telephone" | "postal_code" | "likely_name" | "comment" | "alternate_text")
}

const WORD: [&str; 2] = ["http://schemas.openxmlformats.org/wordprocessingml/2006/main", "http://purl.oclc.org/ooxml/wordprocessingml/main"];
const COMPATIBILITY: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";
const MAX_REPORT_BYTES: usize = 2 * 1024 * 1024;
/// Equal findings are in the report once, but each one takes time.
const MAX_FINDINGS: usize = 20_000;
/// The most text, in bytes, that the report shows on each side of a finding.
const CONTEXT: usize = 200;

#[derive(Default)]
struct Control {
    content: bool,
    field: bool,
    inline: bool,
    label: bool,
    prompt: bool,
    fixed: bool,
    /// The control is inside a Word field, where the converter puts no field.
    in_field: bool,
}

#[derive(Default)]
struct Paragraph {
    text: String,
    /// The text that can hold a placeholder for the converter: not inside a Word field, and with a
    /// new line for each tab and break.
    blanks: String,
    /// Where the current run starts in `blanks`, and if it has a mark of a Word field. The
    /// converter takes such a run as a part of the field.
    run: (usize, bool),
    /// The field codes, apart from the text: "Dear { MERGEFIELD Name }" holds no name.
    codes: String,
    /// The number of open choices between texts for different programs.
    choices: usize,
}

impl Paragraph {
    /// A paragraph inside the open elements. Of two texts for different programs only one is shown,
    /// but a text box is in the file two times.
    fn new(stack: &[Open]) -> Self {
        let around = stack.iter().rev().find(|open| matches!(open, Open::Choice | Open::TextBox));
        Self { choices: usize::from(around == Some(&Open::Choice)), ..Self::default() }
    }

    fn start_run(&mut self) -> Open {
        self.run = (self.blanks.len(), false);
        Open::Run
    }

    fn end_run(&mut self) {
        if self.run.1 {
            self.blanks.truncate(self.run.0);
            self.blanks.push('\n');
        }
    }

    fn open_choices(&mut self) -> Open {
        self.choices += 1;
        Open::Choices
    }
}

/// The texts for different programs at one place. Only one of them is shown.
struct Alternates {
    /// If there was a placeholder before this place.
    before: bool,
    /// Each text has a placeholder, and there is one for a program that knows none of the others.
    all: bool,
    fallback: bool,
}

/// What an open element means for the text in it.
#[derive(Clone, Copy, PartialEq)]
enum Open {
    Paragraph,
    Text,
    /// Text of a drawing or another part that is not Word text. Word does not read a field code in it.
    OtherText,
    Code,
    Run,
    TextBox,
    Field,
    Control,
    ControlSettings,
    Choices,
    BlockChoices,
    Choice,
    Other,
}

impl Open {
    fn text(word: bool) -> Self {
        if word { Self::Text } else { Self::OtherText }
    }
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

/// Check the name that a person gives to a template. It goes out with the file.
pub(crate) fn check_name(name: &str) -> Result<Vec<Hit>, Error> {
    let mut screen = Screen::new()?;
    screen.text("name of the template", name)?;
    Ok(screen.hits)
}

/// Check every part of a Word file, and give the copy to send. The copy has no document
/// properties, preview picture, people, labels or custom XML data. With a hit that stops the file
/// there is no copy.
pub(crate) fn prepare(docx: &[u8]) -> Result<(Vec<Hit>, Vec<u8>), Error> {
    let mut package = Package::read(docx)?;
    package.remove_file_details()?;
    package.check()?;
    let mut screen = Screen::new()?;
    for (name, (ty, bytes)) in &package.parts {
        screen.text("name of a part of the file", name)?;
        if package.kept_details.contains(&name.to_lowercase()) {
            screen.hit("file_detail", "file", "")?;
        }
        if ty.starts_with("image/") {
            let users = package.users.get(&name.to_lowercase());
            let used_by = |part: &str| users.is_some_and(|users| users.contains(&part.to_lowercase()));
            let places: BTreeSet<_> = package.parts.iter().filter(|(part, _)| used_by(part)).map(|(_, (ty, _))| place(ty)).collect();
            for place in if places.is_empty() { BTreeSet::from(["file"]) } else { places } {
                screen.hit("picture", place, "")?;
            }
        } else {
            screen.part(place(ty), bytes, ty == MAIN_TYPE)?;
        }
    }
    if !screen.placeholder {
        screen.hit("no_placeholder", "body", "")?;
    }
    let copy = if screen.hits.iter().all(|hit| confirmable(hit.kind)) { package.write()? } else { Vec::new() };
    Ok((screen.hits, copy))
}

fn place(ty: &str) -> &'static str {
    match ty.rsplit('.').next().unwrap_or("") {
        "main+xml" => "body",
        "header+xml" => "header",
        "footer+xml" => "footer",
        "footnotes+xml" => "footnote",
        "endnotes+xml" => "endnote",
        "glossary+xml" => "saved text block",
        "comments+xml" => "comment",
        "styles+xml" | "stylesWithEffects+xml" => "styles",
        "numbering+xml" => "list numbering",
        "fontTable+xml" => "list of fonts",
        "theme+xml" => "theme",
        "relationships+xml" => "link",
        "application/xml" => "file",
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
    found: usize,
    placeholder: bool,
    /// The code of each open Word field in this part. A code can go over more than one paragraph.
    /// There is none after the separator, where the result of the field starts.
    fields: Vec<Option<String>>,
}

impl Screen {
    fn new() -> Result<Self, Error> {
        static PATTERNS: OnceLock<Option<(Vec<Regex>, Regex)>> = OnceLock::new();
        let (patterns, marker) = PATTERNS
            .get_or_init(|| {
                let rules = RULES.iter().map(|(_, rule)| Regex::new(rule)).collect::<Result<Vec<_>, _>>().ok()?;
                let marker = Regex::new(r"\[[^\[\]\r\n\t]{1,150}\]|\$\{[a-zA-Z][a-zA-Z0-9_]{0,99}\}").ok()?;
                Some((rules, marker))
            })
            .as_ref()
            .ok_or(Error::Unavailable)?;
        Ok(Self { patterns, marker, hits: Vec::new(), seen: BTreeSet::new(), reported: 0, found: 0, placeholder: false, fields: Vec::new() })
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
        self.scan(place, text, false)
    }

    /// No number or id looks like a name or an email address, so these two are always checked.
    fn scan(&mut self, place: &'static str, text: &str, structural: bool) -> Result<(), Error> {
        for ((kind, _), rule) in RULES.iter().zip(self.patterns) {
            if structural && !matches!(*kind, "email" | "likely_name") {
                continue;
            }
            let mut shown = 0;
            for found in rule.find_iter(text) {
                self.found += 1;
                if self.found > MAX_FINDINGS {
                    return Err(Error::refused("screening_too_large"));
                }
                // The text of the last hit shows this one also.
                if found.start() < shown {
                    continue;
                }
                if *kind == "likely_name" && general_salutation(found.as_str(), &text[found.end()..]) {
                    continue;
                }
                let first = text.floor_char_boundary(found.start().saturating_sub(CONTEXT));
                let last = text.ceil_char_boundary(found.end().saturating_add(CONTEXT));
                let before = &text[first..found.start()];
                let after = &text[found.end()..last];
                let previous = before.rfind(['!', '?', '\n']).map(|i| i + 1);
                let previous_period = before.rfind(". ").map(|i| i + 2);
                let start = previous.max(previous_period).map_or(first, |i| first + i);
                let next = after.find(['!', '?', '\n']).into_iter().chain(after.find(". ")).min();
                let end = next.map_or(last, |i| found.end() + i + 1);
                shown = end;
                self.hit(kind, place, text[start..end].trim())?;
            }
        }
        Ok(())
    }

    /// If the text has a placeholder that the converter accepts. "[1]" has no letter and is not one.
    fn has_placeholder(&self, text: &str) -> bool {
        self.marker.find_iter(text).any(|found| found.as_str().chars().any(char::is_alphabetic))
    }

    /// Check text that can hold an address of the web, where "%40" can stand for "@".
    fn address(&mut self, place: &'static str, text: &str) -> Result<(), Error> {
        let decoded = percent_decoded(text);
        self.text(place, &decoded)?;
        if decoded == text { Ok(()) } else { self.text(place, text) }
    }

    /// The start, the middle or the end of a Word field.
    fn field_mark(&mut self, place: &'static str, paragraph: Option<&mut Paragraph>, attributes: &[(String, String)]) -> Result<(), Error> {
        if let Some(paragraph) = paragraph {
            paragraph.codes.push('\n');
            paragraph.run.1 = true;
        }
        let code = match attributes.iter().find(|(name, _)| name == "fldCharType").map(|(_, value)| value.as_str()) {
            Some("begin") => {
                self.fields.push(Some(String::new()));
                None
            }
            Some("separate") => self.fields.last_mut().and_then(Option::take),
            Some("end") => self.fields.pop().flatten(),
            _ => None,
        };
        code.map_or(Ok(()), |code| self.codes(place, &code))
    }

    /// Check field codes, one on each line. The copy has no properties of the file, so a field that
    /// shows one would lose its text.
    fn codes(&mut self, place: &'static str, codes: &str) -> Result<(), Error> {
        const PROPERTIES: [&str; 14] = [
            "DOCPROPERTY",
            "INFO",
            "TITLE",
            "SUBJECT",
            "AUTHOR",
            "KEYWORDS",
            "COMMENTS",
            "LASTSAVEDBY",
            "CREATEDATE",
            "SAVEDATE",
            "PRINTDATE",
            "EDITTIME",
            "REVNUM",
            "TEMPLATE",
        ];
        for code in codes.lines() {
            // A switch can follow the name with no space.
            let name = code.trim_start().split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or("");
            if PROPERTIES.iter().any(|property| name.eq_ignore_ascii_case(property)) {
                self.hit("file_detail", place, code.trim())?;
            }
        }
        self.address(place, codes)
    }

    /// Check the marks that an element sets on the file, for which the text does not matter.
    fn mark(&mut self, place: &'static str, local: &str) -> Result<(), Error> {
        let change = ["moveFrom", "moveTo", "customXmlIns", "customXmlDel", "customXmlMove"].iter().any(|start| local.starts_with(start));
        if change || matches!(local, "ins" | "del" | "cellIns" | "cellDel" | "cellMerge") || local.ends_with("Change") {
            self.hit("tracked_change", place, "")?;
        }
        if local == "comment" {
            self.hit("comment", place, "")?;
        }
        Ok(())
    }

    fn open_choice(&mut self, alternates: &mut [Alternates], fallback: bool) -> Open {
        self.placeholder = false;
        if let Some(alternates) = alternates.last_mut() {
            alternates.fallback |= fallback;
        }
        Open::Choice
    }

    /// The start and the end of the texts for different programs, and of one of them. A
    /// placeholder counts only if each text has one.
    fn alternates(&mut self, alternates: &mut Vec<Alternates>, ended: Option<Open>) {
        match ended {
            None => alternates.push(Alternates { before: self.placeholder, all: true, fallback: false }),
            Some(Open::Choice) => {
                if let Some(alternates) = alternates.last_mut() {
                    alternates.all &= self.placeholder;
                }
            }
            Some(_) => {
                if let Some(Alternates { before, all, fallback }) = alternates.pop() {
                    self.placeholder = before || all && fallback;
                }
            }
        }
    }

    /// Check the values of the attributes of one element.
    fn attributes(&mut self, place: &'static str, local: &str, attributes: &[(String, String)]) -> Result<(), Error> {
        // Word binds a control to the properties or the data that the copy does not have.
        if local == "dataBinding" {
            self.hit("file_detail", place, "")?;
        }
        for (name, value) in attributes {
            if name == "instr" {
                self.codes(place, value)?;
            } else if matches!(name.as_str(), "Target" | "href" | "src") {
                self.address(place, value)?;
            } else {
                self.scan(place, value, structural(local, name, value))?;
            }
        }
        Ok(())
    }

    /// A tab, a break or a hyphen in the text.
    fn space(&mut self, place: &'static str, paragraph: Option<&mut Paragraph>, local: &str) -> Result<(), Error> {
        let Some(paragraph) = paragraph else { return Ok(()) };
        if paragraph.choices > 0 {
            self.hit("alternate_text", place, "")?;
        }
        let (text, blank) = if local == "noBreakHyphen" { ('-', '-') } else { (' ', '\n') };
        paragraph.text.push(text);
        paragraph.blanks.push(blank);
        Ok(())
    }

    /// The end of an element.
    fn end(
        &mut self,
        place: &'static str,
        main: bool,
        open: Open,
        controls: &mut Vec<Control>,
        paragraphs: &mut Vec<Paragraph>,
        alternates: &mut Vec<Alternates>,
    ) -> Result<(), Error> {
        let bad = || Error::refused("bad_xml");
        match open {
            Open::Control => {
                let control = controls.pop().ok_or_else(bad)?;
                self.placeholder |= main && control.placeholder();
            }
            Open::Field => {
                self.fields.pop();
            }
            Open::Run => {
                if let Some(paragraph) = paragraphs.last_mut() {
                    paragraph.end_run();
                }
            }
            Open::Paragraph => {
                let paragraph = paragraphs.pop().ok_or_else(bad)?;
                self.placeholder |= main && self.has_placeholder(&paragraph.blanks);
                self.text(place, &paragraph.text)?;
                self.codes(place, &paragraph.codes)?;
            }
            Open::Choices | Open::BlockChoices | Open::Choice => {
                if open == Open::Choices {
                    paragraphs.last_mut().ok_or_else(bad)?.choices -= 1;
                }
                self.alternates(alternates, Some(open));
            }
            _ => {}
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
        let mut alternates = Vec::<Alternates>::new();
        self.fields.clear();
        loop {
            match reader.read_event().map_err(|_| bad())? {
                Event::Start(element) => {
                    let (ns, local) = reader.resolver().resolve_element(element.name());
                    let word = matches!(ns, ResolveResult::Bound(ns) if WORD.contains(&ns.into_inner()));
                    let local = local.into_inner();
                    if word {
                        self.mark(place, local)?;
                    }
                    let attributes = attributes(&element)?;
                    self.attributes(place, local, &attributes)?;
                    if stack.last() == Some(&Open::ControlSettings)
                        && let Some(control) = controls.last_mut()
                    {
                        control.read(word, local, &attributes);
                    }
                    let open = match local {
                        "p" if word => {
                            paragraphs.push(Paragraph::new(&stack));
                            Open::Paragraph
                        }
                        "r" if word => paragraphs.last_mut().map_or(Open::Run, Paragraph::start_run),
                        "txbxContent" if word => Open::TextBox,
                        "t" | "delText" => Open::text(word),
                        "instrText" | "delInstrText" if word => Open::Code,
                        "fldChar" if word => {
                            self.field_mark(place, paragraphs.last_mut(), &attributes)?;
                            Open::Other
                        }
                        "fldSimple" if word => {
                            // The code is an attribute, so the text in it is the result.
                            self.fields.push(None);
                            Open::Field
                        }
                        "tab" | "br" | "cr" | "noBreakHyphen" if word => {
                            self.space(place, paragraphs.last_mut(), local)?;
                            Open::Other
                        }
                        "AlternateContent" if matches!(ns, ResolveResult::Bound(ns) if ns.into_inner() == COMPATIBILITY) => {
                            self.alternates(&mut alternates, None);
                            paragraphs.last_mut().map_or(Open::BlockChoices, Paragraph::open_choices)
                        }
                        "Choice" | "Fallback" if matches!(stack.last(), Some(Open::Choices | Open::BlockChoices)) => {
                            self.open_choice(&mut alternates, local == "Fallback")
                        }
                        "sdt" if word => {
                            controls.push(Control { inline: !paragraphs.is_empty(), in_field: !self.fields.is_empty(), ..Control::default() });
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
                Event::End(_) => {
                    if let Some(open) = stack.pop() {
                        self.end(place, main, open, &mut controls, &mut paragraphs, &mut alternates)?;
                    }
                }
                Event::Eof => break,
                _ => {}
            }
        }
        // A damaged file can have a field with no end.
        while let Some(field) = self.fields.pop() {
            self.codes(place, &field.unwrap_or_default())?;
        }
        Ok(())
    }

    /// Word can split one word over many runs, so the text of a paragraph is joined first.
    fn characters(&mut self, place: &'static str, stack: &[Open], paragraphs: &mut [Paragraph], text: &str) -> Result<(), Error> {
        if let (Some(open @ (Open::Text | Open::Code)), Some(paragraph)) = (stack.last(), paragraphs.last_mut()) {
            // Word keeps ordinary text before the separator as a part of the code.
            if let Some(Some(code)) = self.fields.last_mut() {
                code.push_str(text);
            } else if *open == Open::Code {
                paragraph.codes.push_str(text);
            }
        }
        match (stack.last(), paragraphs.last_mut()) {
            // A program shows only one of the texts, so the joined text is not certain. Word does
            // this for an emoji, which has no letters or digits. A text box has its own paragraphs.
            (Some(Open::Text | Open::OtherText | Open::Code), Some(paragraph)) if paragraph.choices > 0 => {
                if text.chars().any(|c| c.is_alphanumeric() || c < '\u{2190}' && c != '\u{200d}') {
                    self.hit("alternate_text", place, text.trim())?;
                }
            }
            (Some(Open::Text | Open::OtherText), Some(paragraph)) => {
                paragraph.text.push_str(text);
                paragraph.blanks.push_str(if !self.fields.is_empty() { "\n" } else { text });
            }
            (Some(Open::Code), Some(_)) => {}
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

/// "Dear Sir or Madam" names nobody, but "Dear Sir John" does.
fn general_salutation(found: &str, after: &str) -> bool {
    let word = found.strip_prefix("Dear").map(str::trim_start).unwrap_or("");
    let next = after.split_whitespace().next().unwrap_or("");
    let name_follows = after.starts_with(char::is_whitespace) && next.starts_with(char::is_uppercase) && !next.eq_ignore_ascii_case("or");
    matches!(word, "Sir" | "Sirs" | "Madam" | "Mesdames" | "Counsel" | "Client") && !name_follows
}

/// An id, a measure, a colour or a shape can look like a telephone number or a postal code and is
/// not one. Only the attributes named here can hold one of these. Each other value is text.
fn structural(element: &str, attribute: &str, value: &str) -> bool {
    if matches!(attribute, "style" | "path" | "v" | "points" | "eqn" | "fmla" | "adj" | "coordsize" | "coordorigin" | "gfxdata") {
        return true;
    }
    let hex = value.bytes().all(|b| b.is_ascii_hexdigit());
    let colour = matches!(attribute, "fill" | "lastClr")
        || attribute == "color2" && matches!(element, "fill" | "stroke")
        || attribute.to_ascii_lowercase().ends_with("color")
        || attribute == "val" && matches!(element, "color" | "srgbClr");
    let id = attribute.starts_with("rsid")
        || matches!(attribute, "id" | "paraId" | "textId" | "relativeHeight" | "x" | "y" | "cx" | "cy" | "w" | "h" | "l" | "t" | "r" | "b")
        || attribute == "val" && (element.starts_with("rsid") || matches!(element, "id" | "docId" | "nsid" | "tmpl" | "axId" | "crossAx"));
    let number = value.trim_start_matches('-').trim_end_matches(|c: char| c.is_ascii_lowercase() || c == '%');
    let (whole, part) = number.split_once('.').unwrap_or((number, ""));
    let rgb = value.strip_prefix('#').unwrap_or(value);
    colour && rgb.len() == 6 && rgb.bytes().all(|b| b.is_ascii_hexdigit())
        || id && (hex || whole.bytes().chain(part.bytes()).all(|b| b.is_ascii_digit()))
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
        self.content && self.inline && !self.in_field && (self.field || (self.label && self.prompt && !self.fixed))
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
        assert!(found(&found_hits, "comment", "comment"), "{found_hits:?}");
    }

    #[test]
    fn tracked_formatting_is_reported() {
        let body = format!(
            "{CLEAN}<w:p><w:r><w:rPr><w:rPrChange w:id=\"1\" w:author=\"Synthetic Author\" w:date=\"2027-01-01T00:00:00Z\"/></w:rPr><w:t>Clean.</w:t></w:r></w:p>"
        );
        assert!(found(&hits(&body, &[]), "tracked_change", "body"));
        assert!(found(&hits(&format!("{CLEAN}<w:customXmlDelRangeStart w:id=\"1\"/>"), &[]), "tracked_change", "body"));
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

    const OFFICE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    const RELS: &str = "application/vnd.openxmlformats-package.relationships+xml";
    const WORD_TYPE: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";

    fn rels(items: &[(&str, &str)]) -> Vec<u8> {
        let items: String = items
            .iter()
            .enumerate()
            .map(|(n, (ty, target))| format!("<Relationship Id=\"r{n}\" Type=\"{OFFICE}/{ty}\" Target=\"{target}\"/>"))
            .collect();
        format!("<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{items}</Relationships>").into_bytes()
    }
    fn header(text: &str) -> Vec<u8> {
        format!("<w:hdr xmlns:w=\"{W}\">{}</w:hdr>", para(text)).into_bytes()
    }
    fn kinds(hits: &[Hit]) -> Vec<(&str, &str)> {
        hits.iter().map(|hit| (hit.kind, hit.place)).collect()
    }

    #[test]
    fn text_that_only_some_programs_show_is_reported_but_an_emoji_and_a_text_box_are_not() {
        let choices = |choice: &str, fallback: &str| {
            format!(
                "{CLEAN}<w:p><w:r><w:t>synthetic@exam</w:t></w:r><mc:AlternateContent xmlns:mc=\"{COMPATIBILITY}\"><mc:Choice Requires=\"w14\">{choice}</mc:Choice><mc:Fallback>{fallback}</mc:Fallback></mc:AlternateContent></w:p>"
            )
        };
        let run = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
        assert!(found(&hits(&choices(&run("other"), &run("ple.invalid")), &[]), "alternate_text", "body"));
        assert!(found(&hits(&choices("<w:r><w:tab/></w:r>", ""), &[]), "alternate_text", "body"));
        assert_eq!(kinds(&hits(&choices("", &run("\u{1f600}")), &[])), []);
        let text_box = format!("<w:r><w:pict><w:txbxContent>{}</w:txbxContent></w:pict></w:r>", para("Clean."));
        assert_eq!(kinds(&hits(&choices(&text_box, &text_box), &[])), []);
    }

    #[test]
    fn file_details_are_known_by_their_relationship_and_a_used_part_stays() {
        let custom = format!("<data>{EMAIL}</data>");
        let utf16: Vec<u8> = "<data/>".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let png = b"\x89PNG synthetic".to_vec();
        let file = package(
            CLEAN,
            &[
                ("_rels/.rels", RELS, rels(&[("officeDocument", "word/document.xml"), ("metadata/thumbnail", "media/preview.png")])),
                (
                    "word/_rels/document.xml.rels",
                    RELS,
                    rels(&[("customXml", "../data/item1.xml"), ("customXml", "../customXml/item2.xml"), ("header", "/docProps/Header%201.xml")]),
                ),
                ("data/item1.xml", "application/xml", custom.into_bytes()),
                ("data/_rels/item1.xml.rels", RELS, rels(&[("customXmlProps", "props.xml")])),
                ("data/props.xml", "application/xml", b"<props/>".to_vec()),
                ("customXml/item2.xml", "application/xml", utf16),
                ("media/preview.png", "image/png", png),
                ("docProps/header 1.xml", &format!("{WORD_TYPE}.header+xml"), header("Clean.")),
            ],
        );
        let (found_hits, copy) = prepare(&file).unwrap();
        assert_eq!(kinds(&found_hits), []);
        let copy = Package::open(&copy).unwrap();
        assert_eq!(
            copy.parts.keys().collect::<Vec<_>>(),
            ["_rels/.rels", "docProps/header 1.xml", "word/_rels/document.xml.rels", "word/document.xml"]
        );
        let links = String::from_utf8(copy.parts["word/_rels/document.xml.rels"].1.clone()).unwrap();
        assert!(links.contains("Header%201.xml") && !links.contains("item"), "{links}");
    }

    #[test]
    fn a_detail_that_the_document_uses_stops_the_file() {
        let core = "application/vnd.openxmlformats-package.core-properties+xml";
        let used = |extra: &[(&str, &str, Vec<u8>)]| prepare(&package(CLEAN, extra)).unwrap();
        let props = || b"<props/>".to_vec();
        let (kept, _) = used(&[("word/_rels/document.xml.rels", RELS, rels(&[("header", "details.xml")])), ("word/details.xml", core, props())]);
        assert_eq!(kinds(&kept), [("file_detail", "file")]);
        // A removed part does not keep another one.
        let (gone, copy) = used(&[
            ("word/_rels/document.xml.rels", RELS, rels(&[("customXml", "data.xml")])),
            ("word/data.xml", "application/xml", props()),
            ("word/_rels/data.xml.rels", RELS, rels(&[("other", "details.xml")])),
            ("word/details.xml", core, props()),
        ]);
        assert_eq!(kinds(&gone), []);
        assert_eq!(Package::open(&copy).unwrap().parts.len(), 2);

        let control = "<w:sdt><w:sdtPr><w:dataBinding w:storeItemID=\"{12345678-1234-1234-1234-123456789012}\"/></w:sdtPr><w:sdtContent/></w:sdt>";
        assert_eq!(kinds(&hits(&format!("{CLEAN}{control}"), &[])), [("file_detail", "body")]);
        // A preview picture that the document also shows would stay in the copy as the preview.
        let (preview, copy) = used(&[
            ("_rels/.rels", RELS, rels(&[("officeDocument", "word/document.xml"), ("metadata/thumbnail", "word/media/image1.png")])),
            ("word/_rels/document.xml.rels", RELS, rels(&[("image", "media/image1.png")])),
            ("word/media/image1.png", "image/png", b"\x89PNG synthetic".to_vec()),
        ]);
        assert!(found(&preview, "file_detail", "file") && copy.is_empty(), "{preview:?}");
        let simple = |code: &str| hits(&format!("{CLEAN}<w:p><w:fldSimple w:instr=\"{code}\"/></w:p>"), &[]);
        let long = |code: &str| {
            let mark = |ty: &str| format!("<w:r><w:fldChar w:fldCharType=\"{ty}\"/></w:r>");
            let code = format!("<w:r><w:instrText>{code}</w:instrText></w:r>");
            hits(&format!("{CLEAN}<w:p>{}{code}{}{}</w:p>", mark("begin"), mark("separate"), mark("end")), &[])
        };
        for code in [" DOCPROPERTY Matter ", " Title ", " CREATEDATE ", "SAVEDATE\\@ yyyy", " PRINTDATE ", " EDITTIME ", " REVNUM ", " TEMPLATE "] {
            for found_hits in [simple(code), long(code)] {
                assert_eq!(kinds(&found_hits), [("file_detail", "body")], "{code}");
            }
        }
        // A code can be in ordinary text also.
        let field = |tag: &str, code: &str| {
            let mark = |ty: &str| format!("<w:r><w:fldChar w:fldCharType=\"{ty}\"/></w:r>");
            format!("{}<w:r><w:{tag}>{code}</w:{tag}></w:r>{}{}", mark("begin"), mark("separate"), mark("end"))
        };
        assert!(found(&hits(&format!("{CLEAN}<w:p>{}</w:p>", field("t", "TITLE")), &[]), "file_detail", "body"));
        // Text of a drawing is not a part of the code, so it does not hide the name.
        let drawing = "<w:r><a:t xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\">Clean</a:t></w:r>";
        let hidden = field("instrText", "TITLE").replacen("</w:r>", &format!("</w:r>{drawing}"), 1);
        assert!(found(&hits(&format!("{CLEAN}<w:p>{hidden}</w:p>"), &[]), "file_detail", "body"));
        for (tag, choice, fallback) in [("instrText", "TITLE", "TITLE"), ("instrText", "PAGE", "TITLE"), ("t", "TITLE", "PAGE")] {
            let found_hits = hits(
                &format!(
                    "{CLEAN}<w:p><mc:AlternateContent xmlns:mc=\"{COMPATIBILITY}\"><mc:Choice Requires=\"w14\">{}</mc:Choice><mc:Fallback>{}</mc:Fallback></mc:AlternateContent></w:p>",
                    field(tag, choice),
                    field(tag, fallback)
                ),
                &[],
            );
            assert!(found(&found_hits, "file_detail", "body"), "{found_hits:?}");
        }
        for code in [" MERGEFIELD Title ", " PAGE ", " NUMPAGES ", " DATE "] {
            for found_hits in [simple(code), long(code)] {
                assert_eq!(kinds(&found_hits), [], "{code}");
            }
        }
    }

    #[test]
    fn a_placeholder_counts_only_if_each_program_shows_one() {
        let text_box = |text: &str| format!("<w:txbxContent>{}</w:txbxContent>", para(text));
        let both = |choice: &str, fallback: &str| {
            format!(
                "<mc:AlternateContent xmlns:mc=\"{COMPATIBILITY}\"><mc:Choice Requires=\"w14\">{choice}</mc:Choice>{fallback}</mc:AlternateContent>"
            )
        };
        let choices = |choice: &str, fallback: &str| {
            let found_hits = hits(&format!("<w:p><w:r>{}</w:r></w:p>", both(&text_box(choice), fallback)), &[]);
            assert!(kinds(&found_hits).iter().all(|hit| hit == &("no_placeholder", "body")), "{found_hits:?}");
            !found_hits.is_empty()
        };
        let fallback = |text: &str| format!("<mc:Fallback>{}</mc:Fallback>", text_box(text));
        assert!(!choices("[Name]", &fallback("[Name]")));
        assert!(choices("[Name]", &fallback("Clean.")));
        assert!(choices("Clean.", &fallback("[Name]")));
        assert!(choices("[Name]", ""));
        // Outside a text box, a paragraph that only some programs show stops the upload.
        let paragraphs = both(&para("[Name] first"), &format!("<mc:Fallback>{}</mc:Fallback>", para("[Name] other")));
        for body in [format!("{CLEAN}{paragraphs}"), format!("{CLEAN}<w:p><w:r><w:txbxContent>{paragraphs}</w:txbxContent></w:r></w:p>")] {
            assert_eq!(kinds(&hits(&body, &[])), [("alternate_text", "body"), ("alternate_text", "body")]);
        }
    }

    #[test]
    fn a_field_code_over_two_paragraphs_is_checked() {
        let mark = |kind: &str| format!("<w:r><w:fldChar w:fldCharType=\"{kind}\"/></w:r>");
        let code = |text: &str| format!("<w:r><w:instrText xml:space=\"preserve\">{text}</w:instrText></w:r>");
        let split = format!("{}{}</w:p><w:p>{}{}{}", mark("begin"), code(" DOCPRO"), code("PERTY Matter "), mark("separate"), mark("end"));
        let nested = format!("{}{}{split}{}{}", mark("begin"), code(" IF "), code(" = 1 "), mark("end"));
        let simple = format!("{CLEAN}<w:p><w:fldSimple w:instr=\"PAGE\">{}</w:fldSimple></w:p>", code(EMAIL));
        assert!(found(&hits(&simple, &[]), "email", "body"));
        let no_end = format!("{}{}", mark("begin"), code(" TITLE "));
        for field in [split, nested, no_end] {
            let found_hits = hits(&format!("{CLEAN}<w:p>{field}</w:p>"), &[]);
            assert_eq!(kinds(&found_hits), [("file_detail", "body")], "{field}");
        }
    }

    /// The converter refuses a file with no placeholder that it can use. This check must agree with it.
    #[test]
    fn a_placeholder_counts_only_where_the_converter_can_use_it() {
        let run = |inside: &str| format!("<w:r>{inside}</w:r>");
        let mark = |kind: &str| run(&format!("<w:fldChar w:fldCharType=\"{kind}\"/>"));
        let text = run("<w:t>[Name]</w:t>");
        let complex = format!("{}{}{}{text}{}", mark("begin"), run("<w:instrText>REF a</w:instrText>"), mark("separate"), mark("end"));
        let control = |inside: &str| format!("<w:sdt><w:sdtPr><w:tag w:val=\"field:name\"/></w:sdtPr><w:sdtContent>{inside}</w:sdtContent></w:sdt>");
        let clean = run("<w:t>Clean.</w:t>");
        for (paragraph, usable) in [
            (text.clone(), true),
            (format!("<w:fldSimple w:instr=\"REF a\">{text}</w:fldSimple>"), false),
            (format!("<w:fldSimple w:instr=\"REF a\">{clean}</w:fldSimple>{text}"), true),
            (complex.clone(), false),
            (format!("{complex}{text}"), true),
            (format!("{}{}{}{}", mark("begin"), mark("separate"), control(&clean), mark("end")), false),
            (control(&clean), true),
            (format!("</w:p>{}<w:p>", control(&format!("<w:p>{clean}</w:p>"))), false),
            (format!("{}<w:r><w:fldChar w:fldCharType=\"end\"/><w:t>[Name]</w:t></w:r>", mark("begin")), false),
            (run("<w:t>[Client</w:t><w:tab/><w:t>Name]</w:t>"), false),
            (run("<w:t>[1]</w:t>"), false),
            (run("<w:t>[1] [Name]</w:t>"), true),
            (run(&format!("<w:t>[{}]</w:t>", "a".repeat(150))), true),
            (run(&format!("<w:t>[{}]</w:t>", "a".repeat(151))), false),
        ] {
            let found_hits = hits(&format!("<w:p>{paragraph}</w:p>"), &[]);
            assert_eq!(kinds(&found_hits), if usable { vec![] } else { vec![("no_placeholder", "body")] }, "{paragraph}");
        }
        // A field can go over more than one paragraph.
        let over = format!("<w:p>{}{}</w:p><w:p>{text}</w:p><w:p>{}</w:p>", mark("begin"), mark("separate"), mark("end"));
        assert_eq!(kinds(&hits(&over, &[])), [("no_placeholder", "body")]);
    }

    #[test]
    fn a_picture_is_reported_where_it_is_used() {
        let png = b"\x89PNG synthetic".to_vec();
        let found_hits = hits(
            CLEAN,
            &[
                ("word/header1.xml", &format!("{WORD_TYPE}.header+xml"), header("Clean.")),
                ("word/_rels/header1.xml.rels", RELS, rels(&[("image", "media/image1.png")])),
                ("word/media/image1.png", "image/png", png),
            ],
        );
        assert_eq!(kinds(&found_hits), [("picture", "header")]);
    }

    #[test]
    fn encoded_and_internal_link_targets_are_checked() {
        let link = |target: &str, mode: &str| {
            let xml = format!(
                "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"r1\" Type=\"{OFFICE}/hyperlink\" Target=\"{target}\"{mode}/></Relationships>"
            );
            hits(CLEAN, &[("word/_rels/document.xml.rels", RELS, xml.into_bytes())])
        };
        let external = link("mailto:synthetic%2Bclient%40example%2Einvalid", " TargetMode=\"External\"");
        assert!(external.iter().any(|hit| hit.sentence.contains("synthetic+client@example.invalid")), "{external:?}");
        assert!(found(&link(&format!("document.xml#{EMAIL}"), ""), "email", "link"));
        let field = format!("{CLEAN}<w:p><w:r><w:instrText>HYPERLINK \"mailto:synthetic%40example%2einvalid\"</w:instrText></w:r></w:p>");
        assert!(found(&hits(&field, &[]), "email", "body"));
        let both = link("https://example.invalid/4165550100%41?contact=synthetic%40example.invalid", " TargetMode=\"External\"");
        assert!(found(&both, "email", "link") && found(&both, "telephone", "link"), "{both:?}");
    }

    #[test]
    fn names_of_fonts_and_parts_are_checked_but_ids_are_not() {
        let fonts = |value: &str| format!("<w:fonts xmlns:w=\"{W}\"><w:font><w:altName w:val=\"{value}\"/></w:font></w:fonts>").into_bytes();
        let ty = format!("{WORD_TYPE}.fontTable+xml");
        for value in [EMAIL, "416-555-0100", "Dr. Rowan"] {
            assert_eq!(hits(CLEAN, &[("word/fontTable.xml", &ty, fonts(value))]).len(), 1, "{value}");
        }
        assert_eq!(hits(CLEAN, &[("word/fontTable.xml", &ty, fonts("4165550100"))]).len(), 1);
        assert_eq!(kinds(&hits(CLEAN, &[("word/fontTable.xml", &ty, fonts("Calibri"))])), []);
        for value in ["A1B2C3", "4165550100", "-4165550100", "416555.0100pt", "{12345678-1234-1234-1234-123456789012}"] {
            assert_eq!(kinds(&hits(&format!("{CLEAN}<w:p w:id=\"{value}\"/>"), &[])), [], "{value}");
        }
        let editor = |value: &str| hits(&format!("{CLEAN}<w:permStart w:id=\"4165550100\" w:ed=\"{value}\"/><w:permEnd w:id=\"4165550100\"/>"), &[]);
        assert_eq!(kinds(&editor("firm")), []);
        let long_colour = "<v:fill xmlns:v=\"urn:schemas-microsoft-com:vml\" color2=\"4165550100\"/>";
        assert!(found(&hits(&format!("{CLEAN}<w:p><w:r>{long_colour}</w:r></w:p>"), &[]), "telephone", "body"));
        assert!(found(&editor("4165550100"), "telephone", "body") && found(&editor("A1B2C3"), "postal_code", "body"));
        for colour in [
            "<w:color w:val=\"A1B2C3\"/>",
            "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"A1B2C3\"/>",
            "<v:fill xmlns:v=\"urn:schemas-microsoft-com:vml\" color2=\"#A1B2C3\"/>",
        ] {
            assert_eq!(kinds(&hits(&format!("{CLEAN}<w:p><w:r><w:rPr>{colour}</w:rPr></w:r></w:p>"), &[])), [], "{colour}");
        }
        assert!(found(&hits(CLEAN, &[(&format!("word/{EMAIL}.xml"), &ty, fonts("Calibri"))]), "email", "name of a part of the file"));
    }

    #[test]
    fn an_unused_default_type_is_accepted() {
        let file = package(CLEAN, &[]);
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(file)).unwrap();
        let mut types = String::new();
        std::io::Read::read_to_string(&mut zip.by_name("[Content_Types].xml").unwrap(), &mut types).unwrap();
        let types = types.replace("<Override", "<Default Extension=\"fntdata\" ContentType=\"application/x-fontdata\"/><Override");
        let build = |font: bool| {
            let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            let mut add = |name: &str, bytes: &[u8]| {
                out.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
                out.write_all(bytes).unwrap();
            };
            add("[Content_Types].xml", types.as_bytes());
            add("word/document.xml", &doc(CLEAN));
            if font {
                add("word/fonts/font1.fntdata", b"synthetic");
            }
            out.finish().unwrap().into_inner()
        };
        assert_eq!(kinds(&prepare(&build(false)).unwrap().0), []);
        assert!(matches!(prepare(&build(true)), Err(Error::Refused { code: "unknown_type", .. })));
    }

    #[test]
    fn many_equal_findings_take_little_time_and_stop() {
        let many = |n| prepare(&package(&format!("{CLEAN}{}", para(&" $1".repeat(n))), &[]));
        let (found_hits, copy) = many(5_000).unwrap();
        assert!(!copy.is_empty() && found_hits.len() <= 3, "{}", found_hits.len());
        assert!(found_hits.iter().all(|hit| hit.kind == "money" && hit.sentence.len() <= 2 * CONTEXT + 2));
        assert!(matches!(many(MAX_FINDINGS + 1), Err(Error::Refused { code: "screening_too_large", .. })));
    }

    #[test]
    fn a_general_salutation_is_not_a_name() {
        for text in ["Dear Sir or Madam:", "Dear Sir Or Madam:", "Dear Sir/Madam,", "Dear Counsel:"] {
            assert_eq!(kinds(&hits(&format!("{CLEAN}{}", para(text)), &[])), [], "{text}");
        }
        for text in ["Dear Sir Rowan,", "Dear Madam Rowan:", "Dear Rowan,"] {
            assert!(found(&hits(&format!("{CLEAN}{}", para(text)), &[]), "likely_name", "body"), "{text}");
        }
    }

    /// Checks real files that a person names, to compare results with a word processor.
    #[test]
    #[ignore = "needs LINCHPIN_SCREEN_FILES, a folder of Word files with invented data"]
    fn local_files() {
        let folder = std::path::PathBuf::from(std::env::var_os("LINCHPIN_SCREEN_FILES").unwrap());
        let mut files: Vec<_> = std::fs::read_dir(&folder)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "docx"))
            .collect();
        files.sort();
        for path in files {
            let start = std::time::Instant::now();
            let result = prepare(&std::fs::read(&path).unwrap());
            println!("{} {:?} {:?}", path.file_name().unwrap().display(), start.elapsed(), result.as_ref().map(|(hits, _)| hits));
            if let Ok((_, copy)) = result
                && !copy.is_empty()
            {
                std::fs::create_dir_all(folder.join("copies")).unwrap();
                std::fs::write(folder.join("copies").join(path.file_name().unwrap()), copy).unwrap();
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
