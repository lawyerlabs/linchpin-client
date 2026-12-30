//! `firm-template/v1`: the manifest, its signature and its values.

use std::path::PathBuf;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use linchpin_draft_contract::firm::{Manifest, SIGNATURE_DOMAIN, TrustedKey};
use linchpin_draft_contract::{Contract, Refused};
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::{Value, json};

fn fixture(name: &str) -> Vec<u8> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../linchpin/contracts/draft/fixtures/firm-template");
    std::fs::read(dir.join(name)).unwrap()
}

fn fixture_json(name: &str) -> Value {
    serde_json::from_slice(&fixture(name)).unwrap()
}

fn fixture_key() -> TrustedKey {
    let file = fixture_json("test-key.json");
    let key = URL_SAFE_NO_PAD.decode(file["public_key"].as_str().unwrap()).unwrap();
    TrustedKey { id: "test-fixture".into(), key: key.try_into().unwrap() }
}

/// Read a changed manifest, signed again with a key of this test.
fn resigned(change: impl FnOnce(&mut Value)) -> Result<Manifest, Refused> {
    let mut manifest = fixture_json("template.json");
    change(&mut manifest);
    let manifest = serde_json::to_vec(&manifest).unwrap();
    let pair = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
    let signature = pair.sign(&[SIGNATURE_DOMAIN, &manifest].concat());
    let signature = serde_json::to_vec(&json!({"key_id": "t", "signature": URL_SAFE_NO_PAD.encode(signature)})).unwrap();
    let key = TrustedKey { id: "t".into(), key: pair.public_key().as_ref().try_into().unwrap() };
    Manifest::read(&manifest, &signature, &fixture("template.docx"), &[key])
}

fn read(manifest: &[u8], docx: &[u8], keys: &[TrustedKey]) -> Result<Manifest, Refused> {
    Manifest::read(manifest, &fixture("signature.json"), docx, keys)
}

#[test]
fn the_shared_fixture_reads_and_shows_each_value() {
    let manifest = read(&fixture("template.json"), &fixture("template.docx"), &[fixture_key()]).unwrap();
    let expected = fixture_json("values.json");
    let filled = manifest.text(&Contract::read_values(expected["values"].to_string().as_bytes()).unwrap()).unwrap();
    assert_eq!(serde_json::to_value(&filled.text).unwrap(), expected["text"]);
    assert_eq!(serde_json::to_value(&filled.missing).unwrap(), expected["missing"]);
}

#[test]
fn a_changed_or_unsigned_package_is_refused() {
    let (manifest, docx) = (fixture("template.json"), fixture("template.docx"));
    let code = |r: Result<Manifest, Refused>| r.unwrap_err().code;

    let mut other = manifest.clone();
    other.push(b' ');
    assert_eq!(code(read(&other, &docx, &[fixture_key()])), "signature");
    assert_eq!(code(read(&manifest, &docx, &[])), "unknown_key");
    let wrong = TrustedKey { key: [1; 32], ..fixture_key() };
    assert_eq!(code(read(&manifest, &docx, &[wrong])), "signature");

    let mut word = docx.clone();
    *word.last_mut().unwrap() ^= 1;
    assert_eq!(code(read(&manifest, &word, &[fixture_key()])), "digest");
}

#[test]
fn only_the_fields_a_firm_template_allows_are_accepted() {
    assert!(resigned(|_| {}).is_ok());
    let cases: [(&str, fn(&mut Value)); 8] = [
        ("shape", |m| m["extra"] = json!(1)),
        ("schema", |m| m["schema"] = json!("firm-template/v2")),
        ("field_type", |m| m["groups"][0]["fields"][0]["type"] = json!("party")),
        ("field", |m| m["groups"][0]["fields"][0]["applies_when"] = json!({"fee_kind": ["flat"]})),
        ("field", |m| m["groups"][0]["fields"][0]["key"] = json!("Client Name")),
        ("field", |m| m["groups"][0]["fields"][0]["max_chars"] = json!(100_000)),
        ("field", |m| m["groups"][1]["fields"][1]["options"][0]["text"] = Value::Null),
        ("duplicate_key", |m| m["groups"][0]["fields"][1]["key"] = json!("client_name")),
    ];
    for (code, change) in cases {
        assert_eq!(resigned(change).unwrap_err().code, code);
    }
}

#[test]
fn a_refused_value_names_the_field_and_not_the_value() {
    let manifest = resigned(|_| {}).unwrap();
    let values = Contract::read_values(br#"{"deposit": "$5", "secret_name": "x"}"#).unwrap();
    let problems = manifest.text(&values).unwrap_err();
    let found: Vec<(&str, &str)> = problems.iter().map(|p| (p.field.as_str(), p.code)).collect();
    assert_eq!(found, [("", "unknown_field"), ("deposit", "money")]);
}
