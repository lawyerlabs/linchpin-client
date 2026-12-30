//! Firm templates: import, review, publish, and documents made from one.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use linchpin_draft_contract::firm::{SIGNATURE_DOMAIN, TrustedKey};
use ring::signature::{Ed25519KeyPair, KeyPair as _};
use sha2::{Digest as _, Sha256};

use super::*;

const PUBLISHER: Option<PluginAccess> = Some(PluginAccess { access: true, licence_active: true, templates: true });
/// The synthetic package of the contract.
const DOCX: &[u8] = include_bytes!("../../../../../../linchpin/contracts/draft/fixtures/firm-template/template.docx");
const MANIFEST: &[u8] = include_bytes!("../../../../../../linchpin/contracts/draft/fixtures/firm-template/template.json");

/// A key that only this test run has.
struct Signer(Ed25519KeyPair);

impl Signer {
    fn new(seed: u8) -> Self {
        Self(Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).unwrap())
    }
    fn trusted(&self) -> TrustedKey {
        TrustedKey { id: "unit".to_owned(), key: self.0.public_key().as_ref().try_into().unwrap() }
    }
    /// The body of an import request, with the manifest made to agree with `docx`.
    fn package(&self, caller: &str, docx: &[u8]) -> Value {
        let mut manifest: Value = serde_json::from_slice(MANIFEST).unwrap();
        let digest: String = Sha256::digest(docx).iter().map(|b| format!("{b:02x}")).collect();
        manifest["document"] = json!({"sha256": digest, "bytes": docx.len()});
        let manifest = serde_json::to_vec(&manifest).unwrap();
        let signature = self.0.sign(&[SIGNATURE_DOMAIN, &manifest].concat());
        let signature = json!({"key_id": "unit", "signature": URL_SAFE_NO_PAD.encode(signature.as_ref())}).to_string();
        json!({"caller": caller, "manifest": STANDARD.encode(manifest), "signature": STANDARD.encode(signature), "docx": STANDARD.encode(docx)})
    }
}

fn site() -> (Site, Signer) {
    let signer = Signer::new(7);
    let site = Site::trusting(vec![signer.trusted()]);
    site.world().plugin = PUBLISHER;
    (site, signer)
}

fn values(name: &str) -> Value {
    json!({"client_name": name, "deposit": "1500.00", "fee_kind": "flat"})
}

fn create_body(template: &str) -> Value {
    json!({"owner": PERSON, "proceeding": null, "template": format!("firm-{template}"), "details": values("Rowan Ellery"), "kept": []})
}

fn text_of(docx: &Value) -> String {
    let bytes = STANDARD.decode(docx.as_str().unwrap()).unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut xml = String::new();
    archive.by_name("word/document.xml").unwrap().read_to_string(&mut xml).unwrap();
    xml
}

impl Site {
    /// Imports as the publisher and gives the template ID.
    fn import(&self, signer: &Signer) -> String {
        text(&self.good(PERSON, "templates/import", signer.package(PERSON, DOCX))["id"])
    }
    fn templates(&self) -> Vec<Value> {
        self.good(PERSON, "templates/list", json!({"caller": PERSON}))["templates"].as_array().unwrap().clone()
    }
}

