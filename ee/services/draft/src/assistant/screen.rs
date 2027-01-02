use std::sync::OnceLock;

use quick_xml::XmlVersion;
use quick_xml::events::Event;
use quick_xml::name::ResolveResult;
use quick_xml::reader::NsReader;
use regex::Regex;
use serde::Serialize;

use crate::{
    Error,
    docx::{checked_document, extract_wml_text, has_tracked_changes},
};

#[derive(Debug, Serialize)]
pub struct Hit {
    pub kind: &'static str,
    pub sentence: String,
}

const WORD: [&str; 2] = ["http://schemas.openxmlformats.org/wordprocessingml/2006/main", "http://purl.oclc.org/ooxml/wordprocessingml/main"];

#[derive(Default)]
struct Control {
    content: bool,
    field: bool,
    inline: bool,
    label: bool,
    prompt: bool,
    fixed: bool,
}

const RULES: [(&str, &str); 5] = [
    ("money", r"(?i)(?:[$€£]\s*\d|\b(?:CAD|USD|EUR|GBP)\s*\d|\d[\d,.]*\s*(?:dollars?|CAD|USD|EUR|GBP)\b)"),
    ("email", r"(?i)[a-z0-9.!#$%&'*+/=?^_`{|}~-]+@[a-z0-9](?:[a-z0-9.-]*[a-z0-9])?\.[a-z]{2,}"),
    ("telephone", r"(?:\+?1[ .-]?)?(?:\([0-9]{3}\)|\b[0-9]{3})[ .-]?[0-9]{3}[ .-]?[0-9]{4}\b"),
    ("postal_code", r"(?i)\b[A-Z][0-9][A-Z][ -]?[0-9][A-Z][0-9]\b"),
    ("likely_name", r"\b(?:Mr|Mrs|Ms|Miss|Dr)\.?\s+\p{Lu}[\p{L}'’-]+|\bDear\s+\p{Lu}[\p{L}'’-]+"),
];

/// Content types for WML text parts whose text is screened.
const WML_TEXT_CTS: &[&str] = &[
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.endnotes+xml",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.glossary+xml",
];

/// Check arbitrary text against the same RULES used for document screening.
/// Returns hits with the same format as `check()`.
pub fn check_text(text: &str) -> Result<Vec<Hit>, Error> {
    static PATTERNS: OnceLock<Option<Vec<Regex>>> = OnceLock::new();
    let patterns = PATTERNS.get_or_init(|| RULES.iter().map(|(_, rule)| Regex::new(rule)).collect::<Result<Vec<_>, _>>().ok());
    let patterns = patterns.as_ref().ok_or(Error::Unavailable)?;
    let mut hits = Vec::new();
    for ((kind, _), rule) in RULES.iter().zip(patterns) {
        for found in rule.find_iter(text) {
            hits.push(Hit { kind, sentence: found.as_str().to_owned() });
        }
    }
    Ok(hits)
}

