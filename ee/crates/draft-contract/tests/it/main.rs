//! Every fixture under `linchpin/contracts/draft/fixtures`. The Python checker of `court-template/v1`
//! wrote the digests in the template fixtures, so an approved fixture proves that both sides compute
//! the same digest.

mod firm;

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use linchpin_draft_contract::{BLANK_LINE, BlockKind, Contract, Include, Piece, Release, Resolved, Template, Values, field_tag};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// Three documents that share no field of their own. The code must treat them the same way.
const TYPES: [&str; 3] = ["statement_of_claim", "notice_of_motion", "affidavit"];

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

fn read_template(kind: &str) -> Template {
    Template::read(&Contract::load().unwrap(), &template_bytes(kind)).unwrap()
}

/// The blocks that staff keep in a new document.
fn suggested(t: &Template) -> BTreeSet<String> {
    t.blocks.iter().filter(|b| b.include == Include::Suggested).map(|b| b.slug.clone()).collect()
}

/// One fixture document with its values.
struct Case {
    contract: Contract,
    template: Template,
    proceeding: Values,
    details: Values,
    kept: BTreeSet<String>,
}

impl Case {
    fn new(kind: &str) -> Case {
        let template = read_template(kind);
        let kept = suggested(&template);
        Case {
            contract: Contract::load().unwrap(),
            template,
            proceeding: values(&fixture("proceeding.json")),
            details: values(&fixture("details.json")[kind]),
            kept,
        }
    }

    fn set(mut self, key: &str, value: Value) -> Case {
        self.details.insert(key.into(), value);
        self
    }

    fn resolve(&self) -> Resolved {
        self.contract.resolve(&self.template, &self.proceeding, &self.details, &self.kept).unwrap()
    }

    /// Whether the block with this short name is in the document.
    fn has(&self, name: &str) -> bool {
        self.resolve().blocks.contains(&format!("{}-{name}", self.template.slug))
    }
}

/// A new kind of document is a new data file. If this fails, move the rule into the template.
#[test]
fn the_code_and_the_contract_name_no_document() {
    let crates = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut code = fs::read_to_string(dir().join("contract-v1.json")).unwrap();
    for name in ["draft-contract/src", "draft-document/src", "../services/draft/src"] {
        let mut dirs = vec![crates.join(name)];
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                if entry.file_type().unwrap().is_dir() {
                    dirs.push(entry.path());
                } else {
                    code += &fs::read_to_string(entry.path()).unwrap();
                }
            }
        }
    }
    // The official words below a commissioner's signature.
    let code = code.to_lowercase().replace("commissioner for taking affidavits", "");
    let c = Contract::load().unwrap();
    let parts: BTreeSet<&String> = c.layout_parts.iter().flat_map(|p| &p.versions).flat_map(|v| v.wording.keys()).collect();
    for kind in TYPES {
        let t = read_template(kind);
        let own = t.own_fields().map(|f| f.key.clone()).filter(|k| !parts.contains(k) && k != "against");
        for word in own.chain([t.document_type.clone(), t.title.to_lowercase(), t.slug.clone()]) {
            assert!(!code.contains(&word), "the code names {word}");
        }
    }
}

#[test]
fn layout_parts_list_what_people_complete_on_paper() {
    let c = Contract::load().unwrap();
    assert_eq!(c.part("jurat").unwrap().version(1).unwrap().by_hand, ["name", "place", "date", "commissioner_signature", "deponent_signature"]);
    assert!(c.part("signature_block").unwrap().version(1).unwrap().by_hand.contains(&"lawyer_signature".to_string()));
}

#[test]
fn approved_fixtures_pass_with_the_digest_that_legalx_computed() {
    let c = Contract::load().unwrap();
    for kind in TYPES {
        let t = Template::read(&c, &template_bytes(kind)).unwrap();
        assert_eq!(t.document_type, kind);
        assert_eq!(t.approved().unwrap().unwrap().content_sha256, t.content_sha256, "{kind}");
    }
}

