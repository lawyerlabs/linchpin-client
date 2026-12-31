//! Filling a `firm-template/v1` package. Only the content of its field controls may change.

use std::collections::BTreeMap;
use std::io::{Cursor, Read as _, Write as _};
use std::path::PathBuf;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use linchpin_draft_contract::firm::{SIGNATURE_DOMAIN, TrustedKey};
use linchpin_draft_contract::{Contract, Refused, Values};
use linchpin_draft_document::firm::Package;
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

const STORIES: [&str; 3] = ["word/document.xml", "word/header1.xml", "word/footer1.xml"];

fn fixture(name: &str) -> Vec<u8> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../linchpin/contracts/draft/fixtures/firm-template");
    std::fs::read(dir.join(name)).unwrap()
}

fn entries(docx: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut archive = ZipArchive::new(Cursor::new(docx)).unwrap();
    (0..archive.len())
        .map(|i| {
            let mut entry = archive.by_index(i).unwrap();
            let name = entry.name().unwrap().into_owned();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            (name, bytes)
        })
        .collect()
}

fn part(docx: &[u8], name: &str) -> String {
    String::from_utf8(entries(docx).into_iter().find(|(n, _)| n == name).unwrap().1).unwrap()
}

/// Open the fixture after a change to its Word parts and manifest, signed again by this test.
fn changed(edit: impl Fn(&str, String) -> String, manifest_edit: impl FnOnce(&mut Value)) -> Result<Package, Refused> {
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in entries(&fixture("template.docx")) {
        let text = edit(&name, String::from_utf8(bytes).unwrap());
        out.start_file(name, SimpleFileOptions::default()).unwrap();
        out.write_all(text.as_bytes()).unwrap();
    }
    let docx = out.finish().unwrap().into_inner();
    let mut manifest: Value = serde_json::from_slice(&fixture("template.json")).unwrap();
    manifest["document"] = json!({"sha256": Sha256::digest(&docx).iter().map(|b| format!("{b:02x}")).collect::<String>(), "bytes": docx.len()});
    manifest_edit(&mut manifest);
    let manifest = serde_json::to_vec(&manifest).unwrap();
    let pair = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
    let signature = pair.sign(&[SIGNATURE_DOMAIN, &manifest].concat());
    let signature = serde_json::to_vec(&json!({"key_id": "t", "signature": URL_SAFE_NO_PAD.encode(signature)})).unwrap();
    let key = TrustedKey { id: "t".into(), key: pair.public_key().as_ref().try_into().unwrap() };
    Package::open(&manifest, &signature, &docx, &[key])
}

/// Change the first occurrence of `from` in one part.
fn replace(part: &'static str, from: &'static str, to: &'static str) -> impl Fn(&str, String) -> String {
    move |name, text| {
        if name != part {
            return text;
        }
        assert!(text.contains(from), "the fixture has {from}");
        text.replacen(from, to, 1)
    }
}

fn values() -> Values {
    let file: Value = serde_json::from_slice(&fixture("values.json")).unwrap();
    Contract::read_values(file["values"].to_string().as_bytes()).unwrap()
}

fn fixture_package() -> Package {
    let file: Value = serde_json::from_slice(&fixture("test-key.json")).unwrap();
    let key = URL_SAFE_NO_PAD.decode(file["public_key"].as_str().unwrap()).unwrap();
    let key = TrustedKey { id: "test-fixture".into(), key: key.try_into().unwrap() };
    Package::open(&fixture("template.json"), &fixture("signature.json"), &fixture("template.docx"), &[key]).unwrap()
}

/// The XML without the content of any content control.
fn outside_controls(xml: &str) -> String {
    let mut out = String::new();
    let mut rest = xml;
    while let Some((before, after)) = rest.split_once("<w:sdtContent>") {
        out.push_str(before);
        rest = after.split_once("</w:sdtContent>").unwrap().1;
    }
    out + rest
}

