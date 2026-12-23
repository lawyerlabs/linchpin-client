use std::collections::BTreeSet;

use craft_wordmodel::control::ControlLock;
use linchpin_draft_contract::{BLANK_LINE, BlockKind, Include, Piece};
use linchpin_draft_document::build;
use serde_json::json;

use crate::{Case, TYPES, controls, labels, paragraphs, read, tagged, text};

#[test]
fn each_document_is_in_canadian_english() {
    for kind in TYPES {
        let doc = Case::new(kind).built();
        assert_eq!(doc.styles.default_chr.lang.as_deref(), Some("en-CA"), "{kind}");
        let own: Vec<String> = paragraphs(&doc.body).iter().flat_map(|p| p.runs.iter().filter_map(|r| r.props.lang.clone())).collect();
        assert!(own.is_empty(), "{kind}: no text has its own language: {own:?}");
    }
}

#[test]
fn each_document_has_its_parts_blocks_and_fields_in_order() {
    for kind in TYPES {
        let case = Case::new(kind);
        let values = case.values();
        let doc = case.built();
        let all = controls(&doc);

        let parts: Vec<&str> = all.iter().filter_map(|(c, _)| c.tag.strip_prefix("part:")).collect();
        let expected: Vec<&String> = case.document.template.built_parts().collect();
        assert_eq!(parts, expected, "{kind}");

        let blocks: Vec<&str> = all.iter().map(|(c, _)| c.tag.as_str()).filter(|t| t.starts_with("fixed:") || t.starts_with("prompt:")).collect();
        let present = || case.document.template.blocks.iter().filter(|b| values.blocks.contains(&b.slug));
        let tags: Vec<&str> = present().filter_map(|b| b.tag.as_deref()).collect();
        assert_eq!(blocks, tags, "{kind}");

        let mut shown = BTreeSet::new();
        for (c, found) in &all {
            if let Some(key) = c.tag.strip_prefix("field:") {
                assert_eq!(found, &values.text[key], "{kind}: {key}");
                shown.insert(key.to_string());
            } else {
                assert!(["part:", "fixed:", "prompt:"].iter().any(|p| c.tag.starts_with(p)), "{kind}: a control without a known tag");
            }
        }
        // Each field of the content and of each part is a field in the file.
        let mut required: BTreeSet<String> = present().flat_map(|b| b.fields()).map(String::from).collect();
        for part in expected {
            required.extend(case.contract.part(part).unwrap().version(1).unwrap().fields.iter().cloned());
        }
        required.retain(|k| !(k == "application_under" && values.text[k].is_empty()));
        assert_eq!(shown, required, "{kind}");

        let ids: BTreeSet<i64> = all.iter().map(|(c, _)| c.id.expect("each control has an id")).collect();
        assert_eq!(ids.len(), all.len(), "{kind}: ids are unique");
        assert!(ids.iter().all(|id| *id > 0));
    }
}

#[test]
fn locks_follow_the_contract() {
    for kind in TYPES {
        let case = Case::new(kind);
        let doc = case.built();
        let mut inside: Vec<(String, ControlLock)> = Vec::new();
        for p in paragraphs(&doc.body) {
            for o in &p.objects {
                match o {
                    craft_wordmodel::InlineObject::ControlStart { control } => {
                        let locked = inside.iter().any(|(_, l)| *l == ControlLock::SdtContentLocked);
                        let expected = match control.tag.split_once(':').unwrap().0 {
                            "prompt" => ControlLock::Unlocked,
                            "field" if !locked => ControlLock::ContentLocked,
                            _ => ControlLock::SdtContentLocked,
                        };
                        assert_eq!(control.lock, expected, "{kind}: {}", control.tag);
                        inside.push((control.tag.clone(), control.lock));
                    }
                    craft_wordmodel::InlineObject::ControlEnd => drop(inside.pop()),
                    _ => {}
                }
            }
        }
    }
}

#[test]
fn a_prompt_is_a_placeholder_and_never_document_text() {
    for kind in TYPES {
        let mut case = Case::new(kind);
        case.kept.extend(
            case.document.template.blocks.iter().filter(|b| b.kind == BlockKind::Prompt && b.include == Include::Optional).map(|b| b.slug.clone()),
        );
        let doc = case.built();
        for b in case.document.template.blocks.iter().filter(|b| b.kind == BlockKind::Prompt) {
            let [Piece::Text(words)] = &b.text[..] else { panic!() };
            let (c, _) = controls(&doc).into_iter().find(|(c, _)| Some(&c.tag) == b.tag.as_ref()).unwrap();
            assert!(c.showing_placeholder && c.temporary && !c.block, "{}", b.slug);
            assert_eq!(&c.placeholder_text, words, "{}", b.slug);
        }
    }
}