#[test]
fn blocks_say_how_word_shows_them() {
    let t = read_template("affidavit");
    let [opening, _, knowledge, _, facts, exhibit] = &t.blocks[..] else { panic!() };
    assert_eq!((opening.kind, opening.locked, opening.numbered, opening.level), (BlockKind::Paragraph, true, false, 0));
    assert_eq!(opening.tag.as_deref(), Some("fixed:opening-connected"));
    assert_eq!(opening.text[1], Piece::Field("deponent_name".into()));
    assert_eq!(field_tag("deponent_name"), "field:deponent_name");
    assert_eq!((knowledge.locked, knowledge.numbered, knowledge.level, knowledge.tag.as_deref()), (false, true, 1, None));
    assert_eq!((facts.kind, facts.locked, facts.tag.as_deref()), (BlockKind::Prompt, false, Some("prompt:facts")));
    assert_eq!((exhibit.level, &exhibit.include), (2, &Include::Optional));
    let groups: Vec<&str> = t.fields.iter().map(|g| g.label.as_str()).collect();
    assert_eq!(groups, ["Deponent", "Information"], "the form shows the groups in file order");
}

#[test]
fn library_text_can_change_without_a_new_approval_and_limits_hold() {
    let c = Contract::load().unwrap();
    let mut file: Value = serde_json::from_slice(&template_bytes("affidavit")).unwrap();
    for key in ["name", "description", "matter_type_code"] {
        file["template"][key] = json!("22");
    }
    assert!(Template::read(&c, file.to_string().as_bytes()).unwrap().approved().unwrap().is_some());

    let block = file["blocks"][2].clone();
    let add = |file: &mut Value, n: usize| {
        let mut more = block.clone();
        more["slug"] = json!(format!("on-court-synthetic-affidavit-more-{n}"));
        file["blocks"].as_array_mut().unwrap().push(more);
    };
    (6..200).for_each(|n| add(&mut file, n));
    let t = Template::read(&c, file.to_string().as_bytes()).unwrap();
    assert_eq!((t.blocks.len(), t.blocks[199].slug.as_str()), (200, "on-court-synthetic-affidavit-more-199"), "the file decides the order");
    add(&mut file, 200);
    assert_eq!(Template::read(&c, file.to_string().as_bytes()).unwrap_err().code, "too_many_blocks");

    file["blocks"].as_array_mut().unwrap().truncate(6);
    file["blocks"][4]["text"] = json!("x".repeat(c.limits.block_chars + 1));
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
            read.unwrap_or_else(|e| panic!("{}: {e}", v["name"])).approved().map(|a| a.cloned())
        } else {
            read.map(|_| -> Option<_> { unreachable!("{} was accepted", v["name"]) })
        };
        assert_eq!(result.unwrap_err().code, v["code"], "{}", v["name"]);
    }
}

#[test]
fn one_proceeding_fills_each_document() {
    for kind in TYPES {
        let mut case = Case::new(kind);
        let r = case.resolve();
        assert_eq!(r.missing, [""; 0], "{kind}");
        assert_eq!([&r.text["first_role"], &r.text["second_role"]], ["Plaintiffs", "Defendant"]);
        assert_eq!(r.text["application_under"], "", "only an application names its rule");
        // Each block in the document has a text for each of its fields.
        let blocks = case.template.blocks.iter().filter(|b| r.blocks.contains(&b.slug));
        assert!(blocks.flat_map(|b| b.fields()).all(|f| r.text.contains_key(f)), "{kind}");

        case.proceeding.insert("proceeding_type".into(), json!("application"));
        let r = case.resolve();
        // This template sets its own type of proceeding, so the saved one has no effect.
        let fixed = case.template.shared.fixed.contains_key("proceeding_type");
        assert_eq!(r.text["first_role"], if fixed { "Plaintiffs" } else { "Applicants" }, "{kind}");
        assert_eq!(r.text["application_under"].is_empty(), fixed, "{kind}");
        case.proceeding.remove("proceeding_type");
        assert_eq!(case.resolve().missing.contains(&"proceeding_type".to_string()), !fixed, "{kind}");
    }
}

