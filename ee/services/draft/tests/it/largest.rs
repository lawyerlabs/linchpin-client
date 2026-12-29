//! The largest form that the contract accepts, through the store and the Apply program.
use super::*;
use linchpin_draft_contract::{Contract, Field, Format};
use linchpin_draft_service::records::{MAX_VALUES_BYTES, values_bytes};
use serde_json::json;

/// Text of exactly `length` characters without a space: right-to-left letters, accents and markup.
fn long_word(length: usize, mark: &str) -> String {
    mark.chars().chain("שרכהاختبارé<b>&amp;\"'法".chars().cycle()).take(length).collect()
}

fn largest(f: &Field, mark: &str) -> Value {
    let length = f.max_chars.unwrap_or(0);
    match (f.kind, f.format) {
        (_, Some(Format::Email)) => json!(format!("{}@example.invalid", "x".repeat(length - "@example.invalid".len()))),
        (_, Some(Format::Phone)) => json!("416-555-0100"),
        (_, Some(Format::LsoNumber)) => json!("12345A"),
        (FieldType::Names, _) => (0..f.max_items.unwrap()).map(|n| json!(long_word(length, &format!("{mark}{n}-")))).collect(),
        (FieldType::Records, _) => (0..f.max_items.unwrap())
            .map(|n| Value::Object(f.columns.iter().map(|c| (c.key.clone(), largest(c, &format!("{mark}{n}-")))).collect()))
            .collect(),
        (FieldType::Lines, _) => {
            let lines = f.max_lines.unwrap();
            // The line breaks count as characters.
            let line = long_word((length - lines + 1) / lines, mark);
            json!(vec![line; lines].join("\n"))
        }
        (FieldType::Choice, _) => json!(f.options[0].id),
        (FieldType::Party, _) => json!({"side": "first"}),
        (FieldType::Date, _) => json!("2027-09-30"),
        (FieldType::Time, _) => json!("10:00"),
        (FieldType::Number | FieldType::Money, _) => json!("999999999999.99"),
        (FieldType::Text, _) => json!(long_word(length, mark)),
    }
}

fn shown(docx: &[u8], tag: &str) -> Vec<String> {
    let xml = part(docx, "word/document.xml");
    // The builder writes a line break as an element.
    let plain = |xml: &str| {
        let mut out = String::new();
        for piece in xml.split('<').skip(1) {
            let (name, text) = piece.split_once('>').unwrap();
            match name.split(' ').next().unwrap() {
                "w:br/" | "w:br" => out.push('\n'),
                "w:t" => out += text,
                _ => {}
            }
        }
        out.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
    };
    xml.split(&format!("<w:tag w:val=\"{tag}\"")).skip(1).map(|rest| plain(rest.split("</w:sdt>").next().unwrap())).collect()
}

fn part(docx: &[u8], name: &str) -> String {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(docx)).unwrap();
    let mut out = String::new();
    std::io::Read::read_to_string(&mut archive.by_name(name).unwrap(), &mut out).unwrap();
    out
}

#[test]
fn the_largest_form_of_each_document_is_built_and_applied() {
    let contract = Contract::load().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let release = store.release().clone();
    assert_eq!(release.offered().count(), 6);
    for document in release.offered() {
        let template = &document.template;
        let mut proceeding: Values = contract.proceeding_fields().map(|f| (f.key.clone(), largest(f, "a"))).collect();
        if let Some(kind) = template.shared.fixed.get("proceeding_type") {
            proceeding.insert("proceeding_type".into(), json!(kind));
        }
        if template.document_type == "statement_of_defence" {
            proceeding.insert("lawyer_for".into(), json!({"side": "second"}));
        }
        let details: Values = template.own_fields().map(|f| (f.key.clone(), largest(f, "d"))).collect();
        let kept = kept_for(document);
        let values = contract.resolve(template, &proceeding, &details, &kept).unwrap();
        assert!(values.missing.is_empty(), "{}: {:?}", template.slug, values.missing);
        let sent = ContentValues { proceeding: proceeding.clone(), details: details.clone(), kept: kept.clone(), sources: vec![] };
        assert!(values_bytes(&sent).unwrap().len() < MAX_VALUES_BYTES);

        let saved = store.create_proceeding(&pid(OWNER), &pid(PERSON), proceeding.clone()).unwrap();
        let id = store.create_draft(&pid(OWNER), &pid(PERSON), Some(&saved), &template.slug, details.clone(), kept.clone()).unwrap();
        let made = store.read_draft(&pid(PERSON), &id).unwrap();
        assert!(check_docx(&made.docx).is_ok());
        let names = shown(&made.docx, "field:second_parties");
        assert!(names.len() >= 2 && names.iter().all(|t| *t == values.text["second_parties"]), "{}: each name is exact", template.slug);

        // Apply changes every name to another one of the same length.
        proceeding.insert("second_parties".into(), largest(contract.shared("second_parties").unwrap(), "b"));
        let new = contract.resolve(template, &proceeding, &details, &kept).unwrap();
        assert_eq!(store.apply_draft(&pid(PERSON), &id, 1, proceeding, details, kept), Ok(2), "{}", template.slug);
        let after = store.read_draft(&pid(PERSON), &id).unwrap().docx;
        assert!(shown(&after, "field:second_parties").iter().all(|t| *t == new.text["second_parties"]), "{}", template.slug);
    }
}