/// Screen all document parts and relationship targets.
/// Checks text in body, headers, footers, footnotes, endnotes, and glossary.
/// Detects images, comments, tracked changes, and custom XML.
/// Checks all external relationship targets.
#[allow(clippy::cognitive_complexity)]
pub fn check(docx: &[u8]) -> Result<Vec<Hit>, Error> {
    let (links, main, entries) = checked_document(docx)?;
    let mut hits = Vec::new();

    static PATTERNS: OnceLock<Option<Vec<Regex>>> = OnceLock::new();
    let patterns = PATTERNS.get_or_init(|| RULES.iter().map(|(_, rule)| Regex::new(rule)).collect::<Result<Vec<_>, _>>().ok());
    let patterns = patterns.as_ref().ok_or(Error::Unavailable)?;
    let mut reported_bytes = 0;

    // Helper: check text against RULES, appending hits
    let check_text = |text: &str, hits: &mut Vec<Hit>, patterns: &[Regex], reported_bytes: &mut usize| -> Result<(), Error> {
        for ((kind, _), rule) in RULES.iter().zip(patterns) {
            for found in rule.find_iter(text) {
                let before = &text[..found.start()];
                let after = &text[found.end()..];
                let previous = before.rfind(['!', '?', '\n']).map(|i| i + 1);
                let previous_period = before.rfind(". ").map(|i| i + 2);
                let start = previous.max(previous_period).unwrap_or(0);
                let next = after.find(['!', '?', '\n']).into_iter().chain(after.find(". ")).min();
                let end = next.map_or(text.len(), |i| found.end() + i + 1);
                let sentence = text[start..end].trim();
                *reported_bytes += sentence.len() + 32;
                if *reported_bytes > 2 * 1024 * 1024 {
                    return Err(Error::refused("screening_too_large"));
                }
                hits.push(Hit { kind, sentence: sentence.into() });
            }
        }
        Ok(())
    };

    // Check relationship targets (all external relationships, not just hyperlinks)
    for link in &links {
        let decoded = link.replace("%20", " ").replace("%40", "@");
        check_text(&decoded, &mut hits, patterns, &mut reported_bytes)?;
    }

    // Check all entries by content type
    let mut has_images = false;
    let mut has_comments = false;
    let mut has_custom_xml = false;

    let mut has_tracked = false;
    for (name, (bytes, ct)) in &entries {
        let ct_str = ct.as_str();
        // Detect images by content type
        if ct_str.starts_with("image/") {
            has_images = true;
        }
        // Detect comments
        if ct_str.contains("comments+xml") && !ct_str.contains("Ids") && !ct_str.contains("Extended") && !ct_str.contains("Extensible") {
            has_comments = true;
        }
        // Detect custom XML by content type or path
        if ct_str.contains("customXml") || name.starts_with("customXml/") {
            has_custom_xml = true;
        }
        // Extract text from WML text parts (except main document, handled by body parser)
        let is_body = name.contains("document") && !name.contains("glossary");
        if WML_TEXT_CTS.contains(&ct_str)
            && !is_body
            && let Ok(paragraphs) = extract_wml_text(bytes)
        {
            for para in &paragraphs {
                check_text(para, &mut hits, patterns, &mut reported_bytes)?;
            }
        }
        // Check for tracked changes in all WML parts
        if WML_TEXT_CTS.contains(&ct_str)
            && let Ok(true) = has_tracked_changes(bytes)
        {
            has_tracked = true;
        }
    }

    // Add refusal hits for detected features
    if has_images {
        hits.push(Hit { kind: "images", sentence: "The document contains images which are not allowed.".into() });
    }
    if has_comments {
        hits.push(Hit { kind: "comments", sentence: "The document contains comments which are not allowed.".into() });
    }
    if has_custom_xml {
        hits.push(Hit { kind: "custom_xml", sentence: "The document contains custom XML data which is not allowed.".into() });
    }
    if has_tracked {
        hits.push(Hit { kind: "tracked_changes", sentence: "The document contains tracked changes which are not allowed.".into() });
    }

    // Process main document body (existing logic for placeholder detection and body text screening)
    let mut reader = NsReader::from_reader(main.as_slice());
    reader.config_mut().expand_empty_elements = true;
    let mut stack = Vec::new();
    let mut controls = Vec::<Control>::new();
    let mut paragraphs = Vec::<String>::new();
    let mut placeholder = false;
    static MARKER: OnceLock<Option<Regex>> = OnceLock::new();
    let marker = MARKER.get_or_init(|| Regex::new(r"\[[^\[\]\r\n]*\p{L}[^\[\]\r\n]*\]|\$\{[a-zA-Z][a-zA-Z0-9_]*\}").ok());
    let marker = marker.as_ref().ok_or(Error::Unavailable)?;
    let bad = || Error::refused("bad_xml");
    loop {
        match reader.read_event().map_err(|_| bad())? {
            Event::Start(element) => {
                let (ns, local) = reader.resolver().resolve_element(element.name());
                let word = matches!(ns, ResolveResult::Bound(ns) if WORD.contains(&ns.into_inner()));
                let local = local.into_inner();
                if stack.last() == Some(&b'r')
                    && let Some(control) = controls.last_mut()
                {
                    if word && matches!(local, "alias" | "tag") {
                        let label = element.attributes().filter_map(Result::ok).find(|attr| {
                            let (ns, name) = reader.resolver().resolve_attribute(attr.key);
                            matches!(ns, ResolveResult::Bound(ns) if WORD.contains(&ns.into_inner())) && name.into_inner() == "val"
                        });
                        if let Some(label) = label {
                            let value = label.normalized_value(XmlVersion::Implicit1_0).map_err(|_| bad())?;
                            control.label |= !value.trim().is_empty();
                            control.field |= local == "tag" && value.strip_prefix("field:").is_some_and(|key| !key.is_empty());
                        }
                    }
                    control.prompt |= word && local == "showingPlcHdr";
                    control.fixed |= matches!(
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
                let kind = if word && local == "body" {
                    b'b'
                } else if word && stack.contains(&b'b') {
                    match local {
                        "p" => {
                            paragraphs.push(String::new());
                            b'p'
                        }
                        "t" => b't',
                        "tab" | "br" | "cr" => {
                            if let Some(paragraph) = paragraphs.last_mut() {
                                paragraph.push(' ');
                            }
                            0
                        }
                        "sdt" => {
                            controls.push(Control { inline: !paragraphs.is_empty(), ..Control::default() });
                            b's'
                        }
                        "sdtPr" if stack.last() == Some(&b's') => b'r',
                        "sdtContent" if stack.last() == Some(&b's') => {
                            controls.last_mut().ok_or_else(bad)?.content = true;
                            0
                        }
                        _ => 0,
                    }
                } else {
                    0
                };
                stack.push(kind);
            }
            Event::Text(text) if stack.last() == Some(&b't') => {
                if let Some(paragraph) = paragraphs.last_mut() {
                    paragraph.push_str(&text.xml10_content());
                }
            }
            Event::CData(text) if stack.last() == Some(&b't') => {
                if let Some(paragraph) = paragraphs.last_mut() {
                    paragraph.push_str(text.as_ref());
                }
            }
            Event::GeneralRef(reference) if stack.last() == Some(&b't') => {
                if let Some(paragraph) = paragraphs.last_mut() {
                    let reference = reference.as_ref();
                    let encoded = format!("&{reference};");
                    paragraph.push_str(&quick_xml::escape::unescape(&encoded).map_err(|_| bad())?);
                }
            }
            Event::End(_) => match stack.pop() {
                Some(b's') => {
                    let control = controls.pop().ok_or_else(bad)?;
                    placeholder |= control.content && (control.field || (control.inline && control.label && control.prompt && !control.fixed));
                }
                Some(b'p') => {
                    let paragraph = paragraphs.pop().ok_or_else(bad)?;
                    placeholder |= marker.is_match(&paragraph);
                    for ((kind, _), rule) in RULES.iter().zip(patterns) {
                        for found in rule.find_iter(&paragraph) {
                            let before = &paragraph[..found.start()];
                            let after = &paragraph[found.end()..];
                            let previous = before.rfind(['!', '?', '\n']).map(|i| i + 1);
                            let previous_period = before.rfind(". ").map(|i| i + 2);
                            let start = previous.max(previous_period).unwrap_or(0);
                            let next = after.find(['!', '?', '\n']).into_iter().chain(after.find(". ")).min();
                            let end = next.map_or(paragraph.len(), |i| found.end() + i + 1);
                            let sentence = paragraph[start..end].trim();
                            reported_bytes += sentence.len() + 32;
                            if reported_bytes > 2 * 1024 * 1024 {
                                return Err(Error::refused("screening_too_large"));
                            }
                            hits.push(Hit { kind, sentence: sentence.into() });
                        }
                    }
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    if !placeholder {
        hits.push(Hit { kind: "no_placeholder", sentence: String::new() });
    }
    Ok(hits)
}