#[test]
fn values_become_the_text_of_the_document() {
    let mut case = Case::new("notice_of_motion");
    let r = case.resolve();
    assert_eq!(r.text["first_parties"], "Synthetic Plaintiff One Inc. and Synthetic Plaintiff Two");
    assert_eq!((r.text["hearing_date"].as_str(), r.text["hearing_time"].as_str()), ("January 5, 2027", "10:00 a.m."));
    assert_eq!(r.text["court_name"], "SUPERIOR COURT OF JUSTICE");
    assert_eq!(
        r.text["other_lawyers"],
        "Other Synthetic Firm\n2 Test Street\nToronto, Ontario\nOther Lawyer\nLSO No. P00000\nTel: 416-555-0101 ext. 5\nEmail: other@example.invalid\nLawyer for the Defendant Synthetic Defendant Ltd.\n\n3 Test Street\nToronto, Ontario\nSynthetic Self-Represented Party"
    );
    for (time, text) in [("00:05", "12:05 a.m."), ("12:00", "12:00 p.m."), ("16:30", "4:30 p.m.")] {
        case.details.insert("hearing_time".into(), json!(time));
        assert_eq!(case.resolve().text["hearing_time"], text);
    }

    let mut claim = Case::new("statement_of_claim");
    for (value, text) in
        [("0.05", "$0.05"), ("999", "$999"), ("1000", "$1,000"), ("1250000.50", "$1,250,000.50"), ("999999999999", "$999,999,999,999")]
    {
        claim.details.insert("amount_claimed".into(), json!(value));
        assert_eq!(claim.resolve().text["amount_claimed"], text);
    }
    assert_eq!(claim.resolve().text["interest_rate"], "4.5");

    // Many parties, the longest name, and no court file number yet.
    let mut names: Vec<String> = (1..50).map(|n| format!("Party {n}")).collect();
    names.push("é".repeat(300));
    claim.proceeding.insert("second_parties".into(), json!(names));
    claim.proceeding.remove("court_file_number");
    let r = claim.resolve();
    assert!(r.text["second_parties"].starts_with("Party 1, Party 2, ") && r.text["second_parties"].contains("Party 49 and é"));
    assert_eq!((r.text["second_role"].as_str(), r.text["court_file_number"].as_str()), ("Defendants", ""));
    // Replacing the second side makes the row's acts_for stale.
    assert_eq!(r.missing, ["other_lawyers.0.acts_for"]);
    // The other two templates say that they need the number.
    case.proceeding.remove("court_file_number");
    assert_eq!(case.resolve().missing, ["court_file_number"]);
}

#[test]
fn a_party_follows_the_proceeding() {
    let mut case = Case::new("notice_of_motion");
    let text = |c: &Case| c.resolve().text["moving_party"].clone();
    assert_eq!(text(&case), "Defendant Synthetic Defendant Ltd.");
    case.details.insert("moving_party".into(), json!({"side": "first"}));
    assert_eq!(text(&case), "Plaintiffs");
    case.proceeding.insert("proceeding_type".into(), json!("application"));
    assert_eq!(text(&case), "Applicants");

    // Staff renamed the party. The old name must not print, and the draft must still save.
    case.details.insert("moving_party".into(), json!({"side": "second", "name": "Old Name"}));
    let r = case.resolve();
    assert_eq!((r.text["moving_party"].as_str(), r.missing), ("", vec!["moving_party".to_string()]));
    let claim = Case::new("statement_of_claim").set("against", json!({"side": "second", "name": "Old Name"}));
    assert_eq!(claim.resolve().missing, ["against"], "a wrong optional party is not a blank line");
}

#[test]
fn lawyer_for_and_acts_for_follow_the_proceeding() {
    let mut case = Case::new("notice_of_motion");
    assert_eq!(case.resolve().text["lawyer_for"], "Plaintiffs");
    case.proceeding.insert("lawyer_for".into(), json!({"side": "second", "name": "Synthetic Defendant Ltd."}));
    assert_eq!(case.resolve().text["lawyer_for"], "Defendant Synthetic Defendant Ltd.");
    // Removed later: missing, never stale text.
    case.proceeding.insert("lawyer_for".into(), json!({"side": "second", "name": "Old Name"}));
    let r = case.resolve();
    assert_eq!((r.text["lawyer_for"].as_str(), r.missing), ("", vec!["lawyer_for".to_string()]));
    // No proceeding type yet: missing, and saving still works.
    case.proceeding.insert("lawyer_for".into(), json!({"side": "first"}));
    case.proceeding.remove("proceeding_type");
    assert!(case.resolve().missing.contains(&"lawyer_for".to_string()));
    case.contract.check_proceeding(&case.proceeding).unwrap();
    // Plain strings are refused.
    case.proceeding.insert("lawyer_for".into(), json!("Plaintiffs"));
    let problems = case.contract.resolve(&case.template, &case.proceeding, &case.details, &case.kept).unwrap_err();
    assert_eq!((problems[0].field.as_str(), problems[0].code), ("lawyer_for", "party"));

    // acts_for: named party, whole side, removed, absent.
    let mut case = Case::new("notice_of_motion");
    assert!(case.resolve().text["other_lawyers"].contains("Lawyer for the Defendant Synthetic Defendant Ltd."));
    case.proceeding["other_lawyers"][0]["acts_for"] = json!({"side": "first"});
    assert!(case.resolve().text["other_lawyers"].contains("Lawyer for the Plaintiffs"));
    case.proceeding["other_lawyers"][0]["acts_for"] = json!({"side": "second", "name": "Old Name"});
    let r = case.resolve();
    assert!(!r.text["other_lawyers"].contains("Lawyer for the"));
    assert_eq!(r.missing, ["other_lawyers.0.acts_for"]);
    case.proceeding["other_lawyers"][0].as_object_mut().unwrap().remove("acts_for");
    assert!(case.resolve().missing.is_empty());
    case.proceeding["other_lawyers"][0]["acts_for"] = json!("Defendant");
    let problems = case.contract.resolve(&case.template, &case.proceeding, &case.details, &case.kept).unwrap_err();
    assert_eq!((problems[0].field.as_str(), problems[0].code), ("other_lawyers.0.acts_for", "party"));
}

