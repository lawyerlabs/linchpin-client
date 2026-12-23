//! Every fixture under `linchpin/contracts/draft/fixtures`. LegalX's own checker wrote the digests in
//! the template fixtures, so an approved fixture proves that both sides compute the same digest.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use linchpin_draft_contract::{BlockKind, Contract, Edit, Piece, Release, Template, Values, field_tag};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const TYPES: [&str; 6] = ["statement_of_claim", "statement_of_defence", "notice_of_motion", "notice_of_application", "affidavit", "factum"];

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../linchpin/contracts/draft")
}

fn fixture(name: &str) -> Value {
    serde_json::from_slice(&fs::read(dir().join("fixtures").join(name)).unwrap()).unwrap()
}

fn slug(kind: &str) -> String {
    format!("on-court-synthetic-{}", kind.replace('_', "-"))
}

fn template_bytes(kind: &str) -> Vec<u8> {
    fs::read(dir().join("fixtures").join(Release::path(&slug(kind), 1))).unwrap()
}

fn values(v: &Value) -> Values {
    v.as_object().unwrap().clone()
}

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Set or remove the value at a JSON pointer.
fn patch(file: &mut Value, step: &Value) {
    let path = step.get("set").or(step.get("remove")).unwrap().as_str().unwrap();
    let (parent, key) = path.rsplit_once('/').unwrap();
    match (file.pointer_mut(parent).unwrap(), step.get("set").and(step.get("value"))) {
        (Value::Object(o), Some(v)) => drop(o.insert(key.into(), v.clone())),
        (Value::Object(o), None) => drop(o.remove(key).unwrap()),
        (Value::Array(a), Some(v)) => a[key.parse::<usize>().unwrap()] = v.clone(),
        (Value::Array(a), None) => drop(a.remove(key.parse().unwrap())),
        _ => panic!("{path}"),
    }
}

#[test]
fn the_contract_has_the_six_document_types_and_five_parts() {
    let c = Contract::load().unwrap();
    assert_eq!(c.document_types.iter().map(|d| d.key.as_str()).collect::<Vec<_>>(), TYPES);
    let parts: BTreeSet<&str> = c.document_types.iter().flat_map(|d| &d.layout_parts).map(String::as_str).collect();
    assert_eq!(parts, BTreeSet::from(["court_heading", "body", "signature_block", "jurat", "backsheet"]));
    assert_eq!(c.part("jurat").unwrap().version(1).unwrap().by_hand, ["place", "date", "commissioner_signature", "deponent_signature"]);
    assert!(c.part("signature_block").unwrap().version(1).unwrap().by_hand.contains(&"lawyer_signature".to_string()));
}

#[test]
fn every_field_that_staff_enter_has_a_place_in_the_document() {
    let c = Contract::load().unwrap();
    for doc in &c.document_types {
        let t = Template::read(&c, &template_bytes(&doc.key)).unwrap();
        let parts = c.layout_parts.iter().filter(|p| doc.layout_parts.contains(&p.key)).flat_map(|p| &p.versions);
        let mut shown: BTreeSet<&str> = parts.flat_map(|v| v.fields.iter().chain(v.wording.keys())).map(String::as_str).collect();
        shown.extend(t.fields());
        // It chooses the role names, and is not shown itself.
        shown.insert("proceeding_type");
        // An affidavit has no signature block for the people to serve.
        let unused: Vec<&str> = c.fields(doc).map(|f| f.key.as_str()).filter(|k| !shown.contains(k)).collect();
        assert_eq!(unused, if doc.key == "affidavit" { vec!["other_lawyers"] } else { vec![] }, "{}", doc.key);
    }
}

#[test]
fn approved_fixtures_pass_with_the_digest_that_legalx_computed() {
    let c = Contract::load().unwrap();
    for kind in TYPES {
        let t = Template::read(&c, &template_bytes(kind)).unwrap();
        assert_eq!(t.document_type, kind);
        assert_eq!(t.approved().unwrap().content_sha256, t.content_sha256, "{kind}");
    }
}