#[test]
fn filling_changes_the_content_of_field_controls_and_nothing_else() {
    let template = fixture("template.docx");
    let filled = fixture_package().fill(&values()).unwrap();
    assert_eq!(filled.missing, ["lawyer_name"]);

    let before: BTreeMap<_, _> = entries(&template).into_iter().collect();
    let after: BTreeMap<_, _> = entries(&filled.docx).into_iter().collect();
    assert_eq!(before.keys().collect::<Vec<_>>(), after.keys().collect::<Vec<_>>());
    for (name, bytes) in &before {
        if STORIES.contains(&name.as_str()) {
            let text = |b: &[u8]| outside_controls(std::str::from_utf8(b).unwrap());
            assert_eq!(text(bytes), text(&after[name]), "{name}");
        } else {
            assert_eq!(bytes, &after[name], "{name}");
        }
    }
}

#[test]
fn each_place_of_a_field_shows_its_value() {
    let docx = fixture_package().fill(&values()).unwrap().docx;
    let body = part(&docx, "word/document.xml");
    // The body has the name twice and the header once.
    assert_eq!(body.matches("Rowan Ellery &amp; &lt;Sons&gt;").count(), 2);
    assert!(part(&docx, "word/header1.xml").contains("Rowan Ellery &amp; &lt;Sons&gt;"));
    assert!(part(&docx, "word/footer1.xml").contains("SYN-0042"));
    // Table cells, a choice in a sentence, lines and a field without a value.
    for text in ["$1,500.00", ">a flat fee<", "12 Invented Road", "<w:br/>", "January 5, 2027", "____________________"] {
        assert!(body.contains(text), "{text}");
    }
    assert!(!body.contains("[Client Name]") && !body.contains("[Lawyer Name]"));
    // The bold of the placeholder stays on the value.
    assert!(body.contains(r#"<w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">Rowan"#));

    let word = craft_docx::read(&docx).unwrap();
    assert!(word.skipped_parts.is_empty());
}

#[test]
fn a_placeholder_in_several_runs_becomes_one_value_and_keeps_its_bookmark() {
    let split = replace(
        "word/document.xml",
        r#"<w:sdtContent><w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">[Client Name]</w:t></w:r>"#,
        r#"<w:sdtContent><w:bookmarkStart w:id="9" w:name="inner"/><w:r><w:rPr><w:rStyle w:val="PlaceholderText"/><w:i/><w14:ligatures xmlns:w14="urn:synthetic" w14:val="all"/></w:rPr><w:t>[Client </w:t></w:r><w:proofErr w:type="spellStart"/><w:r><w:t>Name]</w:t></w:r><w:bookmarkEnd w:id="9"/>"#,
    );
    let flagged = |name: &str, text: String| {
        let text = split(name, text);
        text.replacen(r#"<w:lock w:val="contentLocked"/>"#, r#"<w:lock w:val="contentLocked"/><w:showingPlcHdr/>"#, 1)
    };
    let body = part(&changed(flagged, |_| {}).unwrap().fill(&values()).unwrap().docx, "word/document.xml");
    assert!(body.contains(r#"w:name="inner"/><w:r><w:rPr><w:i/><w14:ligatures xmlns:w14="urn:synthetic" w14:val="all"/></w:rPr><w:t"#));
    assert!(body.contains(r#"<w:bookmarkEnd w:id="9"/></w:sdtContent>"#));
    assert!(!body.contains("showingPlcHdr") && !body.contains("Name]") && !body.contains("PlaceholderText"));
}

#[test]
fn a_cross_reference_may_show_only_the_number_or_position_of_a_field_bookmark() {
    let simple = |code: &str| format!(r#"<w:p><w:fldSimple w:instr=" {code} "><w:r><w:t>3</w:t></w:r></w:fldSimple></w:p>"#);
    let complex = |code: &str| {
        format!(
            r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> {code} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>3</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#
        )
    };
    let with = |field: String| {
        changed(
            move |name, text| if name == "word/document.xml" { text.replacen("</w:body>", &format!("{field}</w:body>"), 1) } else { text },
            |_| {},
        )
    };
    for form in [&simple as &dyn Fn(&str) -> String, &complex] {
        for code in [r"REF ClientName \r \h", r"REF ClientName \n", r"REF ClientName \h \w", r"REF ClientName \p", r"ClientName \r"] {
            let field = form(code);
            let filled = with(field.clone()).unwrap().fill(&values()).unwrap().docx;
            assert!(part(&filled, "word/document.xml").contains(&field), "{code}");
        }
        for code in [r"REF ClientName", r"REF ClientName \h", r"REF ClientName \* MERGEFORMAT", r"ClientName \h"] {
            assert_eq!(with(form(code)).unwrap_err().code, "repeated_field", "{code}");
        }
    }
}

#[test]
fn a_second_fill_changes_the_values_and_keeps_the_text_of_staff() {
    let package = fixture_package();
    let first = package.fill(&values()).unwrap().docx;
    let edit = |docx: &[u8], from: &str, to: &str| {
        let mut parts = entries(docx);
        for (name, bytes) in &mut parts {
            if name == "word/document.xml" {
                *bytes = String::from_utf8(bytes.clone()).unwrap().replace(from, to).into_bytes();
            }
        }
        let mut out = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in &parts {
            out.start_file(name.as_str(), SimpleFileOptions::default()).unwrap();
            out.write_all(bytes).unwrap();
        }
        out.finish().unwrap().into_inner()
    };
    let edited = edit(&first, "</w:body>", "<w:p><w:r><w:t>Staff sentence.</w:t></w:r></w:p></w:body>");
    let mut other = values();
    other.insert("client_name".into(), json!("Imre Vantongeren"));
    let again = package.refill(&edited, &values(), &other).unwrap();
    let body = part(&again.docx, "word/document.xml");
    assert!(body.contains("Imre Vantongeren") && body.contains("Staff sentence.") && !body.contains("Rowan"));
    assert_eq!(again.absent, Vec::<String>::new());
    // Text that staff added outside the fields is not a change of a field.
    assert_eq!(again.edited, Vec::<String>::new());

    // Text that they changed inside one is, and so the person can be warned.
    let typed = edit(&first, "Rowan Ellery", "Rowan Ellery (note)");
    assert_eq!(package.refill(&typed, &values(), &other).unwrap().edited, ["client_name"]);
    // Nothing is lost if the new value is what they typed.
    let mut typed_value = values();
    typed_value.insert("client_name".into(), json!("Rowan Ellery (note) & <Sons>"));
    assert_eq!(package.refill(&typed, &values(), &typed_value).unwrap().edited, Vec::<String>::new());

    let formatted = edit(&first, "Rowan Ellery", "Rowan </w:t></w:r><w:r><w:rPr><w:i/></w:rPr><w:t>Ellery");
    let same = package.refill(&formatted, &values(), &values()).unwrap();
    assert!(same.edited.is_empty());
    assert_eq!(part(&same.docx, "word/document.xml"), part(&formatted, "word/document.xml"));
    assert_eq!(package.refill(&formatted, &values(), &other).unwrap().edited, ["client_name"]);

    let removed = edit(&first, r#"w:val="field:deposit""#, r#"w:val="staff:deposit""#);
    assert_eq!(package.refill(&removed, &values(), &values()).unwrap().absent, ["deposit"]);
}

#[test]
fn the_outline_has_all_the_text_and_marks_each_field() {
    let sections = fixture_package().outline().unwrap();
    let parts: Vec<&str> = sections.iter().map(|s| s.part).collect();
    assert_eq!(parts, ["header", "body", "footer"]);
    let marked = |at: usize| -> Vec<&str> { sections[at].paragraphs.iter().flatten().filter_map(|p| p.field.as_deref()).collect() };
    assert_eq!(marked(0), ["client_name"]);
    assert!(marked(1).contains(&"deposit") && marked(2).contains(&"matter_number"));
    let body: String = sections[1].paragraphs.iter().flatten().map(|p| p.text.as_str()).collect();
    assert!(body.contains("[Client Name]"));
}

#[test]
fn tags_that_do_not_match_the_manifest_are_refused() {
    let extra = replace("word/header1.xml", "field:client_name", "field:other_name");
    assert_eq!(changed(extra, |_| {}).unwrap_err().code, "unknown_tag");
    let none = changed(
        |_, text| text,
        |m| {
            let mut field = m["groups"][0]["fields"][0].clone();
            field["key"] = json!("never_placed");
            m["groups"][0]["fields"].as_array_mut().unwrap().push(field);
        },
    );
    assert_eq!(none.unwrap_err().code, "field_not_placed");
}

#[test]
fn encoded_dollar_before_money_field_is_refused() {
    for reference in ["&#36;", "&#x24;"] {
        let edit = |name: &str, text: String| {
            if name == "word/document.xml" {
                text.replacen(
                    r#"<w:sdt><w:sdtPr><w:tag w:val="field:deposit"/>"#,
                    &format!(r#"<w:r><w:t>{reference} </w:t></w:r><w:sdt><w:sdtPr><w:tag w:val="field:deposit"/>"#),
                    1,
                )
            } else {
                text
            }
        };
        assert_eq!(changed(edit, |_| {}).unwrap_err().code, "double_currency");
    }
}

#[test]
fn a_document_that_would_not_fill_cleanly_is_refused() {
    let doc = "word/document.xml";
    let cases = [
        ("field_unlocked", replace(doc, r#"<w:lock w:val="contentLocked"/>"#, "")),
        (
            "double_currency",
            replace(
                doc,
                r#"<w:sdt><w:sdtPr><w:tag w:val="field:deposit"/>"#,
                r#"<w:r><w:t>$ </w:t></w:r><w:sdt><w:sdtPr><w:tag w:val="field:deposit"/>"#,
            ),
        ),
        ("repeated_field", replace(doc, "REF _Ref_terms", "REF ClientName")),
        ("field_binding", replace(doc, r#"<w:lock w:val="contentLocked"/>"#, r#"<w:lock w:val="contentLocked"/><w:dataBinding w:xpath="/a"/>"#)),
        ("tracked_changes", replace(doc, "</w:body>", r#"<w:p><w:ins w:id="5" w:author="a"/></w:p></w:body>"#)),
        ("field_content", replace(doc, "[Client Name]</w:t></w:r>", r#"[Client Name]</w:t><w:br w:type="page"/></w:r>"#)),
    ];
    for (code, edit) in cases {
        assert_eq!(changed(edit, |_| {}).unwrap_err().code, code);
    }
    let around_a_paragraph = |name: &str, text: String| {
        let block = r#"<w:sdt><w:sdtPr><w:tag w:val="field:client_name"/><w:lock w:val="contentLocked"/></w:sdtPr><w:sdtContent><w:p/></w:sdtContent></w:sdt></w:body>"#;
        if name == "word/document.xml" { text.replacen("</w:body>", block, 1) } else { text }
    };
    assert_eq!(changed(around_a_paragraph, |_| {}).unwrap_err().code, "field_content");
}

#[test]
fn many_bookmarks_and_repeated_fields_can_be_filled_and_refilled() {
    let make = |count: usize| {
        changed(
            |name, text| {
                if name != "word/document.xml" {
                    return text;
                }
                let start = text.find("<w:sdt>").unwrap();
                let end = text[start..].find("</w:sdt>").unwrap() + start + "</w:sdt>".len();
                let control = &text[start..end];
                let starts: String = (0..count).map(|id| format!(r#"<w:bookmarkStart w:id="{id}" w:name="Stress{id}"/>"#)).collect();
                let ends: String = (0..count).rev().map(|id| format!(r#"<w:bookmarkEnd w:id="{id}"/>"#)).collect();
                text.replace("</w:body>", &format!("<w:p>{starts}{}{ends}</w:p></w:body>", control.repeat(count)))
            },
            |_| {},
        )
        .unwrap()
    };
    for count in [1_000, 4_000] {
        let start = std::time::Instant::now();
        let package = make(count);
        let checked = start.elapsed();
        let first = package.fill(&values()).unwrap().docx;
        let filled = start.elapsed() - checked;
        let mut other = values();
        other.insert("client_name".into(), json!("Imre Vantongeren"));
        let refill_start = std::time::Instant::now();
        let again = package.refill(&first, &values(), &other).unwrap();
        let refill = refill_start.elapsed();
        assert!(again.edited.is_empty());
        assert!(part(&again.docx, "word/document.xml").matches("<w:bookmarkStart").count() >= count);
        eprintln!("{count} bookmarks and controls: package {checked:?}, fill {filled:?}, refill {refill:?}");
    }
}
