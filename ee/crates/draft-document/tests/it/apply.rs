use std::sync::Arc;

use craft_wordmodel::control::ControlKind;
use craft_wordmodel::props::CharProps;
use craft_wordmodel::{Block, Comment, ContentControl, Document as Word, InlineObject, Paragraph, PartKind, Revision, RevisionKind};
use linchpin_draft_document::{Refused, apply, build};
use serde_json::json;

use crate::{Case, TYPES, controls, labels, para, paragraphs, position, read, tagged, text};

fn changed(case: &Case) -> Case {
    let mut new = Case::new(&case.document.template.document_type);
    // The saved name of the party is in the old list.
    new.details.entry("moving_party").and_modify(|v| *v = json!({"side": "second"}));
    new.proceeding.insert("second_parties".into(), json!(["Renamed É & <Co>", "Added Synthetic Party"]));
    new.proceeding.insert("court_file_number".into(), json!("SYN-9999"));
    new.proceeding.insert("lawyer_address".into(), json!("77 Changed Street\nOttawa"));
    new.proceeding.remove("other_lawyers");
    new
}

/// Apply the values of `new` to `doc`, which was built from `case`.
fn run(case: &Case, new: &Case, doc: &Word) -> Result<Word, Refused> {
    let docx = craft_docx::write(doc).unwrap();
    apply(&docx, &case.input(&case.values()), &new.values()).map(|b| read(&b))
}

/// Top-level blocks that are not in a layout part, after one save.
fn outside_parts(doc: &Word) -> Vec<Block> {
    let doc = read(&craft_docx::write(doc).unwrap());
    let (mut out, mut open) = (Vec::new(), Vec::new());
    for b in &doc.body {
        let mut inside = open.iter().any(|p| *p);
        if let Block::Para(p) = &**b {
            for o in &p.objects {
                match o {
                    InlineObject::ControlStart { control } => open.push(control.tag.starts_with("part:")),
                    InlineObject::ControlEnd => drop(open.pop()),
                    _ => {}
                }
                inside |= open.iter().any(|p| *p);
            }
        }
        if !inside {
            out.push((**b).clone());
        }
    }
    out
}

fn staff_paragraph(words: &str) -> Arc<Block> {
    let mut p = Paragraph::with_text(words, CharProps { italic: Some(true), ..Default::default() });
    p.props.space_after = Some(17.0);
    Arc::new(Block::Para(p))
}

#[test]
fn changed_values_reach_every_field_and_staff_text_stays() {
    for kind in TYPES {
        let case = Case::new(kind);
        let new = changed(&case);
        let mut doc = case.built();
        // Staff text goes after the heading part, so between two parts.
        let at = (0..doc.body.len()).find(|i| matches!(&*doc.body[*i], Block::Para(p) if p.objects.iter().any(|o| matches!(o, InlineObject::ControlStart { control } if !control.tag.starts_with("part:") && !control.tag.starts_with("field:"))))).unwrap();
        doc.body.insert(at, staff_paragraph("STAFF WORDS é"));
        let before = outside_parts(&doc);
        let after = run(&case, &new, &doc).unwrap();
        let values = new.values();
        for (c, found) in controls(&after) {
            if let Some(key) = c.tag.strip_prefix("field:") {
                assert_eq!(found, values.text[key], "{kind}: {key}");
            }
        }
        let rest = outside_parts(&after);
        assert_eq!(before.len(), rest.len(), "{kind}");
        for (a, b) in before.iter().zip(&rest) {
            // A block without a changed field is identical, with its formatting.
            let has_field = format!("{a:?}").contains("field:");
            assert!(has_field || a == b, "{kind}: a block of staff text changed");
        }
        assert_eq!(rest.iter().filter(|b| matches!(b, Block::Para(p) if text(p) == "STAFF WORDS é")).count(), 1);
        let all = controls(&after);
        let ids: std::collections::BTreeSet<_> = all.iter().map(|(c, _)| c.id).collect();
        assert_eq!(ids.len(), all.len(), "{kind}: ids are unique");
    }
}

#[test]
fn applying_the_result_again_changes_nothing() {
    for kind in TYPES {
        let case = Case::new(kind);
        let new = changed(&case);
        let one = apply(&build(&case.input(&case.values())).unwrap(), &case.input(&case.values()), &new.values()).unwrap();
        let two = apply(&one, &new.input(&new.values()), &new.values()).unwrap();
        assert_eq!(outside_parts(&read(&one)), outside_parts(&read(&two)), "{kind}");
        let texts = |b: &[u8]| controls(&read(b)).into_iter().map(|(c, t)| (c.tag, t)).collect::<Vec<_>>();
        assert_eq!(texts(&one), texts(&two), "{kind}");
        // The result has the parts and fields that a new document has.
        assert_eq!(texts(&two), texts(&build(&new.input(&new.values())).unwrap()), "{kind}");
    }
}