#[test]
fn blocks_say_how_word_shows_them() {
    let c = Contract::load().unwrap();
    let t = Template::read(&c, &template_bytes("affidavit")).unwrap();
    let [opening, capacity, facts] = &t.blocks[..] else { panic!() };
    assert_eq!(
        (opening.kind, opening.edit, opening.numbered, opening.tag.as_deref()),
        (BlockKind::Fixed, Edit::Locked, false, Some("fixed:opening"))
    );
    assert_eq!(opening.text[1], Piece::Field("deponent_name".into()));
    assert_eq!(field_tag("deponent_name"), "field:deponent_name");
    assert_eq!((capacity.kind, capacity.numbered, capacity.level, capacity.tag.as_deref()), (BlockKind::Paragraph, true, 1, None));
    assert_eq!((facts.kind, facts.edit, facts.tag.as_deref()), (BlockKind::StaffText, Edit::Editable, Some("prompt:facts")));
}

#[test]
fn a_long_document_and_a_changed_library_code_pass() {
    let c = Contract::load().unwrap();
    let mut file: Value = serde_json::from_slice(&template_bytes("affidavit")).unwrap();
    // LegalX can move a template to another matter type without a new approval.
    file["template"]["matter_type_code"] = json!("22");
    Template::read(&c, file.to_string().as_bytes()).unwrap().approved().unwrap();

    let clause = file["clauses"][2].clone();
    let add = |file: &mut Value, n: usize| {
        let mut more = clause.clone();
        more["slug"] = json!(format!("on-court-synthetic-affidavit-more-{n}"));
        more["display_order"] = json!(1000 - n);
        file["clauses"].as_array_mut().unwrap().push(more);
    };
    (0..60).for_each(|n| add(&mut file, n));
    let t = Template::read(&c, file.to_string().as_bytes()).unwrap();
    assert_eq!(t.blocks.iter().filter(|b| b.numbered).count(), 62);
    assert_eq!(t.blocks[3].slug, "on-court-synthetic-affidavit-more-59", "display_order decides the place, not the file");
    (60..200).for_each(|n| add(&mut file, n));
    assert_eq!(Template::read(&c, file.to_string().as_bytes()).unwrap_err().code, "too_many_blocks");

    file["clauses"].as_array_mut().unwrap().truncate(3);
    file["clauses"][2]["content"] = json!("x".repeat(c.limits.block_chars + 1));
    assert_eq!(Template::read(&c, file.to_string().as_bytes()).unwrap_err().code, "too_long");
    assert_eq!(Template::read(&c, &vec![b' '; c.limits.template_bytes + 1]).unwrap_err().code, "too_large");
}

#[test]
fn each_invalid_template_fails_for_its_own_reason() {
    let c = Contract::load().unwrap();
    for v in fixture("vectors.json")["templates"].as_array().unwrap() {
        let mut file: Value = serde_json::from_slice(&template_bytes(v["base"].as_str().unwrap())).unwrap();
        v["patch"].as_array().unwrap().iter().for_each(|p| patch(&mut file, p));
        let read = Template::read(&c, file.to_string().as_bytes());
        let result = if v["approval"] == true {
            read.unwrap_or_else(|e| panic!("{}: {e}", v["name"])).approved().cloned()
        } else {
            read.map(|_| unreachable!("{} was accepted", v["name"]))
        };
        assert_eq!(result.unwrap_err().code, v["code"], "{}", v["name"]);
    }
}

#[test]
fn one_proceeding_fills_all_six_documents() {
    let c = Contract::load().unwrap();
    let (proceeding, details) = (values(&fixture("proceeding.json")), fixture("details.json"));
    for doc in &c.document_types {
        let r = c.resolve(doc, &proceeding, &values(&details[&doc.key])).unwrap();
        assert_eq!(r.missing, [""; 0], "{}", doc.key);
        let application = doc.key == "notice_of_application";
        let roles = if application { ["Applicants", "Respondent"] } else { ["Plaintiffs", "Defendant"] };
        assert_eq!([&r.text["first_role"], &r.text["second_role"]], roles);
        assert_eq!(r.text["application_under"].is_empty(), !application, "only an application names its rule");
        // Each field in the content has a text, also when staff left it empty.
        let t = Template::read(&c, &template_bytes(&doc.key)).unwrap();
        assert!(t.fields().iter().all(|f| r.text.contains_key(*f)));
    }
}

