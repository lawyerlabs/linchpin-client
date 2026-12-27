//! A file that leaves Draft has no prompt that staff did not replace.

use std::io::{Cursor, Read as _};
use std::path::Path;
use std::sync::Arc;

use craft_wordmodel::table::Cell;
use craft_wordmodel::{Block, Document as Word, InlineObject};
use linchpin_draft_contract::{BlockKind, Contract, Document, Include, Piece, Release};
use linchpin_draft_document::{Input, build, without_prompts};

use crate::{Case, TYPES, json, labels, para, paragraphs, position, read, text};

fn prompts(document: &Document) -> Vec<String> {
    let words = |text: &[Piece]| text.iter().filter_map(|p| if let Piece::Text(t) = p { Some(t.as_str()) } else { None }).collect();
    document.template.blocks.iter().filter(|b| b.kind == BlockKind::Prompt).map(|b| words(&b.text)).collect()
}

/// The text of each part of the file without XML tags, and each part as it is.
fn parts(docx: &[u8]) -> Vec<(String, String)> {
    let mut zip = zip::ZipArchive::new(Cursor::new(docx)).unwrap();
    let mut out = Vec::new();
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).unwrap();
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).unwrap();
        let raw = String::from_utf8_lossy(&bytes).replace("&amp;", "&").replace("&apos;", "'").replace("&quot;", "\"");
        let mut inside = false;
        let shown = raw
            .chars()
            .filter(|c| {
                inside = *c == '<' || inside && *c != '>';
                !inside && *c != '>'
            })
            .collect();
        out.push((raw, shown));
    }
    out
}

fn texts(doc: &Word) -> Vec<String> {
    paragraphs(&doc.body).iter().map(text).collect()
}

#[test]
fn each_shipped_document_leaves_without_its_prompts() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../linchpin/contracts/draft/release");
    let contract = Contract::load().unwrap();
    let release = Release::read(&contract, &std::fs::read(root.join("release.json")).unwrap(), |p| std::fs::read(root.join(p)).ok()).unwrap();
    let mut seen = 0;
    for document in release.offered() {
        let template = &document.template;
        let mut proceeding = json("proceeding.json").as_object().unwrap().clone();
        if let Some(kind) = template.shared.fixed.get("proceeding_type") {
            proceeding.insert("proceeding_type".into(), serde_json::json!(kind));
        }
        if template.document_type == "statement_of_defence" {
            proceeding.remove("lawyer_for");
            proceeding.remove("other_lawyers");
        }
        let kept = template.blocks.iter().filter(|b| matches!(b.include, Include::Suggested | Include::Optional)).map(|b| b.slug.clone()).collect();
        let values = contract.resolve(template, &proceeding, &serde_json::Map::new(), &kept).unwrap();
        let docx = build(&Input { contract: &contract, document, values: &values }).unwrap();
        // A save in the editor or in Word writes the file again.
        for file in [docx.clone(), craft_docx::write(&read(&docx)).unwrap(), craft_docx::write(&super::apply::word_save(&docx)).unwrap()] {
            let before = read(&file);
            let words: Vec<String> = prompts(document).into_iter().filter(|words| texts(&before).contains(words)).collect();
            seen += words.len();
            let Some(clean) = without_prompts(&file).unwrap() else {
                assert!(words.is_empty(), "{} kept its prompts", template.slug);
                continue;
            };
            for (raw, shown) in parts(&clean) {
                assert!(!raw.contains("prompt:"), "{}", template.slug);
                for prompt in &words {
                    assert!(!raw.contains(prompt.as_str()) && !shown.contains(prompt.as_str()), "{}: {prompt}", template.slug);
                }
            }
            // Only the paragraphs of the prompts are gone, and the numbers follow.
            let after = read(&clean);
            let want: Vec<String> = texts(&before).into_iter().filter(|t| !words.contains(t)).collect();
            assert_eq!(texts(&after), want, "{}", template.slug);
            let mut stripped = before.clone();
            stripped.body.retain(|b| !matches!(&**b, Block::Para(p) if words.contains(&text(p))));
            assert_eq!(labels(&after), labels(&stripped), "{}", template.slug);
            for (left, right) in paragraphs(&after.body).iter().zip(paragraphs(&stripped.body)) {
                assert_eq!(left.props, right.props, "{}", template.slug);
            }
            assert_eq!(without_prompts(&clean).unwrap(), None, "{}", template.slug);
        }
    }
    assert!(seen > 0, "no shipped document has a prompt");
}