#[test]
fn a_changed_or_missing_part_is_refused() {
    let case = Case::new("affidavit");
    let new = changed(&case);
    let refused = |doc: &Word| run(&case, &new, doc).map(drop).map_err(|e| (e.code, e.at)).unwrap_err();
    let good = case.built();

    for part in ["court_heading", "jurat", "backsheet"] {
        let tag = format!("part:{part}");
        let start = good
            .body
            .iter()
            .position(|b| matches!(&**b, Block::Para(p) if p.objects.iter().any(|o| matches!(o, InlineObject::ControlStart { control } if control.tag == tag))))
            .unwrap();
        // Text that the editor moved into the part.
        let mut doc = good.clone();
        let p = para(&mut doc, start);
        let end = p.len();
        p.insert_text(end, "STAFF WORDS", &CharProps::default()).unwrap();
        assert_eq!(refused(&doc), ("part_changed", part.to_string()));

        // The control is gone, but its text is still there.
        let mut doc = good.clone();
        for i in 0..doc.body.len() {
            if let Block::Para(p) = Arc::make_mut(&mut doc.body[i]) {
                p.objects.iter_mut().for_each(|o| {
                    if let InlineObject::ControlStart { control } = o
                        && control.tag == tag
                    {
                        control.tag.clear();
                    }
                });
            }
        }
        assert_eq!(refused(&doc), ("part_missing", part.to_string()));
    }

    // The same part twice.
    let mut doc = good.clone();
    let copy: Vec<_> = doc.body[..position(&doc, "AFFIDAVIT") + 1].to_vec();
    doc.body.splice(0..0, copy);
    assert_eq!(refused(&doc).0, "part_repeated");

    // A row that staff added to a table in a part.
    let mut doc = good.clone();
    let table = doc.body.iter().position(|b| matches!(&**b, Block::Table(_))).unwrap();
    if let Block::Table(t) = Arc::make_mut(&mut doc.body[table]) {
        let row = t.rows[0].clone();
        t.rows.push(row);
    }
    assert_eq!(refused(&doc), ("part_changed", "court_heading".to_string()));
}

#[test]
fn prescribed_wording_must_be_there_once_and_unchanged() {
    let case = Case::new("affidavit");
    let new = changed(&case);
    let refused = |doc: &Word| run(&case, &new, doc).map(drop).map_err(|e| (e.code, e.at)).unwrap_err();
    let good = case.built();
    let at = position(&good, "Synthetic Deponent");

    let mut doc = good.clone();
    let p = para(&mut doc, at);
    let words = p.text.find("[SYNTHETIC]").unwrap();
    p.insert_text(words, "not ", &CharProps::default()).unwrap();
    assert_eq!(refused(&doc), ("block_changed", "on-court-synthetic-affidavit-opening-connected".into()));

    let mut doc = good.clone();
    doc.body.remove(at);
    assert_eq!(refused(&doc), ("block_missing", "on-court-synthetic-affidavit-opening-connected".into()));

    let mut doc = good.clone();
    let copy = doc.body[at].clone();
    doc.body.insert(at, copy);
    assert_eq!(refused(&doc), ("block_repeated", "on-court-synthetic-affidavit-opening-connected".into()));
}

#[test]
fn a_field_in_staff_text_can_be_deleted_or_repeated_but_not_changed() {
    let case = Case::new("affidavit");
    let mut new = changed(&case);
    new.details.insert("source_name".into(), json!("a new position"));
    let good = case.built();
    let at = position(&good, "Synthetic Source");

    let mut doc = good.clone();
    doc.body.remove(at);
    assert!(tagged(&run(&case, &new, &doc).unwrap(), "field:source_name").is_empty(), "staff can delete their paragraph");

    let mut doc = good.clone();
    let copy = doc.body[at].clone();
    doc.body.insert(at, copy);
    assert_eq!(tagged(&run(&case, &new, &doc).unwrap(), "field:source_name"), ["a new position", "a new position"]);

    let mut doc = good.clone();
    let p = para(&mut doc, at);
    let inside = p.text.find("Synthetic Source").unwrap() + 3;
    p.insert_text(inside, " other", &CharProps::default()).unwrap();
    let e = run(&case, &new, &doc).map(drop).unwrap_err();
    assert_eq!((e.code, e.at.as_str()), ("field_changed", "source_name"));

    // A field that is not in this template.
    let mut doc = good.clone();
    let mut p = Paragraph::new();
    let mut control = ContentControl::new(ControlKind::Text { multi_line: false });
    control.tag = "field:amount_claimed".into();
    p.push_object(InlineObject::ControlStart { control: Box::new(control) }, &CharProps::default());
    p.push_object(InlineObject::ControlEnd, &CharProps::default());
    doc.body.insert(at, Arc::new(Block::Para(p)));
    assert_eq!(run(&case, &new, &doc).map(drop).unwrap_err().code, "unknown_tag");
}