#[test]
fn values_become_the_text_of_the_document() {
    let c = Contract::load().unwrap();
    let mut proceeding = values(&fixture("proceeding.json"));
    let details = values(&fixture("details.json")["notice_of_motion"]);
    let motion = c.document_type("notice_of_motion").unwrap();
    let r = c.resolve(motion, &proceeding, &details).unwrap();
    assert_eq!(r.text["first_parties"], "Synthetic Plaintiff One Inc. and Synthetic Plaintiff Two");
    assert_eq!(r.text["hearing_date"], "January 5, 2027");
    assert_eq!(r.text["hearing_time"], "10:00 a.m.");
    assert_eq!(r.text["court_name"], "SUPERIOR COURT OF JUSTICE");
    assert_eq!(
        r.text["other_lawyers"],
        "Other Synthetic Firm\n2 Test Street\nToronto, Ontario\nOther Lawyer\nLSO No. P00000\nTel: 416-555-0101 ext. 5\nEmail: other@example.invalid\nLawyer for the Defendant\n\n3 Test Street\nToronto, Ontario\nSynthetic Self-Represented Party"
    );

    for (time, text) in [("00:05", "12:05 a.m."), ("12:00", "12:00 p.m."), ("16:30", "4:30 p.m.")] {
        let mut d = details.clone();
        d.insert("hearing_time".into(), json!(time));
        assert_eq!(c.resolve(motion, &proceeding, &d).unwrap().text["hearing_time"], text);
    }

    // Many parties, the longest name, and no court file number yet.
    let mut names: Vec<String> = (1..50).map(|n| format!("Party {n}")).collect();
    names.push("é".repeat(300));
    proceeding.insert("second_parties".into(), json!(names));
    proceeding.remove("court_file_number");
    let r = c.resolve(motion, &proceeding, &details).unwrap();
    assert!(r.text["second_parties"].starts_with("Party 1, Party 2, ") && r.text["second_parties"].contains("Party 49 and é"));
    assert_eq!((r.text["second_role"].as_str(), r.text["court_file_number"].as_str()), ("Defendants", ""));
    assert_eq!(r.missing, [""; 0]);
}

#[test]
fn an_empty_draft_names_what_is_missing_and_shows_no_sample_text() {
    let c = Contract::load().unwrap();
    for doc in &c.document_types {
        let r = c.resolve(doc, &Values::new(), &Values::new()).unwrap();
        let own = doc.proceeding_type.is_some();
        for f in c.fields(doc) {
            let when = !f.required_when.is_empty() && doc.proceeding_type.as_deref() == Some("application");
            let missing = (f.required || when) && !(own && f.key == "proceeding_type");
            assert_eq!(r.missing.contains(&f.key), missing, "{}.{}", doc.key, f.key);
            if f.key != "proceeding_type" {
                assert_eq!(r.text[&f.key], "", "{}.{}", doc.key, f.key);
            }
        }
    }
    c.check_proceeding(&Values::new()).unwrap();
}

#[test]
fn each_invalid_value_fails_for_its_own_reason_and_is_not_repeated() {
    let c = Contract::load().unwrap();
    let (proceeding, details) = (values(&fixture("proceeding.json")), fixture("details.json"));
    for v in fixture("vectors.json")["values"].as_array().unwrap() {
        let kind = v["document_type"].as_str().unwrap();
        let (mut p, mut d) = (proceeding.clone(), values(&details[kind]));
        let in_proceeding = v["where"] == "proceeding";
        if in_proceeding { &mut p } else { &mut d }.insert(v["key"].as_str().unwrap().into(), v["value"].clone());
        let problems = c.resolve(c.document_type(kind).unwrap(), &p, &d).unwrap_err();
        assert_eq!(problems.len(), 1, "{}", v["name"]);
        assert_eq!((json!(problems[0].field), json!(problems[0].code)), (v["field"].clone(), v["code"].clone()), "{}", v["name"]);
        assert_eq!(c.check_proceeding(&p).err(), in_proceeding.then_some(problems), "{}", v["name"]);
    }
}

/// A release list with one entry for the synthetic affidavit.
fn entry() -> Value {
    json!({
        "slug": slug("affidavit"), "template_version": 1, "file_sha256": hex(&template_bytes("affidavit")),
        "layout": {"court_heading": 1, "jurat": 1, "backsheet": 1}, "offered": true,
        "approval": {"reviewer": "Synthetic Reviewer", "date": "2026-12-23", "example_sha256": hex(b"synthetic example")}
    })
}

fn read(entries: &[Value], file: impl Fn(&str) -> Option<Vec<u8>>) -> Result<Release, &'static str> {
    let list = json!({"schema": "draft-release/v1", "documents": entries});
    Release::read(&Contract::load().unwrap(), list.to_string().as_bytes(), file).map_err(|e| e.code)
}

fn fixtures(path: &str) -> Option<Vec<u8>> {
    fs::read(dir().join("fixtures").join(path)).ok()
}