/// Staff replace a prompt: the control goes away, or it stays and no longer shows a placeholder.
#[test]
fn text_that_staff_wrote_stays() {
    let mut seen = 0;
    for kind in TYPES {
        let case = Case::new(kind);
        let doc = case.built();
        let Some(words) = prompts(&case.document).into_iter().find(|words| texts(&doc).contains(words)) else { continue };
        seen += 1;
        for keep_control in [false, true] {
            let mut doc = doc.clone();
            let at = position(&doc, &words);
            let p = para(&mut doc, at);
            if keep_control {
                for object in &mut p.objects {
                    if let InlineObject::ControlStart { control } = object {
                        control.showing_placeholder = false;
                    }
                }
            } else {
                let tag =
                    p.objects.iter().find_map(|o| if let InlineObject::ControlStart { control } = o { Some(control.tag.clone()) } else { None });
                super::apply::remove_control(p, &tag.unwrap());
            }
            let file = craft_docx::write(&doc).unwrap();
            let out = without_prompts(&file).unwrap().unwrap_or(file);
            assert!(texts(&read(&out)).contains(&words), "{kind}");
        }
        // Text beside a prompt keeps the paragraph.
        let mut beside = doc.clone();
        let at = position(&beside, &words);
        let p = para(&mut beside, at);
        let end = p.text.len();
        p.insert_text(end, " Staff text", &Default::default()).unwrap();
        let out = read(&without_prompts(&craft_docx::write(&beside).unwrap()).unwrap().unwrap());
        assert!(texts(&out).contains(&" Staff text".to_owned()) && !texts(&out).contains(&words), "{kind}");
    }
    assert!(seen > 0);
}

/// Word needs a paragraph in each cell. A prompt that the page cannot take out stops the export.
#[test]
fn a_prompt_in_a_table_goes_and_one_out_of_reach_is_refused() {
    let case = Case::new("affidavit");
    let doc = case.built();
    let words = prompts(&case.document).into_iter().find(|words| texts(&doc).contains(words)).unwrap();
    let at = position(&doc, &words);
    let table = doc.body.iter().position(|b| matches!(&**b, Block::Table(_))).unwrap();

    let mut moved = doc.clone();
    let prompt = moved.body.remove(at);
    let table = if at < table { table - 1 } else { table };
    if let Block::Table(t) = Arc::make_mut(&mut moved.body[table]) {
        t.rows[0].cells[0] = Cell { blocks: vec![prompt.clone()], ..t.rows[0].cells[0].clone() };
    }
    let out = read(&without_prompts(&craft_docx::write(&moved).unwrap()).unwrap().unwrap());
    let Block::Table(t) = &*out.body[table] else { panic!("the table moved") };
    assert_eq!(t.rows[0].cells[0].blocks.len(), 1);
    assert!(!texts(&out).contains(&words));

    // The control ends in the next paragraph.
    let mut split = doc;
    let mut second = para(&mut split, at).clone();
    let end = second.text.len() - '\u{fffc}'.len_utf8();
    para(&mut split, at).delete(end, end + '\u{fffc}'.len_utf8()).unwrap();
    second.delete(0, end).unwrap();
    split.body.insert(at + 1, Arc::new(Block::Para(second)));
    let file = craft_docx::write(&split).unwrap();
    assert_eq!(without_prompts(&file).unwrap_err().code, "prompt_left");
}
