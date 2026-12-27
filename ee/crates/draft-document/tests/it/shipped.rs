//! Builds one example of each document that ships, with synthetic values.

use std::collections::BTreeSet;
use std::path::Path;

use linchpin_draft_contract::{Contract, FieldType, Include, Release};
use linchpin_draft_document::{Input, apply, build, default_blocks};
use serde_json::{Value, json};

use crate::{controls, json, para, paragraphs, position, read, text};

/// The examples stay in the `tmp` folder of the Cargo target directory, for a person to examine.
#[test]
fn each_shipped_document_builds_with_every_value() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../linchpin/contracts/draft/release");
    let contract = Contract::load().unwrap();
    let release = Release::read(&contract, &std::fs::read(root.join("release.json")).unwrap(), |p| std::fs::read(root.join(p)).ok()).unwrap();
    assert!(release.offered().count() > 0);
    for document in release.offered() {
        let slug = &document.template.slug;
        let mut proceeding = json("proceeding.json").as_object().unwrap().clone();
        if let Some(kind) = document.template.shared.fixed.get("proceeding_type") {
            proceeding.insert("proceeding_type".into(), json!(kind));
        }
        if document.template.document_type == "statement_of_defence" {
            proceeding.insert("lawyer_for".into(), json!({"side": "second"}));
            proceeding.insert("other_lawyers".into(), json!([{"name": "Other Lawyer", "address": "2 Test Street", "acts_for": {"side": "first"}}]));
        }
        let details = document.template.own_fields().map(|f| {
            let value: Value = match f.kind {
                FieldType::Choice => json!(f.options[0].id),
                FieldType::Party => json!({"side": "first"}),
                FieldType::Date => json!("2027-01-05"),
                FieldType::Time => json!("10:00"),
                FieldType::Money | FieldType::Number => json!("1000"),
                _ if f.key.ends_with("_email") => json!("service@example.invalid"),
                _ => json!(format!("Synthetic {}", f.key.replace('_', " "))),
            };
            (f.key.clone(), value)
        });
        let mut details = details.collect();
        let values = contract.resolve(&document.template, &proceeding, &details, &default_blocks(document)).unwrap();
        assert!(values.missing.is_empty(), "{slug}: {:?}", values.missing);
        let docx = build(&Input { contract: &contract, document, values: &values }).unwrap();
        std::fs::write(Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{slug}.docx")), &docx).unwrap();

        let word = read(&docx);
        let all: String = paragraphs(&word.body).iter().map(|p| text(p) + "\n").collect();
        assert!(!all.contains("{{") && !all.contains("}}"), "{slug} shows a raw field");
        assert!(all.contains(&document.template.title), "{slug} has its title");
        assert!(!controls(&word).is_empty(), "{slug} has the controls that Apply needs");

        if document.template.document_type == "notice_of_motion" {
            details.insert("moving_party".into(), json!({"side": "second"}));
            let new = contract.resolve(&document.template, &proceeding, &details, &default_blocks(document)).unwrap();
            assert_ne!(values.text["moving_party"], new.text["moving_party"]);
            let saved = Input { contract: &contract, document, values: &values };
            let after = read(&apply(&docx, &saved, &new).unwrap().docx);
            assert_eq!(crate::tagged(&after, "field:moving_party"), [new.text["moving_party"].clone()]);
            let mut damaged = word.clone();
            let at = position(&damaged, &values.text["moving_party"]);
            super::apply::remove_control(para(&mut damaged, at), "field:moving_party");
            let err = apply(&craft_docx::write(&damaged).unwrap(), &saved, &new).unwrap_err();
            let opening = document.template.blocks.iter().find(|b| b.fields().any(|key| key == "moving_party")).unwrap();
            assert_eq!((err.code, err.at.as_str()), ("block_changed", opening.slug.as_str()));
        }
    }
}

/// A save that changes nothing must not stop Apply, or keep a paragraph that staff take out.
#[test]
fn a_save_without_a_change_does_not_affect_apply() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../linchpin/contracts/draft/release");
    let contract = Contract::load().unwrap();
    let release = Release::read(&contract, &std::fs::read(root.join("release.json")).unwrap(), |p| std::fs::read(root.join(p)).ok()).unwrap();
    let texts = |docx: &[u8]| paragraphs(&read(docx).body).iter().map(text).collect::<Vec<_>>();
    let mut seen = BTreeSet::new();
    let mut taken_out = 0;
    for document in release.offered() {
        let template = &document.template;
        let choices: BTreeSet<String> =
            template.blocks.iter().filter(|b| matches!(b.include, Include::Suggested | Include::Optional)).map(|b| b.slug.clone()).collect();
        // Each pair of answers occurs together, so each conditional block is in one of the files.
        for (first, step) in (0..4).flat_map(|n| (0..4).map(move |step| (n, step))) {
            let (mut answer, filled) = (first, step % 2 == 0);
            let mut proceeding = json("proceeding.json").as_object().unwrap().clone();
            if let Some(kind) = template.shared.fixed.get("proceeding_type") {
                proceeding.insert("proceeding_type".into(), json!(kind));
            }
            if template.document_type == "statement_of_defence" {
                proceeding.remove("lawyer_for");
                proceeding.remove("other_lawyers");
            }
            let details = template
                .own_fields()
                .filter_map(|f| match f.kind {
                    FieldType::Choice => {
                        let option = &f.options[answer % f.options.len()];
                        answer += step;
                        Some((f.key.clone(), json!(option.id)))
                    }
                    FieldType::Text | FieldType::Lines if filled && !f.key.ends_with("_email") => Some((f.key.clone(), json!("Synthetic & é"))),
                    _ => None,
                })
                .collect();
            let resolve = |kept: &BTreeSet<String>| contract.resolve(template, &proceeding, &details, kept).unwrap();
            let values = resolve(&choices);
            seen.extend(values.blocks.iter().cloned());
            let saved = Input { contract: &contract, document, values: &values };
            let docx = build(&saved).unwrap();
            let plain = craft_docx::write(&read(&docx)).unwrap();
            let word = craft_docx::write(&super::apply::word_save(&docx)).unwrap();
            for file in [&plain, &word] {
                assert_eq!(texts(&apply(file, &saved, &values).unwrap().docx), texts(&docx), "{}", template.slug);
                for choice in choices.iter().filter(|_| (first, step) == (0, 0)) {
                    let mut kept = choices.clone();
                    kept.remove(choice);
                    let new = resolve(&kept);
                    let want = texts(&build(&Input { values: &new, ..saved }).unwrap());
                    assert_eq!(texts(&apply(file, &saved, &new).unwrap().docx), want, "{choice}");
                    taken_out += 1;
                }
            }
        }
        for block in &template.blocks {
            assert!(seen.contains(&block.slug), "{} was not tested", block.slug);
        }
    }
    assert!(taken_out > 0);
}