#[test]
fn word_writes_the_numbers_and_headings_have_styles() {
    for kind in TYPES {
        let case = Case::new(kind);
        let (doc, values) = (case.built(), case.values());
        for b in case.document.template.blocks.iter().filter(|b| b.kind != BlockKind::Prompt && values.blocks.contains(&b.slug)) {
            let words = |p: &Piece| match p {
                Piece::Text(t) => t.clone(),
                Piece::Field(k) => values.text[k].clone(),
            };
            let whole: String = b.text.iter().map(words).collect();
            let p = paragraphs(&doc.body).into_iter().find(|p| text(p) == whole).unwrap_or_else(|| panic!("{}", b.slug));
            assert_eq!(p.props.numbering.map(|n| n.level + 1), b.numbered.then_some(b.level), "{}", b.slug);
            if b.kind == BlockKind::Heading {
                assert_eq!(p.props.style, Some(format!("Heading{}", b.level)), "{}", b.slug);
            }
            assert_eq!(controls(&doc).iter().any(|(c, _)| b.tag.as_ref() == Some(&c.tag)), b.locked);
        }
    }
    let numbers = |kind| labels(&Case::new(kind).built()).into_iter().map(|(label, _)| label).collect::<Vec<_>>();
    assert_eq!(numbers("statement_of_claim"), ["1.", "(a)", "(b)", "2."], "one list for the whole document");
    assert_eq!(numbers("notice_of_motion"), ["(a)", "(b)", "(a)"], "a list for each heading");
}

#[test]
fn lawyer_for_prints_as_a_party() {
    let doc = Case::new("notice_of_motion").built();
    let all: String = paragraphs(&doc.body).iter().map(text).collect::<Vec<_>>().join("\n");
    assert!(all.contains("Lawyer for the Plaintiffs"), "{all}");
    assert!(all.contains("Lawyer for the Defendant Synthetic Defendant Ltd."), "{all}");
}

/// A document can end without a backsheet, and then has no landscape page.
#[test]
fn only_the_backsheet_turns_the_page() {
    let mut case = Case::new("notice_of_motion");
    case.document.template.layout_parts.pop();
    case.document.layout.remove("backsheet");
    let doc = case.built();
    assert!(!doc.last_section.landscape && paragraphs(&doc.body).iter().all(|p| p.section.is_none()));
}

#[test]
fn the_backsheet_is_the_only_landscape_section_and_has_three_columns() {
    for kind in TYPES {
        let case = Case::new(kind);
        let doc = case.built();
        let sections: Vec<bool> = paragraphs(&doc.body).iter().filter_map(|p| p.section.as_ref().map(|s| s.landscape)).collect();
        assert_eq!(sections, [false], "{kind}: one section before the backsheet");
        assert!(doc.last_section.landscape, "{kind}");
        let third = doc.body.iter().rev().find_map(|b| if let craft_wordmodel::Block::Table(t) = &**b { Some(t.clone()) } else { None }).unwrap();
        let cells: Vec<String> = third.rows[0].cells.iter().map(|c| paragraphs(&c.blocks).iter().map(text).collect::<Vec<_>>().join("\n")).collect();
        assert_eq!((cells.len(), cells[0].trim(), cells[1].trim()), (3, "", ""), "{kind}");
        let values = case.values();
        let title = &case.document.template.title;
        let order: Vec<usize> = ["court_name", "firm_name", "lawyer_name", "lawyer_email", "lawyer_for"]
            .iter()
            .map(|k| cells[2].find(&values.text[*k]).unwrap())
            .collect();
        assert!(order.is_sorted(), "{kind}: {}", cells[2]);
        let at = cells[2].find(title.as_str()).unwrap();
        assert!(order[0] < at && at < order[1], "{kind}: the title is between the court and the firm");
    }
}

#[test]
fn the_jurat_follows_the_oath_and_people_complete_the_rest() {
    let mut case = Case::new("affidavit");
    for (oath, word, other) in [("swear", "SWORN", "AFFIRMED"), ("affirm", "AFFIRMED", "SWORN")] {
        case.details.insert("oath".into(), json!(oath));
        let jurat = tagged(&case.built(), "part:jurat").remove(0);
        assert!(jurat.contains(word) && !jurat.contains(other), "{jurat}");
        assert!(jurat.matches("______").count() >= 4, "place, date and two signatures are blank lines: {jurat}");
    }
    // Without a choice, the jurat offers both words, as the official form does.
    case.details.remove("oath");
    let jurat = tagged(&case.built(), "part:jurat").remove(0);
    assert!(jurat.contains("SWORN") && jurat.contains("AFFIRMED"));
    let signature = tagged(&Case::new("notice_of_motion").built(), "part:signature_block").remove(0);
    assert!(signature.matches("______").count() >= 2, "date and signature are blank lines: {signature}");
}