#[test]
fn staff_controls_prompts_and_formatting_are_kept() {
    let case = Case::new("affidavit");
    let new = changed(&case);
    let mut doc = case.built();
    let at = position(&doc, "Synthetic Source");
    // A control that staff added in Word, without a Draft tag.
    let mut p = Paragraph::new();
    let mut control = ContentControl::new(ControlKind::RichText);
    control.tag = "client note".into();
    p.push_object(InlineObject::ControlStart { control: Box::new(control) }, &CharProps::default());
    p.push_text("own control", &CharProps::default());
    p.push_object(InlineObject::ControlEnd, &CharProps::default());
    doc.body.insert(at, Arc::new(Block::Para(p)));
    // Bold on a field in staff text stays after its text changes.
    let mut new = new;
    new.details.insert("source_name".into(), json!("a longer new position"));
    let p = para(&mut doc, at + 1);
    let end = p.len();
    p.format(0, end, &|c| c.bold = Some(true)).unwrap();

    let after = run(&case, &new, &doc).unwrap();
    assert_eq!(tagged(&after, "client note"), ["own control"]);
    assert_eq!(controls(&after).iter().filter(|(c, _)| c.tag == "prompt:facts" && c.showing_placeholder).count(), 1);
    let p = paragraphs(&after.body).into_iter().find(|p| text(p).contains("a longer new position")).unwrap();
    let inside = p.text.find("longer").unwrap();
    assert_eq!(p.props_of_char(inside).bold, Some(true));
}

#[test]
fn other_files_are_refused() {
    let case = Case::new("affidavit");
    let values = case.values();
    for bytes in [&b""[..], b"PK\x03\x04 not a document", b"%PDF-1.7"] {
        assert_eq!(apply(bytes, &case.input(&values), &values).unwrap_err().code, "not_docx");
    }
    let other = Case::new("notice_of_motion");
    let docx = build(&other.input(&other.values())).unwrap();
    assert!(apply(&docx, &case.input(&values), &values).is_err());
}

/// Everything here would be lost, or would keep an old value, without an error.
#[test]
fn content_that_apply_would_lose_is_refused() {
    let case = Case::new("affidavit");
    let mut new = changed(&case);
    new.details.insert("source_name".into(), json!("a new position"));
    let refused = |doc: &Word| run(&case, &new, doc).map(drop).map_err(|e| (e.code, e.at)).unwrap_err();
    let good = case.built();
    let title = position(&good, "AFFIDAVIT");
    let staff = position(&good, "Synthetic Source");
    let comment = |doc: &mut Word| {
        let story = doc.add_part(PartKind::Comment, vec![Arc::new(Block::Para(Paragraph::with_text("a note", CharProps::default())))]);
        doc.comments.insert(1, Comment { author: "Synthetic".into(), part: story, ..Default::default() });
    };
    let deletion = |doc: &mut Word, at: usize| {
        doc.revisions.push(Revision::new(RevisionKind::Delete, "Synthetic", "2026-12-23T00:00:00Z"));
        let p = para(doc, at);
        let end = p.len();
        p.format(0, end, &|c| c.del = Some(0)).unwrap();
    };

    // A comment on a part.
    let mut doc = good.clone();
    comment(&mut doc);
    let p = para(&mut doc, title);
    p.insert_object(0, InlineObject::CommentStart { id: 1 }, &CharProps::default()).unwrap();
    p.push_object(InlineObject::CommentEnd { id: 1 }, &CharProps::default());
    assert_eq!(refused(&doc), ("part_changed", "court_heading".into()));

    // A tracked deletion in a part, and in prescribed wording.
    let mut doc = good.clone();
    deletion(&mut doc, title);
    assert_eq!(refused(&doc), ("part_changed", "court_heading".into()));
    let mut doc = good.clone();
    deletion(&mut doc, position(&good, "Synthetic Deponent"));
    assert_eq!(refused(&doc), ("block_changed", "on-court-synthetic-affidavit-opening-connected".into()));

    // A comment mark or a tracked deletion in a field that gets a new value.
    let mut doc = good.clone();
    comment(&mut doc);
    let p = para(&mut doc, staff);
    let inside = p.text.find("Synthetic Source").unwrap() + 3;
    p.insert_object(inside, InlineObject::CommentStart { id: 1 }, &CharProps::default()).unwrap();
    p.push_object(InlineObject::CommentEnd { id: 1 }, &CharProps::default());
    assert_eq!(refused(&doc), ("field_changed", "source_name".into()));
    let mut doc = good.clone();
    deletion(&mut doc, staff);
    assert_eq!(refused(&doc), ("field_changed", "source_name".into()));

    // A field copied to a header would keep the old value.
    let mut doc = good.clone();
    let copy = doc.body[staff].clone();
    let header = doc.add_part(PartKind::Header, vec![copy]);
    doc.last_section.headers.default = Some(header);
    assert_eq!(refused(&doc), ("field_moved", "file".into()));
}