#[test]
fn a_published_template_makes_a_document_that_apply_and_export_fill() {
    let (site, signer) = site();
    let template = site.import(&signer);
    site.good(PERSON, "templates/publish", json!({"caller": PERSON, "id": template}));

    // Staff without the tick use it.
    site.world().plugin = ACTIVE;
    assert_eq!(site.templates()[0]["name"], "Retainer agreement (synthetic)");
    let read = site.good(PERSON, "templates/read", json!({"caller": PERSON, "id": template}));
    assert_eq!(read["groups"][1]["label"], "Fee");
    assert!(read["sections"].to_string().contains(r#""field":"deposit""#));
    assert_eq!(read["groups"][1]["fields"][1]["options"][1]["label"], "Flat");

    let id = text(&site.good(PERSON, "documents/create", create_body(&template))["id"]);
    let document = site.good(PERSON, "documents/read", json!({"id": id}));
    assert!(text_of(&document["docx"]).contains("Rowan Ellery"));
    assert_eq!(document["document"]["template"], format!("firm-{template}"));
    assert_eq!(document["document"]["template_name"], "Retainer agreement (synthetic)");
    assert!(document["document"]["missing"].as_u64().unwrap() > 0);

    let applied = json!({"id": id, "revision": 1, "proceeding": null, "linked_proceeding": null, "details": values("Imre Vantongeren"), "kept": []});
    assert_eq!(site.good(PERSON, "documents/apply", applied)["disconnected"], json!([]));
    let exported = site.good(PERSON, "documents/export", json!({"id": id, "revision": 2, "format": "word"}));
    let body = text_of(&exported["docx"]);
    assert!(body.contains("Imre Vantongeren") && !body.contains("Rowan Ellery"), "{body}");
}

#[test]
fn only_a_publisher_imports_publishes_and_sees_a_template_that_waits() {
    let (site, signer) = site();
    let template = site.import(&signer);

    site.world().plugin = ACTIVE;
    site.post(PERSON, "templates/import", signer.package(PERSON, DOCX)).is(403, "not_authorized");
    site.post(PERSON, "templates/publish", json!({"caller": PERSON, "id": template})).is(403, "not_authorized");
    site.post(PERSON, "templates/read", json!({"caller": PERSON, "id": template})).is(404, "not_found");
    assert_eq!(site.templates(), Vec::<Value>::new());
    // It makes no document until it is published.
    site.post(PERSON, "documents/create", create_body(&template)).is(404, "not_found");

    // Another person's ID in the body gets nothing.
    site.world().plugin = PUBLISHER;
    site.post(PERSON, "templates/publish", json!({"caller": OWNER, "id": template})).is(403, "not_authorized");
    site.post(PERSON, "templates/import", signer.package(OWNER, DOCX)).is(403, "not_authorized");
}

#[test]
fn a_package_is_refused_with_its_reason_and_nothing_is_stored() {
    let reason = |site: &Site, body: Value| {
        let answer = site.post(PERSON, "templates/import", body);
        answer.is(422, "refused");
        assert_eq!(site.templates(), Vec::<Value>::new());
        text(&answer.json()["error"]["reason"])
    };
    let signer = Signer::new(7);
    let without_keys = Site::new();
    without_keys.world().plugin = PUBLISHER;
    assert_eq!(reason(&without_keys, signer.package(PERSON, DOCX)), "no_trusted_key");

    let (site, _) = site();
    assert_eq!(reason(&site, Signer::new(8).package(PERSON, DOCX)), "signature");
    let mut changed = signer.package(PERSON, DOCX);
    changed["docx"] = STANDARD.encode([DOCX, b"x"].concat()).into();
    assert_eq!(reason(&site, changed), "digest");

    // A signed file with a macro: the Draft upload check refuses it.
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(DOCX)).unwrap();
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for i in 0..archive.len() {
        out.raw_copy_file(archive.by_index_raw(i).unwrap()).unwrap();
    }
    out.start_file("word/vbaProject.bin", zip::write::SimpleFileOptions::default()).unwrap();
    out.write_all(b"synthetic").unwrap();
    let macros = out.finish().unwrap().into_inner();
    assert_ne!(reason(&site, signer.package(PERSON, &macros)), "");
}

#[test]
fn a_template_is_encrypted_at_rest_and_needs_an_active_licence_to_publish() {
    let (site, signer) = site();
    let template = site.import(&signer);
    for (path, bytes) in snapshot(site.dir.path()) {
        assert!(!bytes.windows(18).any(|w| w == b"Retainer agreement"), "{}", path.display());
    }
    site.world().plugin = Some(PluginAccess { access: true, licence_active: false, templates: true });
    site.post(PERSON, "templates/publish", json!({"caller": PERSON, "id": template})).is(403, "licence_inactive");
    site.post(PERSON, "templates/import", signer.package(PERSON, DOCX)).is(403, "licence_inactive");
}

#[test]
fn apply_does_not_replace_text_that_staff_typed_in_a_field_without_a_confirmation() {
    let (site, signer) = site();
    let template = site.import(&signer);
    site.good(PERSON, "templates/publish", json!({"caller": PERSON, "id": template}));
    let id = text(&site.good(PERSON, "documents/create", create_body(&template))["id"]);
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(
        STANDARD.decode(site.good(PERSON, "documents/read", json!({"id": id}))["docx"].as_str().unwrap()).unwrap(),
    ))
    .unwrap();
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let name = entry.name().unwrap().into_owned();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        if name == "word/document.xml" {
            bytes = String::from_utf8(bytes).unwrap().replace("Rowan Ellery", "Rowan Ellery (note)").into_bytes();
        }
        out.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        out.write_all(&bytes).unwrap();
    }
    let typed = STANDARD.encode(out.finish().unwrap().into_inner());
    site.good(PERSON, "documents/save", json!({"id": id, "revision": 1, "kind": "manual", "docx": typed}));

    let mut apply =
        json!({"id": id, "revision": 2, "proceeding": null, "linked_proceeding": null, "details": values("Imre Vantongeren"), "kept": []});
    let refused = site.post(PERSON, "documents/apply", apply.clone());
    refused.is(422, "refused");
    assert_eq!(refused.json()["error"]["reason"], "edited_fields");
    assert_eq!(refused.json()["error"]["at"], "client_name");
    assert!(text_of(&site.good(PERSON, "documents/read", json!({"id": id}))["docx"]).contains("(note)"));

    apply["replace_edited"] = true.into();
    site.good(PERSON, "documents/apply", apply);
    assert!(!text_of(&site.good(PERSON, "documents/read", json!({"id": id}))["docx"]).contains("(note)"));
}

#[test]
fn publish_checks_the_signature_again_with_the_keys_of_now() {
    let (site, signer) = site();
    let template = site.import(&signer);
    // The key that signed the package is not trusted any more.
    let site = site.restart_trusting(vec![Signer::new(8).trusted()]);
    site.post(PERSON, "templates/publish", json!({"caller": PERSON, "id": template})).is(422, "refused");
    assert_eq!(site.templates()[0]["published_at"], Value::Null);
}