#[test]
fn the_answer_decides_the_blocks_and_fields() {
    let case = Case::new("notice_of_motion");
    let r = case.resolve();
    assert!(case.has("video") && !case.has("in-person") && !case.has("consent"));
    // The saved values of another method stay with the draft, and do not reach the document.
    for key in ["courthouse_address", "writing_reason"] {
        assert!(!r.applies(key) && !r.choices.contains_key(key), "{key}");
    }
    let case = case.set("hearing_method", json!("in_person"));
    let r = case.resolve();
    assert_eq!(r.text["courthouse_address"], "9 Test Avenue\nToronto");
    assert!(!r.applies("video_details") && !r.text.values().any(|t| t.contains("video.example")));

    // The reason counts only for a motion in writing.
    let case = case.set("hearing_method", json!("writing"));
    assert!(case.has("consent") && case.has("costs-writing") && !case.has("unopposed"));
    let mut case = case;
    case.details.remove("writing_reason");
    assert_eq!(case.resolve().missing, ["writing_reason"]);
    assert!(!case.has("consent"));
}

#[test]
fn before_an_answer_the_form_shows_what_every_answer_needs() {
    let mut case = Case::new("affidavit");
    case.details.remove("deponent_connection");
    let r = case.resolve();
    assert!(!case.has("opening") && !case.has("opening-connected"));
    assert!(r.applies("deponent_name") && r.applies("oath") && !r.applies("deponent_capacity"));
    assert_eq!(r.missing, ["deponent_connection"]);
    let mut case = Case::new("notice_of_motion");
    case.details.remove("hearing_method");
    assert!(!case.resolve().applies("video_details") && !case.resolve().applies("courthouse_address"));
}

#[test]
fn a_block_that_staff_take_out_takes_its_fields_with_it() {
    let mut case = Case::new("notice_of_motion");
    case.details.remove("affidavit_deponent");
    assert_eq!(case.resolve().missing, ["affidavit_deponent"]);
    case.kept.remove("on-court-synthetic-notice-of-motion-affidavit");
    let r = case.resolve();
    assert!(r.missing.is_empty() && !r.applies("affidavit_deponent"));
    case.kept.insert("on-court-synthetic-notice-of-motion-pleadings".into());
    assert!(case.has("pleadings"));

    // Staff cannot choose a block that an answer decides, or one from another document.
    for name in ["consent", "opening", "other"] {
        let mut case = Case::new("notice_of_motion");
        case.kept.insert(format!("on-court-synthetic-notice-of-motion-{name}"));
        let problems = case.contract.resolve(&case.template, &case.proceeding, &case.details, &case.kept).unwrap_err();
        assert_eq!((problems.len(), problems[0].code), (1, "unknown_block"), "{name}");
    }
}

#[test]
fn an_empty_draft_names_what_is_missing_and_shows_no_sample_text() {
    let c = Contract::load().unwrap();
    for kind in TYPES {
        let t = read_template(kind);
        let r = c.resolve(&t, &Values::new(), &Values::new(), &suggested(&t)).unwrap();
        for f in c.fields(&t) {
            let own = c.shared(&f.key).is_none();
            let applies = if own { r.applies(&f.key) } else { f.applies_when.is_empty() };
            let required = f.required || t.shared.requires.contains(&f.key);
            assert_eq!(r.missing.contains(&f.key), applies && required && !t.shared.fixed.contains_key(&f.key), "{kind}.{}", f.key);
            let expected = if own && !required { BLANK_LINE } else { "" };
            assert!(r.text.get(&f.key).is_none_or(|text| text == expected), "{kind}.{}", f.key);
        }
    }
    c.check_proceeding(&Values::new()).unwrap();
}