#[test]
fn a_field_split_over_two_paragraphs_is_refused() {
    let mut case = Case::new("affidavit");
    case.details.insert("source_name".into(), json!("Synthetic Source"));
    let new = changed(&case);
    let mut doc = case.built();
    let at = position(&doc, "Synthetic Source");
    let p = para(&mut doc, at);
    let inside = p.text.find("Synthetic Source").unwrap() + 3;
    let rest = p.split_off(inside).unwrap();
    doc.body.insert(at + 1, Arc::new(Block::Para(rest)));
    // The saved value has a line break at the same place, so the text alone looks the same.
    let mut values = case.values();
    values.text.insert("source_name".into(), "Syn\nthetic Source".into());
    let e = apply(&craft_docx::write(&doc).unwrap(), &case.input(&values), &new.values()).unwrap_err();
    assert_eq!((e.code, e.at.as_str()), ("field_changed", "source_name"));
}

/// Word puts this hidden bookmark where a person last worked. It must not stop Apply.
#[test]
fn the_last_position_bookmark_is_not_a_change() {
    let case = Case::new("affidavit");
    let new = changed(&case);
    let mut doc = case.built();
    let at = position(&doc, "AFFIDAVIT");
    let p = para(&mut doc, at);
    p.push_object(InlineObject::BookmarkStart { name: "_GoBack".into() }, &CharProps::default());
    p.push_object(InlineObject::BookmarkEnd { name: "_GoBack".into() }, &CharProps::default());
    assert!(run(&case, &new, &doc).is_ok());
}

/// A motion that staff worked on: they replaced a prompt, and added a paragraph after it.
fn motion(method: &str) -> Case {
    let mut case = Case::new("notice_of_motion");
    case.details.insert("hearing_method".into(), json!(method));
    case
}

fn words(doc: &Word) -> Vec<String> {
    paragraphs(&doc.body).iter().map(text).filter(|t| t.starts_with("[SYNTHETIC]") || t.starts_with("STAFF")).collect()
}

fn with_staff_text(doc: &Word) -> Word {
    let mut doc = doc.clone();
    let at = position(&doc, "State the relief sought.");
    let list = para(&mut doc, at).props.numbering;
    for (i, words) in ["STAFF ONE", "STAFF TWO"].into_iter().enumerate() {
        let mut p = Paragraph::with_text(words, CharProps::default());
        p.props.numbering = list;
        doc.body.insert(at + 1 + i, Arc::new(Block::Para(p)));
    }
    doc.body.remove(at);
    doc
}