#[test]
fn a_release_holds_only_approved_unchanged_content() {
    let release = read(&[entry()], fixtures).unwrap();
    assert_eq!(release.offered().count(), 1);
    assert_eq!(release.document(&slug("affidavit"), 1).unwrap().layout["jurat"], 1);
    assert!(release.document(&slug("affidavit"), 2).is_none());

    let with = |path: &str, value: Value| {
        let mut e = entry();
        patch(&mut e, &json!({"set": path, "value": value}));
        read(&[e], fixtures).unwrap_err()
    };
    assert_eq!(with("/slug", json!("on-court-../../release")), "slug");
    assert_eq!(with("/template_version", json!(2)), "missing_file");
    assert_eq!(with("/file_sha256", json!("0".repeat(64))), "changed_file");
    assert_eq!(with("/layout/jurat", json!(2)), "layout_version");
    assert_eq!(with("/layout", json!({"court_heading": 1, "jurat": 1})), "layout_version");
    assert_eq!(with("/layout/body", json!(1)), "layout_version");
    assert_eq!(with("/approval/reviewer", json!(" ")), "example_not_approved");
    assert_eq!(with("/approval/date", json!("soon")), "example_not_approved");
    assert_eq!(with("/approval/example_sha256", json!("")), "example_not_approved");
    assert_eq!(with("/note", json!("x")), "shape");
    assert_eq!(read(&[entry(), entry()], fixtures).unwrap_err(), "duplicate_version");
    assert_eq!(Release::read(&Contract::load().unwrap(), br#"{"schema":"draft-release/v2","documents":[]}"#, fixtures).unwrap_err().code, "schema");

    // The digest in the list is right, but the file is for another version or has no approval.
    let changed = |path: &str, value: Value, version: u32| {
        let mut file: Value = serde_json::from_slice(&template_bytes("affidavit")).unwrap();
        patch(&mut file, &json!({"set": path, "value": value}));
        let bytes = file.to_string().into_bytes();
        let mut e = entry();
        e["file_sha256"] = json!(hex(&bytes));
        e["template_version"] = json!(version);
        read(&[e], |_| Some(bytes.clone())).unwrap_err()
    };
    assert_eq!(changed("/template/review_status", json!("reviewed"), 2), "wrong_file");
    assert_eq!(changed("/template/review_status", json!("unreviewed"), 1), "not_reviewed");
    assert_eq!(changed("/template/name", json!("Changed"), 1), "changed_after_review");
}

#[test]
fn an_earlier_version_stays_readable_but_only_one_is_offered() {
    let mut file: Value = serde_json::from_slice(&template_bytes("affidavit")).unwrap();
    file["template"]["metadata"]["template_version"] = json!(2);
    let sha = Template::read(&Contract::load().unwrap(), file.to_string().as_bytes()).unwrap().content_sha256;
    file["template"]["metadata"]["review"]["template_version"] = json!(2);
    file["template"]["metadata"]["review"]["content_sha256"] = json!(sha);
    let bytes = file.to_string().into_bytes();
    let files = |path: &str| if path.ends_with(".v2.json") { Some(bytes.clone()) } else { fixtures(path) };

    let (mut first, mut second) = (entry(), entry());
    second["template_version"] = json!(2);
    second["file_sha256"] = json!(hex(&bytes));
    assert_eq!(read(&[first.clone(), second.clone()], files).unwrap_err(), "two_offered");
    first["offered"] = json!(false);
    let release = read(&[first, second], files).unwrap();
    assert!(release.document(&slug("affidavit"), 1).is_some());
    assert_eq!(release.offered().map(|d| d.template.version).collect::<Vec<_>>(), [2]);
}

/// The content that ships. It has no documents until a lawyer approves the first ones.
#[test]
fn the_shipped_release_is_complete_and_has_no_synthetic_content() {
    let root = dir().join("release");
    let release = Release::read(&Contract::load().unwrap(), &fs::read(root.join("release.json")).unwrap(), |p| fs::read(root.join(p)).ok()).unwrap();
    let listed: BTreeSet<String> = release.documents.iter().map(|d| Release::path(&d.template.slug, d.template.version)).collect();
    assert!(listed.iter().all(|p| !p.contains("synthetic")));
    let files = fs::read_dir(root.join("templates")).into_iter().flatten().map(|f| format!("templates/{}", f.unwrap().file_name().to_string_lossy()));
    assert_eq!(files.collect::<BTreeSet<_>>(), listed, "each file is in the list");
}