#[test]
fn the_jurat_follows_the_way_the_oath_is_taken() {
    let mut case = Case::new("affidavit");
    let mut jurat = |method: Option<&str>| {
        match method {
            Some(m) => case.details.insert("oath_method".into(), json!(m)),
            None => case.details.remove("oath_method"),
        };
        tagged(&case.built(), "part:jurat").remove(0)
    };
    let person = jurat(Some("in_person"));
    let (same, other) = (jurat(Some("video_same_place")), jurat(Some("video_other_place")));
    assert_eq!(jurat(None), person);
    assert!(person.contains("in the Province of Ontario,") && !person.contains("O. Reg. 431/20"));
    for video in [&same, &other] {
        assert!(video.contains("AFFIRMED by ____") && video.contains("in accordance with O. Reg. 431/20,"), "{video}");
    }
    // In different places, the jurat has the place of each person.
    assert_eq!((same.matches("at the ____").count(), same.matches("of the ____").count()), (1, 0));
    assert_eq!((other.matches("at the ____").count(), other.matches("of the ____").count()), (1, 1));
}

#[test]
fn an_empty_draft_builds_with_empty_fields() {
    for kind in TYPES {
        let mut case = Case::new(kind);
        case.proceeding.clear();
        case.details.clear();
        let doc = case.built();
        let values = case.values();
        for (c, found) in controls(&doc) {
            if let Some(key) = c.tag.strip_prefix("field:") {
                assert_eq!(found, values.text[key], "{kind}: {key}");
                assert!(!c.showing_placeholder && c.placeholder_text.is_empty(), "{kind}: {key} shows a sample");
            }
        }
    }
}

#[test]
fn typed_characters_and_long_lists_stay_exact() {
    let mut case = Case::new("notice_of_motion");
    let mut names: Vec<String> = (1..50).map(|n| format!("Synthetic Party {n} & <Co> \"é\" 法")).collect();
    names.push("עברית العربية".into());
    case.proceeding.insert("second_parties".into(), json!(names));
    case.proceeding.insert("firm_name".into(), json!("x".repeat(200)));
    let values = case.values();
    let found = tagged(&case.built(), "field:second_parties");
    assert!(found.len() >= 2, "in the heading and on the backsheet");
    assert!(found.iter().all(|t| *t == values.text["second_parties"]));
}

#[test]
fn a_value_that_does_not_apply_is_not_in_the_file() {
    let mut case = Case::new("notice_of_motion");
    case.details.insert("hearing_method".into(), json!("in_person"));
    let file = build(&case.input(&case.values())).unwrap();
    let doc = read(&file);
    assert_eq!(tagged(&doc, "field:courthouse_address"), ["9 Test Avenue\nToronto"]);
    let whole = format!("{doc:?}");
    assert!(!whole.contains("video.example") && !whole.contains("video_details") && !whole.contains("consent"));

    // An optional field without a value is a line to complete by hand.
    case.details.remove("courthouse_address");
    assert_eq!(tagged(&case.built(), "field:courthouse_address"), [BLANK_LINE]);
}

#[test]
fn the_recorded_layout_must_fit_the_template() {
    let mut case = Case::new("affidavit");
    let values = case.values();
    for (layout, at) in [
        (vec![("court_heading", 1), ("jurat", 2), ("backsheet", 1)], "jurat"),
        (vec![("court_heading", 1), ("jurat", 1)], "backsheet"),
        (vec![("court_heading", 1), ("jurat", 1), ("signature_block", 1), ("backsheet", 1)], "signature_block"),
    ] {
        case.document.layout = layout.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        let refused = build(&case.input(&values)).unwrap_err();
        assert_eq!((refused.code, refused.at.as_str()), ("layout_version", at));
    }
}

#[test]
fn the_same_input_gives_the_same_file() {
    let case = Case::new("statement_of_claim");
    let values = case.values();
    assert!(build(&case.input(&values)).unwrap() == build(&case.input(&values)).unwrap());
}

#[test]
fn the_signature_block_stays_on_one_page() {
    let doc = Case::new("statement_of_claim").built();
    let all = paragraphs(&doc.body);
    let first = all.iter().position(|p| text(p).starts_with("Date: ")).unwrap();
    let last = first + all[first..].iter().position(|p| text(p).starts_with("Lawyer for the ")).unwrap();
    assert!(last > first + 5);
    assert!(all[first..last].iter().all(|p| p.props.keep_next == Some(true)));
    assert_ne!(all[last].props.keep_next, Some(true), "the list of other lawyers can go to the next page");
    assert_eq!(all[last + 1].props.keep_next, Some(true), "TO: stays with its list");
}