#[test]
fn a_changed_answer_changes_the_blocks_and_keeps_staff_text() {
    let (video, person, writing) = (motion("video"), motion("in_person"), motion("writing"));
    let doc = with_staff_text(&video.built());
    let after = run(&video, &person, &doc).unwrap();
    let whole = format!("{after:?}");
    assert!(!whole.contains("video.example") && !whole.contains("video_details"), "the old value is not in the file");
    assert_eq!(tagged(&after, "field:courthouse_address"), ["9 Test Avenue\nToronto"]);

    // A numbered block joins the list at its place, after the staff text.
    let after = run(&person, &writing, &after).unwrap();
    assert_eq!(
        words(&after),
        [
            "[SYNTHETIC] The Defendant Synthetic Defendant Ltd. will make a motion on January 5, 2027 at 10:00 a.m..",
            "[SYNTHETIC] METHOD OF HEARING",
            "[SYNTHETIC] In writing, on consent.",
            "[SYNTHETIC] THE MOTION IS FOR",
            "STAFF ONE",
            "STAFF TWO",
            "[SYNTHETIC] The costs of this motion;",
            "[SYNTHETIC] A decision in writing;",
            "[SYNTHETIC] THE EVIDENCE IS",
            "[SYNTHETIC] The affidavit of Synthetic Deponent;",
        ]
    );
    let numbers: Vec<String> = labels(&after).into_iter().map(|(l, _)| l).collect();
    assert_eq!(numbers, ["(a)", "(b)", "(c)", "(d)", "(a)"]);

    // Back to the first answer: the same file text as before.
    let back = run(&writing, &video, &after).unwrap();
    assert_eq!(words(&back), words(&doc));
    let ids: std::collections::BTreeSet<_> = controls(&back).iter().map(|(c, _)| c.id).collect();
    assert_eq!(ids.len(), controls(&back).len());
}

#[test]
fn each_answer_gives_the_file_that_a_new_document_has() {
    let methods = ["video", "in_person", "writing"];
    for from in methods {
        for to in methods {
            let (old, new) = (motion(from), motion(to));
            let after = run(&old, &new, &old.built()).unwrap();
            assert_eq!((words(&after), labels(&after)), (words(&new.built()), labels(&new.built())), "{from} to {to}");
        }
    }
}

#[test]
fn staff_can_add_and_take_out_a_suggested_paragraph() {
    let case = Case::new("notice_of_motion");
    let mut new = Case::new("notice_of_motion");
    new.kept.remove(&new.slug("affidavit"));
    new.kept.insert(new.slug("pleadings"));
    let after = run(&case, &new, &with_staff_text(&case.built())).unwrap();
    assert!(tagged(&after, "field:affidavit_deponent").is_empty());
    assert_eq!(labels(&after).last().unwrap(), &("(a)".to_string(), "[SYNTHETIC] The pleadings;".to_string()));

    // The only paragraph of its section comes back, also with its number.
    let mut none = Case::new("notice_of_motion");
    none.kept.remove(&none.slug("affidavit"));
    let empty = run(&case, &none, &case.built()).unwrap();
    let again = run(&none, &case, &empty).unwrap();
    assert_eq!((words(&again), labels(&again)), (words(&case.built()), labels(&case.built())));

    // Staff already deleted the paragraph in the document.
    let mut doc = case.built();
    let at = position(&doc, "The affidavit of");
    doc.body.remove(at);
    assert!(run(&case, &none, &doc).is_ok());
}

#[test]
fn a_paragraph_that_staff_changed_is_not_removed() {
    let case = Case::new("notice_of_motion");
    let mut new = Case::new("notice_of_motion");
    new.kept.remove(&new.slug("costs"));
    let mut doc = case.built();
    let at = position(&doc, "The costs of this motion;");
    para(&mut doc, at).insert_text(0, "STAFF ", &CharProps::default()).unwrap();
    assert!(words(&run(&case, &new, &doc).unwrap()).contains(&"STAFF [SYNTHETIC] The costs of this motion;".to_string()));

    // It still has a field that does not apply any more, so its value would stay.
    new.kept.remove(&new.slug("affidavit"));
    let at = position(&doc, "The affidavit of");
    para(&mut doc, at).insert_text(0, "STAFF ", &CharProps::default()).unwrap();
    let e = run(&case, &new, &doc).map(drop).unwrap_err();
    assert_eq!((e.code, e.at.as_str()), ("field_not_used", "affidavit_deponent"));

    // A comment would go with the paragraph.
    let mut doc = case.built();
    let story = doc.add_part(PartKind::Comment, vec![Arc::new(Block::Para(Paragraph::with_text("a note", CharProps::default())))]);
    doc.comments.insert(1, Comment { author: "Synthetic".into(), part: story, ..Default::default() });
    let at = position(&doc, "The costs of this motion;");
    let p = para(&mut doc, at);
    p.insert_object(0, InlineObject::CommentStart { id: 1 }, &CharProps::default()).unwrap();
    p.push_object(InlineObject::CommentEnd { id: 1 }, &CharProps::default());
    let e = run(&case, &new, &doc).map(drop).unwrap_err();
    assert_eq!((e.code, e.at), ("block_changed", case.slug("costs")));
}
