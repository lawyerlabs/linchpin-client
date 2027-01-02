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
        self.package_with(caller, docx, |_| {})
    }

    fn package_with(&self, caller: &str, docx: &[u8], change: impl FnOnce(&mut Value)) -> Value {
        let mut manifest: Value = serde_json::from_slice(MANIFEST).unwrap();
        change(&mut manifest);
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

const CONVERSION: &str = "3f6c0a52-8f1e-4a7e-9d0b-6f3b2a1c4d5e";

type HostUpload = (String, Vec<u8>);
type HostGate = (&'static str, std::sync::mpsc::SyncSender<()>, std::sync::mpsc::Receiver<()>);

#[derive(Clone)]
pub(super) struct SyntheticHost {
    package: Value,
    calls: Arc<Mutex<Vec<&'static str>>>,
    uploads: Arc<Mutex<std::collections::BTreeMap<String, HostUpload>>>,
    corrections: Arc<Mutex<Vec<String>>>,
    gate: Arc<Mutex<Option<HostGate>>>,
    drop_next_cleanup: Arc<std::sync::atomic::AtomicBool>,
}

impl linchpin_draft_service::assistant::Hosted for SyntheticHost {
    fn call(&self, id: &str, request: linchpin_draft_service::assistant::Request<'_>) -> Option<linchpin_draft_service::assistant::Reply> {
        use linchpin_draft_service::assistant::{Reply, Request};
        use ureq::http::StatusCode;
        let gate = {
            let mut gate = self.gate.lock().unwrap();
            let matching =
                gate.as_ref().is_some_and(|(name, _, _)| matches!((*name, &request), ("read", Request::Read) | ("accept", Request::Accept(_))));
            matching.then(|| gate.take().unwrap())
        };
        if let Some((_, started, resume)) = gate {
            started.send(()).unwrap();
            resume.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        }
        let mut uploads = self.uploads.lock().unwrap();
        let (call, status, body) = match request {
            Request::Upload { name, docx } => {
                if let Some((saved_name, saved_docx)) = uploads.get(id)
                    && (saved_name != name || saved_docx != docx)
                {
                    return Some(Reply {
                        status: StatusCode::CONFLICT,
                        body: json!({"error":{"code":"conversion_exists","message":"The upload differs."}}),
                    });
                }
                uploads.insert(id.to_owned(), (name.to_owned(), docx.to_vec()));
                ("upload", StatusCode::ACCEPTED, json!({"id":id,"state":"preparing","expires_at":1800000000}))
            }
            Request::Read | Request::Message(_) | Request::Accept(_) if !uploads.contains_key(id) => {
                return Some(Reply { status: StatusCode::NOT_FOUND, body: json!({"error":{"code":"not_found","message":"No conversion."}}) });
            }
            Request::Read => ("read", StatusCode::OK, json!({"id":id,"name":uploads[id].0,"state":"ready","revision":1,"table":{"groups":[]}})),
            Request::Message(body) if body["revision"] != 1 => (
                "stale_message",
                StatusCode::CONFLICT,
                json!({"error":{"code":"revision_conflict","message":"Read the latest table."},"unknown":"ignored"}),
            ),
            Request::Message(body) => {
                self.corrections.lock().unwrap().push(body["text"].as_str().unwrap().to_owned());
                let id = if body["text"] == "Answer for another" { CONVERSION } else { id };
                ("message", StatusCode::OK, json!({"id":id,"state":"ready","revision":2,"table":{"groups":[]}}))
            }
            Request::Accept(body) => {
                assert_eq!(body, json!({"revision":2,"keep_blanks_as_text":true}));
                ("accept", StatusCode::OK, json!({"state":"accepted","package":self.package}))
            }
            Request::Cancel => {
                if self.drop_next_cleanup.swap(false, std::sync::atomic::Ordering::Relaxed) {
                    self.calls.lock().unwrap().push("cancel_unconfirmed");
                    return None;
                }
                uploads.remove(id);
                ("cancel", StatusCode::NO_CONTENT, Value::Null)
            }
        };
        self.calls.lock().unwrap().push(call);
        Some(Reply { status, body })
    }
}

fn assistant_site(valid: bool) -> (Site, SyntheticHost) {
    let signer = Signer::new(7);
    let package = signer.package(PERSON, DOCX);
    let mut hosted = SyntheticHost {
        package: json!({"template_json":package["manifest"],"signature_json":package["signature"],"template_docx":package["docx"]}),
        calls: Arc::default(),
        uploads: Arc::default(),
        corrections: Arc::default(),
        gate: Arc::default(),
        drop_next_cleanup: Arc::default(),
    };
    if !valid {
        hosted.package["signature_json"] = STANDARD.encode(b"invalid").into();
    }
    let site = Site::with_hosted(tempfile::tempdir().unwrap(), vec![signer.trusted()], Some(hosted.clone()));
    site.world().plugin = PUBLISHER;
    (site, hosted)
}

fn upload_body(text: &str, confirmed: bool) -> Value {
    json!({"caller":PERSON,"id":CONVERSION,"name":"Synthetic template","docx":STANDARD.encode(docx_with_text(text)), "confirmed":confirmed})
}

#[test]
fn assistant_screens_locally_and_checks_publisher_before_the_hosted_call() {
    let (site, host) = assistant_site(true);
    let route = "templates/conversions/upload";
    site.post(PERSON, route, upload_body("[Test Field]", false)).is(400, "invalid_input");
    site.world().plugin = ACTIVE;
    site.post(PERSON, route, upload_body("[Test Field]", true)).is(403, "not_authorized");
    site.world().plugin = PUBLISHER;
    let refusal = site.post(PERSON, route, upload_body("Dear Rowan. $120, example@example.test, 416-555-0100, K1A 0B1.", true));
    refusal.is(422, "upload_screening");
    let error = refusal.json();
    let kinds: BTreeSet<_> = error["error"]["hits"].as_array().unwrap().iter().map(|hit| hit["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, BTreeSet::from(["email", "likely_name", "money", "no_placeholder", "postal_code", "telephone"]));
    let ordinary_control = r#"</w:t></w:r><w:sdt><w:sdtPr><w:alias w:val="Fixed wording"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>Fixed wording</w:t></w:r></w:sdtContent></w:sdt><w:r><w:t>"#;
    let refusal = site.post(PERSON, route, upload_body(ordinary_control, true));
    refusal.is(422, "upload_screening");
    assert_eq!(refusal.json()["error"]["hits"][0]["kind"], "no_placeholder");
    let mut named = upload_body("[Test Field]", true);
    named["name"] = "Letter to Dr. Rowan".into();
    let refusal = site.post(PERSON, route, named);
    refusal.is(422, "upload_screening");
    assert_eq!(refusal.json()["error"]["hits"], json!([{"kind":"likely_name","place":"name of the template","sentence":"Letter to Dr. Rowan"}]));
    assert!(host.calls.lock().unwrap().is_empty());
    let named_prompt = ordinary_control.replace("<w:text/>", "<w:text/><w:showingPlcHdr/>");
    site.good(PERSON, route, upload_body(&named_prompt, true));
}

#[test]
fn assistant_uses_the_seen_revision_and_only_deletes_after_a_verified_import() {
    let (site, host) = assistant_site(true);
    let one = json!({"caller":PERSON,"id":CONVERSION});
    site.good(PERSON, "templates/conversions/upload", upload_body("[Test Field]", true));
    assert_eq!(site.good(PERSON, "templates/conversions/read", one.clone())["revision"], 1);
    site.post(OWNER, "templates/conversions/read", json!({"caller":OWNER,"id":CONVERSION})).is(404, "not_found");
    let wrong = json!({"caller":PERSON,"id":CONVERSION,"revision":5,"text":"Use one group"});
    site.post(PERSON, "templates/conversions/message", wrong).is(409, "revision_conflict");
    let edit = json!({"caller":PERSON,"id":CONVERSION,"revision":1,"text":"Use one group"});
    assert_eq!(site.good(PERSON, "templates/conversions/message", edit)["revision"], 2);
    let accept = json!({"caller":PERSON,"id":CONVERSION,"revision":2,"keep_blanks_as_text":true});
    host.drop_next_cleanup.store(true, std::sync::atomic::Ordering::Relaxed);
    let first = site.good(PERSON, "templates/conversions/accept", accept.clone());
    assert_eq!(first["cleanup_pending"], true);
    let retry = site.good(PERSON, "templates/conversions/accept", accept);
    assert_eq!(retry["id"], first["id"]);
    assert_eq!(retry["cleanup_pending"], false);
    assert_eq!(*host.calls.lock().unwrap(), ["upload", "read", "stale_message", "message", "accept", "cancel_unconfirmed", "cancel"]);
    assert_eq!(site.templates().len(), 1);
    assert!(site.templates()[0]["published_at"].is_null());

    let template = text(&first["id"]);
    site.good(PERSON, "templates/publish", json!({"caller": PERSON, "id": template}));
    host.calls.lock().unwrap().clear();
    site.world().plugin = ACTIVE;
    let id = text(&site.good(PERSON, "documents/create", create_body(&template))["id"]);
    let applied = json!({"id": id, "revision": 1, "linked_proceeding": null, "details": values("Synthetic private value"), "kept": []});
    site.good(PERSON, "documents/apply", applied);
    let exported = site.good(PERSON, "documents/export", json!({"id": id, "revision": 2, "format": "word"}));
    assert!(text_of(&exported["docx"]).contains("Synthetic private value"));
    assert!(host.calls.lock().unwrap().is_empty());

    let (refused, host) = assistant_site(false);
    refused.good(PERSON, "templates/conversions/upload", upload_body("[Test Field]", true));
    refused
        .post(PERSON, "templates/conversions/accept", json!({"caller":PERSON,"id":CONVERSION,"revision":2,"keep_blanks_as_text":true}))
        .is(422, "refused");
    assert!(refused.templates().is_empty());
    assert_eq!(*host.calls.lock().unwrap(), ["upload", "accept"]);
}

#[test]
fn assistant_ownership_survives_restart_and_conflicting_retries() {
    let (site, host) = assistant_site(true);
    let route = "templates/conversions/upload";
    let mut original = upload_body("[Original Field]", true);
    original["name"] = "Original template".into();
    site.good(PERSON, route, original.clone());

    let Site { dir, _runtime, .. } = site;
    drop(_runtime);
    let site = Site::with_hosted(dir, vec![Signer::new(7).trusted()], Some(host.clone()));
    site.world().plugin = PUBLISHER;
    let other = json!({"caller":OWNER,"id":CONVERSION});
    site.post(OWNER, "templates/conversions/read", other.clone()).is(404, "not_found");
    let mut different = upload_body("[Different Field]", true);
    different["caller"] = OWNER.into();
    different["name"] = "Other template".into();
    site.good(OWNER, route, different.clone());
    different["name"] = "Conflicting retry".into();
    site.post(OWNER, route, different).is(409, "conversion_exists");
    assert_eq!(site.good(OWNER, "templates/conversions/read", other.clone())["name"], "Other template");
    site.good(OWNER, "templates/conversions/cancel", other);
    let owner = json!({"caller":PERSON,"id":CONVERSION});
    assert_eq!(site.good(PERSON, "templates/conversions/read", owner)["name"], "Original template");
    assert_eq!(site.good(PERSON, route, original)["id"], CONVERSION);
}

fn pause_host(host: &SyntheticHost, call: &'static str) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::SyncSender<()>) {
    let (start, started) = std::sync::mpsc::sync_channel(1);
    let (resume, resumed) = std::sync::mpsc::sync_channel(1);
    *host.gate.lock().unwrap() = Some((call, start, resumed));
    (started, resume)
}

#[test]
fn assistant_rechecks_publisher_before_releasing_a_hosted_read() {
    let (site, host) = assistant_site(true);
    site.good(PERSON, "templates/conversions/upload", upload_body("[Test Field]", true));
    let (started, resume) = pause_host(&host, "read");
    std::thread::scope(|scope| {
        let result = scope.spawn(|| site.post(PERSON, "templates/conversions/read", json!({"caller":PERSON,"id":CONVERSION})));
        started.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        site.world().plugin = ACTIVE;
        resume.send(()).unwrap();
        let refused = result.join().unwrap();
        refused.is(403, "not_authorized");
        assert!(!refused.body.contains("Synthetic template"));
    });
}

#[test]
fn assistant_cancel_cannot_race_a_local_accept_commit() {
    let (site, host) = assistant_site(true);
    site.good(PERSON, "templates/conversions/upload", upload_body("[Test Field]", true));
    let (started, resume) = pause_host(&host, "accept");
    let accept = json!({"caller":PERSON,"id":CONVERSION,"revision":2,"keep_blanks_as_text":true});
    let one = json!({"caller":PERSON,"id":CONVERSION});
    std::thread::scope(|scope| {
        let result = scope.spawn(|| site.good(PERSON, "templates/conversions/accept", accept));
        started.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        let blocked = site.post(PERSON, "templates/conversions/cancel", one.clone());
        resume.send(()).unwrap();
        blocked.is(409, "conflict");
        assert_eq!(result.join().unwrap()["cleanup_pending"], false);
    });
    site.good(PERSON, "templates/conversions/cancel", one);
    assert_eq!(*host.calls.lock().unwrap(), ["upload", "accept", "cancel", "cancel"]);
    assert_eq!(site.templates().len(), 1);
}

#[test]
fn a_deleted_template_version_still_opens_and_applies_in_existing_documents() {
    let (site, signer) = site();
    let v1 = site.import(&signer);
    assert!(site.templates()[0]["version"].is_null());
    site.good(PERSON, "templates/publish", json!({"caller":PERSON, "id":v1}));
    let old_document = text(&site.good(PERSON, "documents/create", create_body(&v1))["id"]);

    let next = signer.package_with(PERSON, DOCX, |manifest| {
        manifest["groups"][0]["fields"][0]["max_chars"] = 14.into();
    });
    let v2 = text(&site.good(PERSON, "templates/import", next)["id"]);
    site.good(PERSON, "templates/publish", json!({"caller":PERSON, "id":v2, "replaces":v1}));
    let current = text(&site.good(PERSON, "documents/create", create_body(&v2))["id"]);
    let templates = site.templates();
    let previous = templates.iter().find(|row| row["id"] == v1).unwrap();
    let latest = templates.iter().find(|row| row["id"] == v2).unwrap();
    assert_eq!((previous["version"].as_u64(), latest["version"].as_u64()), (Some(1), Some(2)));
    assert_eq!(previous["can_replace"], false);
    assert_eq!(latest["can_replace"], true);
    let v3 = site.import(&signer);
    site.post(PERSON, "templates/publish", json!({"caller": PERSON, "id": v3, "replaces": v1})).is(409, "conflict");

    let one = json!({"caller":PERSON, "id":v1});
    site.post(PERSON, "templates/delete", one.clone()).is(409, "conflict");
    site.world().plugin = ACTIVE;
    site.post(PERSON, "templates/withdraw", one.clone()).is(403, "not_authorized");
    site.post(PERSON, "templates/delete", one.clone()).is(403, "not_authorized");
    assert_eq!(site.good(PERSON, "templates/read", one.clone())["version"], 1);

    site.world().plugin = PUBLISHER;
    site.good(PERSON, "templates/withdraw", one.clone());
    assert!(site.good(PERSON, "templates/read", one.clone())["withdrawn_at"].is_string());
    site.post(PERSON, "documents/create", create_body(&v1)).is(404, "not_found");
    site.world().plugin = ACTIVE;
    site.post(PERSON, "templates/read", one.clone()).is(404, "not_found");
    assert_eq!(site.templates().len(), 1);
    assert_eq!(site.templates()[0]["id"], v2);

    site.world().plugin = PUBLISHER;
    site.good(PERSON, "documents/delete", json!({"id":old_document}));
    site.good(PERSON, "templates/delete", one.clone());
    site.good(PERSON, "documents/recover", json!({"id":old_document}));
    site.good(PERSON, "templates/delete", one.clone());
    site.good(PERSON, "templates/delete", json!({"caller":PERSON, "id":v3}));
    site.post(PERSON, "templates/read", one).is(404, "not_found");
    assert_eq!(site.templates().len(), 1);

    site.world().plugin = ACTIVE;
    site.post(OWNER, "documents/read", json!({"id":old_document})).is(404, "not_found");
    let old = site.good(PERSON, "documents/read", json!({"id":old_document}));
    assert_eq!(old["document"]["template_version"], 1);
    assert_eq!(old["firm_template"]["id"], v1);
    assert_eq!(old["firm_template"]["version"], 1);
    assert_eq!(old["firm_template"]["groups"][1]["label"], "Fee");
    let copy_body = json!({"id":old_document,"revision":1,"docx":old["docx"],"sources":[]});
    site.post(OWNER, "documents/copy", copy_body.clone()).is(404, "not_found");
    site.world().plugin = EXPIRED;
    site.post(PERSON, "documents/copy", copy_body.clone()).is(403, "licence_inactive");
    site.world().plugin = ACTIVE;
    let copy = text(&site.good(PERSON, "documents/copy", copy_body)["id"]);
    assert_eq!(site.good(PERSON, "documents/read", json!({"id":copy}))["firm_template"], old["firm_template"]);
    assert_eq!(site.good(PERSON, "documents/read", json!({"id":current}))["document"]["template_version"], 2);
    let applied =
        json!({"id":old_document, "revision":1, "proceeding":null, "linked_proceeding":null, "details":values("Imre Vantongeren"), "kept":[]});
    let mut apply_current = applied.clone();
    apply_current["id"] = current.into();
    site.post(PERSON, "documents/apply", apply_current).is(422, "refused");
    site.good(PERSON, "documents/apply", applied);
    let export = site.good(PERSON, "documents/export", json!({"id":old_document, "revision":2, "format":"word"}));
    assert!(text_of(&export["docx"]).contains("Imre Vantongeren"));

    if let Some(older) = std::env::var_os("LINCHPIN_DRAFT_OLDER_READER") {
        let Site { dir, _runtime, .. } = site;
        drop(_runtime);
        let snapshot_dir = tempfile::tempdir().unwrap();
        let state = snapshot_dir.path().join("state");
        assert!(std::process::Command::new("cp").arg("-a").arg(dir.path().join("state")).arg(&state).status().unwrap().success());
        let before = snapshot(&state);
        let config = program(snapshot_dir.path(), |_| {});
        let mut child = std::process::Command::new(older).args(config.get_args()).stderr(std::process::Stdio::piped()).spawn().unwrap();
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        loop {
            if child.try_wait().unwrap().is_some() {
                break;
            }
            if Instant::now() >= deadline {
                child.kill().unwrap();
                let _ = child.wait();
                panic!("older Draft did not refuse the snapshot");
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let result = child.wait_with_output().unwrap();
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("store: store unavailable"));
        assert_eq!(snapshot(&state), before);
        eprintln!("older Draft refused the migrated snapshot without changing its bytes");
    }
}

#[test]
fn removal_requires_an_active_publisher_and_cannot_withdraw_a_pending_version() {
    let (site, signer) = site();
    let id = site.import(&signer);
    let body = json!({"caller":PERSON,"id":id});
    site.post(PERSON, "templates/withdraw", body.clone()).is(409, "conflict");
    site.world().plugin = Some(PluginAccess { access: true, licence_active: false, templates: true });
    site.post(PERSON, "templates/withdraw", body.clone()).is(403, "licence_inactive");
    site.post(PERSON, "templates/delete", body.clone()).is(403, "licence_inactive");
    site.world().plugin = PUBLISHER;
    site.good(PERSON, "templates/publish", body.clone());
    site.good(PERSON, "templates/withdraw", body.clone());
    site.good(PERSON, "templates/withdraw", body);
}

#[test]
fn repeated_removal_reclaims_space_without_disabling_the_visible_limit() {
    let (site, signer) = site();
    let package = signer.package(PERSON, DOCX);
    let templates = site.dir.path().join("state/templates");
    for _ in 0..201 {
        let id = text(&site.good(PERSON, "templates/import", package.clone())["id"]);
        site.good(PERSON, "templates/delete", json!({"caller":PERSON,"id":id}));
    }
    assert!(site.templates().is_empty());
    assert_eq!(std::fs::read_dir(&templates).unwrap().count(), 1, "only the audit directory remains");
    let mut first = None;
    for _ in 0..200 {
        let id = text(&site.good(PERSON, "templates/import", package.clone())["id"]);
        first.get_or_insert(id);
    }
    let refused = site.post(PERSON, "templates/import", package.clone());
    refused.is(422, "refused");
    assert_eq!(refused.json()["error"]["reason"], "too_many_templates");
    site.good(PERSON, "templates/delete", json!({"caller":PERSON,"id":first.unwrap()}));
    site.good(PERSON, "templates/import", package);
    assert_eq!(site.templates().len(), 200);
}

#[test]
fn removing_an_unused_successor_keeps_the_visible_predecessor_from_forking() {
    let (site, signer) = site();
    let parent = site.import(&signer);
    let child = site.import(&signer);
    site.good(PERSON, "templates/publish", json!({"caller":PERSON,"id":parent}));
    site.good(PERSON, "templates/publish", json!({"caller":PERSON,"id":child,"replaces":parent}));
    site.good(PERSON, "templates/withdraw", json!({"caller":PERSON,"id":child}));
    site.good(PERSON, "templates/delete", json!({"caller":PERSON,"id":child}));
    assert!(!site.dir.path().join("state/templates").join(format!("{child}.package")).exists());
    let retry = site.import(&signer);
    site.post(PERSON, "templates/publish", json!({"caller":PERSON,"id":retry,"replaces":parent})).is(409, "conflict");
}

#[test]
fn assistant_message_screens_forbidden_text() {
    let (site, _host) = assistant_site(true);
    site.good(PERSON, "templates/conversions/upload", upload_body("[Test Field]", true));
    let msg = json!({"caller":PERSON,"id":CONVERSION,"revision":1,"text":"Dear John. My email is test@example.test and I charge $120/hr."});
    let refusal = site.post(PERSON, "templates/conversions/message", msg);
    refusal.is(422, "message_screening");
    let body = refusal.json();
    let hits = body["error"]["hits"].as_array().unwrap();
    let kinds: std::collections::BTreeSet<_> = hits.iter().map(|h| h["kind"].as_str().unwrap()).collect();
    assert!(kinds.contains("email"), "expected email hit, got: {kinds:?}");
    assert!(kinds.contains("money"), "expected money hit, got: {kinds:?}");
    assert!(kinds.contains("likely_name"), "expected likely_name hit, got: {kinds:?}");
}

#[test]
fn assistant_message_passes_clean_text() {
    let (site, host) = assistant_site(true);
    site.good(PERSON, "templates/conversions/upload", upload_body("[Test Field]", true));
    let msg = json!({"caller":PERSON,"id":CONVERSION,"revision":1,"text":"Use one group"});
    let reply = site.good(PERSON, "templates/conversions/message", msg);
    assert_eq!(reply["revision"], 2, "message should succeed with clean text");
    assert_eq!(*host.corrections.lock().unwrap(), ["Use one group"]);
    // The host did the work, but its answer is for a different conversion.
    let odd = json!({"caller":PERSON,"id":CONVERSION,"revision":1,"text":"Answer for another"});
    assert_eq!(site.post(PERSON, "templates/conversions/message", odd).json()["error"]["code"], "outcome_unknown");
}

const PNG_1X1: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 4, 0, 0, 0, 181, 28, 12, 2, 0, 0, 0, 11, 73, 68, 65, 84,
    120, 218, 99, 252, 95, 15, 0, 3, 3, 2, 0, 239, 162, 167, 91, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

const LETTERHEAD_ID: &str = "4a5b6c7d-8e9f-4a1b-9c2d-3e4f5a6b7c8d";

/// A file with a picture and a telephone number in the header, a placeholder
/// in the body, and document properties.
fn letterhead_docx() -> Vec<u8> {
    letterhead_docx_with_phone("416-555-0100")
}

fn letterhead_docx_with_phone(phone: &str) -> Vec<u8> {
    let types = "<?xml version=\"1.0\"?><Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
        <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
        <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
        <Default Extension=\"png\" ContentType=\"image/png\"/>\
        <Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/>\
        <Override PartName=\"/word/header1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml\"/>\
        <Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/></Types>";
    let rels = "<?xml version=\"1.0\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
        <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/>\
        <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/></Relationships>";
    let document_rels = "<?xml version=\"1.0\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
        <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/header\" Target=\"header1.xml\"/>\
        <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"media/image1.png\"/></Relationships>";
    let doc = "<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body>\
        <w:p><w:r><w:t>[Test Field]</w:t></w:r></w:p></w:body></w:document>";
    let header = format!(
        "<w:hdr xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">\
        <w:p><w:r><w:t>Call {phone}</w:t></w:r></w:p></w:hdr>"
    );
    let core = "<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\">\
        <dc:creator>Synthetic Author</dc:creator></cp:coreProperties>";
    zip_bytes(&[
        ("[Content_Types].xml", types.as_bytes().to_vec()),
        ("_rels/.rels", rels.as_bytes().to_vec()),
        ("word/document.xml", doc.as_bytes().to_vec()),
        ("word/_rels/document.xml.rels", document_rels.as_bytes().to_vec()),
        ("word/header1.xml", header.as_bytes().to_vec()),
        ("word/media/image1.png", PNG_1X1.to_vec()),
        ("docProps/core.xml", core.as_bytes().to_vec()),
    ])
}

fn letterhead_body() -> Value {
    json!({"caller": PERSON, "id": LETTERHEAD_ID, "name": "Synthetic letterhead", "docx": STANDARD.encode(letterhead_docx()), "confirmed": true})
}

fn confirm_of(answer: &Answer) -> String {
    let value = answer.json()["error"]["confirm"].as_str().unwrap_or_else(|| panic!("no confirm in {}", answer.body)).to_owned();
    assert!(value.len() == 64 && value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)), "{value}");
    value
}

#[test]
fn a_letterhead_is_refused_with_a_confirm_and_nothing_leaves() {
    let (site, host) = assistant_site(true);
    let refusal = site.post(PERSON, "templates/conversions/upload", letterhead_body());
    refusal.is(422, "upload_screening");
    let body = refusal.json();
    let kinds: BTreeSet<_> = body["error"]["hits"].as_array().unwrap().iter().map(|hit| hit["kind"].as_str().unwrap()).collect();
    assert!(kinds.contains("picture") && kinds.contains("telephone"), "{kinds:?}");
    let confirm = confirm_of(&refusal);
    assert!(host.calls.lock().unwrap().is_empty());

    let mut confirmed = letterhead_body();
    confirmed["confirmed_finds"] = confirm.into();
    site.good(PERSON, "templates/conversions/upload", confirmed);
    assert_eq!(*host.calls.lock().unwrap(), ["upload"]);
    let uploads = host.uploads.lock().unwrap();
    let (_, sent) = uploads.values().next().unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(sent.clone())).unwrap();
    let names: Vec<_> = (0..archive.len()).map(|i| archive.by_index(i).unwrap().name().unwrap().into_owned()).collect();
    assert!(!names.iter().any(|name| name.starts_with("docProps/")), "{names:?}");
}

#[test]
fn a_confirm_value_binds_to_the_file_name_and_id() {
    let (site, host) = assistant_site(true);
    let confirm = confirm_of(&site.post(PERSON, "templates/conversions/upload", letterhead_body()));
    let try_with = |change: &dyn Fn(&mut Value)| {
        let mut body = letterhead_body();
        change(&mut body);
        body["confirmed_finds"] = confirm.clone().into();
        site.post(PERSON, "templates/conversions/upload", body).is(422, "upload_screening");
        assert!(host.calls.lock().unwrap().is_empty());
    };
    try_with(&|body| body["name"] = "Another name".into());
    try_with(&|body| body["id"] = CONVERSION.into());
    try_with(&|body| {
        body["docx"] = STANDARD.encode(letterhead_docx_with_phone("416-555-0199")).into();
    });
    // The list is the same, but the file is not.
    let same_list = |text: &str| {
        let mut body = letterhead_body();
        body["docx"] = STANDARD
            .encode(docx_with_text(&format!(
                "<w:p><w:r><w:t>[Test Field] test@example.test</w:t></w:r></w:p><w:p><w:r><w:t>{text}</w:t></w:r></w:p>"
            )))
            .into();
        body
    };
    let first = site.post(PERSON, "templates/conversions/upload", same_list("One."));
    let mut other = same_list("Two.");
    other["confirmed_finds"] = confirm_of(&first).into();
    let second = site.post(PERSON, "templates/conversions/upload", other);
    second.is(422, "upload_screening");
    assert_eq!(first.json()["error"]["hits"], second.json()["error"]["hits"]);
    // A file with no finds needs no value, so a value is for a different file.
    let mut clean = upload_body("[Test Field]", true);
    clean["confirmed_finds"] = confirm.clone().into();
    assert_eq!(site.post(PERSON, "templates/conversions/upload", clean).status, 400);
    assert!(host.calls.lock().unwrap().is_empty());
}

#[test]
fn stopping_finds_have_no_confirm_and_refuse_even_with_a_made_up_value() {
    let (site, host) = assistant_site(true);
    let tracked = docx_with_text(
        "<w:p><w:r><w:rPr><w:rPrChange w:id=\"1\" w:author=\"Synthetic Author\" w:date=\"2027-01-01T00:00:00Z\"/></w:rPr><w:t>[Test Field] test@example.test</w:t></w:r></w:p>",
    );
    let mut body = upload_body("[Test Field]", true);
    body["docx"] = STANDARD.encode(tracked).into();
    body["confirmed_finds"] = "0".repeat(64).into();
    let refusal = site.post(PERSON, "templates/conversions/upload", body);
    refusal.is(422, "upload_screening");
    // One find that stops the file is sufficient, also with a find that a person can confirm.
    let hits = refusal.json()["error"]["hits"].clone();
    for kind in ["tracked_change", "email"] {
        assert!(hits.as_array().unwrap().iter().any(|hit| hit["kind"] == kind), "{hits}");
    }
    assert!(refusal.json()["error"].get("confirm").is_none());

    let mut body = upload_body("No placeholder here.", true);
    body["confirmed_finds"] = "0".repeat(64).into();
    let refusal = site.post(PERSON, "templates/conversions/upload", body);
    refusal.is(422, "upload_screening");
    assert!(refusal.json()["error"].get("confirm").is_none());
    assert!(host.calls.lock().unwrap().is_empty());
}

#[test]
fn a_correction_is_refused_then_sent_with_its_confirm_value() {
    let (site, host) = assistant_site(true);
    site.good(PERSON, "templates/conversions/upload", upload_body("[Test Field]", true));
    let message = |text: &str, confirm: Option<&str>| {
        let mut body = json!({"caller":PERSON,"id":CONVERSION,"revision":1,"text":text});
        if let Some(value) = confirm {
            body["confirmed_finds"] = value.into();
        }
        body
    };
    let text = "Use one group for test@example.test";
    let refusal = site.post(PERSON, "templates/conversions/message", message(text, None));
    refusal.is(422, "message_screening");
    assert_eq!(*host.calls.lock().unwrap(), ["upload"]);
    let confirm = confirm_of(&refusal);
    site.good(PERSON, "templates/conversions/message", message(text, Some(&confirm)));
    assert_eq!(*host.calls.lock().unwrap(), ["upload", "message"]);
    assert_eq!(*host.corrections.lock().unwrap(), [text]);

    // A changed correction with the old value is refused again.
    let (site, host) = assistant_site(true);
    site.good(PERSON, "templates/conversions/upload", upload_body("[Test Field]", true));
    let confirm = confirm_of(&site.post(PERSON, "templates/conversions/message", message(text, None)));
    site.post(PERSON, "templates/conversions/message", message("Use one group for other@example.test", Some(&confirm))).is(422, "message_screening");
    let mut later = message(text, Some(&confirm));
    later["revision"] = 2.into();
    site.post(PERSON, "templates/conversions/message", later).is(422, "message_screening");
    assert_eq!(*host.calls.lock().unwrap(), ["upload"]);
}