#[test]
fn each_invalid_value_fails_for_its_own_reason_and_is_not_repeated() {
    for v in fixture("vectors.json")["values"].as_array().unwrap() {
        let mut case = Case::new(v["document_type"].as_str().unwrap());
        let in_proceeding = v["where"] == "proceeding";
        if in_proceeding { &mut case.proceeding } else { &mut case.details }.insert(v["key"].as_str().unwrap().into(), v["value"].clone());
        let problems = case.contract.resolve(&case.template, &case.proceeding, &case.details, &case.kept).unwrap_err();
        assert_eq!(problems.len(), 1, "{}", v["name"]);
        assert_eq!((json!(problems[0].field), json!(problems[0].code)), (v["field"].clone(), v["code"].clone()), "{}", v["name"]);
        assert_eq!(case.contract.check_proceeding(&case.proceeding).err(), in_proceeding.then_some(problems), "{}", v["name"]);
    }
}

#[test]
fn the_shortest_and_longest_lso_numbers_pass() {
    let mut case = Case::new("affidavit");
    for number in ["0000A", "00000000A", "P0000", "P00000000"] {
        case.proceeding.insert("lawyer_lso_number".into(), json!(number));
        case.contract.check_proceeding(&case.proceeding).unwrap_or_else(|p| panic!("{number}: {p:?}"));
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
fn a_release_holds_only_unchanged_content_and_valid_approvals() {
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

    // The digest in the list is right, but the file is for another version or its approval does not match.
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
    assert_eq!(changed("/template/metadata/title", json!("CHANGED"), 1), "changed_after_review");
}

#[test]
fn content_without_a_review_can_ship_but_must_name_its_source() {
    let mut file: Value = serde_json::from_slice(&template_bytes("affidavit")).unwrap();
    file["template"]["review_status"] = json!("unreviewed");
    file["template"]["metadata"].as_object_mut().unwrap().remove("review");
    let ship = |file: &Value| {
        let bytes = file.to_string().into_bytes();
        let mut e = entry();
        e["file_sha256"] = json!(hex(&bytes));
        e.as_object_mut().unwrap().remove("approval");
        read(&[e], |_| Some(bytes.clone()))
    };
    let release = ship(&file).unwrap();
    let document = release.offered().next().unwrap();
    assert!(document.approval.is_none() && document.template.approved().unwrap().is_none(), "the record claims no review");

    file["template"]["metadata"]["review"] = Value::Null;
    assert!(ship(&file).is_ok(), "LegalX writes an absent review as null");

    for (status, code) in [("reviewed", "not_reviewed"), ("pending", "review_status")] {
        let mut file = file.clone();
        file["template"]["review_status"] = json!(status);
        assert_eq!(ship(&file).unwrap_err(), code);
    }
    let bytes = file.to_string().into_bytes();
    let mut claims = entry();
    claims["file_sha256"] = json!(hex(&bytes));
    assert_eq!(read(&[claims], |_| Some(bytes.clone())).unwrap_err(), "example_not_approved");
    assert!(ship(&serde_json::from_slice(&template_bytes("affidavit")).unwrap()).is_ok(), "the content can be approved before the example");

    for (key, code) in [("version_date", "form_version"), ("source_url", "form_source")] {
        let mut file = file.clone();
        file["template"]["metadata"]["form"].as_object_mut().unwrap().remove(key);
        assert_eq!(ship(&file).unwrap_err(), code);
    }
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

/// The content that ships.
#[test]
fn the_shipped_release_is_complete_and_has_no_synthetic_content() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("release");
    let release = Release::read(&Contract::load().unwrap(), &fs::read(root.join("release.json")).unwrap(), |p| fs::read(root.join(p)).ok()).unwrap();
    let listed: BTreeSet<String> = release.documents.iter().map(|d| Release::path(&d.template.slug, d.template.version)).collect();
    assert!(listed.iter().all(|p| !p.contains("synthetic")));
    let files = fs::read_dir(root.join("templates")).into_iter().flatten().map(|f| format!("templates/{}", f.unwrap().file_name().to_string_lossy()));
    assert_eq!(files.collect::<BTreeSet<_>>(), listed, "each file is in the list");
}
