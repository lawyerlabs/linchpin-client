//! Builds one example of each document that ships, with synthetic values.

use std::path::Path;

use linchpin_draft_contract::{Contract, FieldType, Release};
use linchpin_draft_document::{Input, build, default_blocks};
use serde_json::{Value, json};

use crate::{controls, json, paragraphs, read, text};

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
        let values = contract.resolve(&document.template, &proceeding, &details.collect(), &default_blocks(document)).unwrap();
        assert!(values.missing.is_empty(), "{slug}: {:?}", values.missing);
        let docx = build(&Input { contract: &contract, document, values: &values }).unwrap();
        std::fs::write(Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{slug}.docx")), &docx).unwrap();

        let word = read(&docx);
        let all: String = paragraphs(&word.body).iter().map(|p| text(p) + "\n").collect();
        assert!(!all.contains("{{") && !all.contains("}}"), "{slug} shows a raw field");
        assert!(all.contains(&document.template.title), "{slug} has its title");
        assert!(!controls(&word).is_empty(), "{slug} has the controls that Apply needs");
    }
}
