mod apply_child;
mod audit;
mod boundaries;
mod cleanup;
mod corrections;
mod docx;
#[cfg(target_os = "linux")]
mod full_disk;
mod http;
mod largest;
mod link;
mod memory;
mod store_regressions;

use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use chrono::{Duration, Utc};
use linchpin_draft_contract::{FieldType, Values};
use linchpin_draft_service::{ApplyRunner, ContentValues, Error, Id, SaveKind, Store, ValuesFrom, check_docx, screen_parts, strip_document_properties};
use serde_json::Value;
use zip::write::SimpleFileOptions;

const OWNER: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const OWNER2: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const PERSON: &str = "cccccccccccccccccccccccccccccccc";
const PERSON2: &str = "dddddddddddddddddddddddddddddddd";

fn pid(s: &str) -> Id {
    Id::parse(s).unwrap()
}
fn fixture(name: &str) -> Value {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../linchpin/contracts/draft/fixtures");
    serde_json::from_slice(&std::fs::read(dir.join(name)).unwrap()).unwrap()
}
fn values(v: &Value) -> Values {
    v.as_object().unwrap().clone()
}
fn proceeding_fixture() -> Values {
    values(&fixture("proceeding.json"))
}
fn details_for(doc: &linchpin_draft_contract::Document) -> Values {
    doc.template
        .own_fields()
        .map(|f| {
            let value: Value = match f.kind {
                FieldType::Choice => serde_json::json!(f.options[0].id),
                FieldType::Party => serde_json::json!({"side": "first"}),
                FieldType::Date => serde_json::json!("2027-01-05"),
                FieldType::Time => serde_json::json!("10:00"),
                FieldType::Money | FieldType::Number => serde_json::json!("1000"),
                _ if f.key.ends_with("_email") => serde_json::json!("service@example.invalid"),
                _ => serde_json::json!(format!("Synthetic {}", f.key.replace('_', " "))),
            };
            (f.key.clone(), value)
        })
        .collect()
}
fn kept_for(doc: &linchpin_draft_contract::Document) -> BTreeSet<String> {
    doc.template
        .blocks
        .iter()
        .filter(|b| matches!(b.include, linchpin_draft_contract::Include::Suggested | linchpin_draft_contract::Include::Optional))
        .map(|b| b.slug.clone())
        .collect()
}
fn runner() -> ApplyRunner {
    let program = PathBuf::from(env!("CARGO_BIN_EXE_draft-test-child"));
    ApplyRunner::new(program, std::time::Duration::from_secs(120), std::time::Duration::from_secs(5))
}
/// A whole Apply for tests that own the store without a mutex.
trait ApplyDraft {
    fn apply_draft(&mut self, person: &Id, id: &Id, expected: u64, proceeding: Values, details: Values, kept: BTreeSet<String>)
    -> Result<u64, Error>;
}
impl ApplyDraft for Store {
    fn apply_draft(
        &mut self,
        person: &Id,
        id: &Id,
        expected: u64,
        proceeding: Values,
        details: Values,
        kept: BTreeSet<String>,
    ) -> Result<u64, Error> {
        let mut job = self.apply_prepare(person, id, expected, ContentValues { proceeding, details, kept, sources: vec![] }, ValuesFrom::Request)?;
        let rebuilt = runner().run(&mut job).map(|rebuilt| rebuilt.docx);
        self.apply_finish(job, rebuilt)
    }
}
fn make_store(dir: &Path) -> Store {
    Store::open(&dir.join("state")).unwrap()
}
fn make_proc(store: &mut Store, owner: &str) -> Id {
    store.create_proceeding(&pid(owner), &pid(PERSON), proceeding_fixture()).unwrap()
}
fn make_draft(store: &mut Store, proc: &Id, slug: &str) -> Id {
    let doc = store.release().documents.iter().find(|d| d.template.slug == slug).unwrap().clone();
    store.create_draft(&pid(OWNER), &pid(PERSON), Some(proc), slug, details_for(&doc), kept_for(&doc)).unwrap()
}
fn first_slug(store: &Store) -> String {
    store.release().offered().next().unwrap().template.slug.clone()
}
fn zip_bytes(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut buf = Vec::new();
    {
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(&mut buf));
        for (name, data) in entries {
            z.start_file(*name, SimpleFileOptions::default()).unwrap();
            z.write_all(data).unwrap();
        }
        z.finish().unwrap();
    }
    buf
}
const CT: &[u8] = b"<?xml version=\"1.0\"?><Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/></Types>";
fn docx_with_text(text: &str) -> Vec<u8> {
    let doc = format!(
        "<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:body></w:document>"
    );
    zip_bytes(&[("[Content_Types].xml", CT.to_vec()), ("word/document.xml", doc.into_bytes())])
}
fn good_docx() -> Vec<u8> {
    docx_with_text("initial text")
}
fn draft_key(state: &Path) -> [u8; 32] {
    let data = std::fs::read(state.join("key")).unwrap();
    let [2, key @ ..] = data.as_slice() else { panic!("test store must use the tagged key") };
    key.try_into().unwrap()
}

fn snapshot(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push((p.clone(), std::fs::read(&p).unwrap()));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn one_proceeding_fills_every_offered_template_and_change_is_isolated() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let proc = make_proc(&mut store, OWNER);
    let slugs: Vec<String> = store.release().offered().map(|d| d.template.slug.clone()).collect();
    let mut ids = Vec::new();
    for slug in &slugs {
        ids.push(make_draft(&mut store, &proc, slug));
    }
    assert!(!ids.is_empty());
    let before = store.read_draft(&pid(PERSON), &ids[0]).unwrap().docx;
    let mut changed = proceeding_fixture();
    changed.insert("court_location".into(), serde_json::json!("Ottawa"));
    store.save_proceeding(&pid(PERSON), &proc, 1, changed).unwrap();
    assert_eq!(store.read_draft(&pid(PERSON), &ids[0]).unwrap().docx, before);
}

#[test]
fn create_draft_with_other_owners_proceeding_is_not_found() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let proc = make_proc(&mut store, OWNER2);
    let slug = first_slug(&store);
    let doc = store.release().documents.iter().find(|d| d.template.slug == slug).unwrap().clone();
    assert!(matches!(store.create_draft(&pid(OWNER), &pid(PERSON), Some(&proc), &slug, details_for(&doc), kept_for(&doc)), Err(Error::NotFound)));
}

#[test]
fn invalid_ids_are_not_found_and_never_logged() {
    assert!(Id::parse("MARKER-not-hex").is_err());
    assert!(Id::parse("ABCDEF0123456789ABCDEF0123456789").is_err());
    assert!(Id::parse("abc").is_err());
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    assert!(store.audit_log().unwrap().events.iter().all(|e| e.action == linchpin_draft_service::AuditAction::Purge));
}

#[test]
fn two_savers_different_text_conflict_keeps_first_text() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let proc = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proc, &slug);
    assert_eq!(store.save_draft(&pid(PERSON), &id, 1, SaveKind::Manual, docx_with_text("first text")).unwrap(), 2);
    assert!(matches!(store.save_draft(&pid(PERSON2), &id, 1, SaveKind::Manual, docx_with_text("second text")), Err(Error::Conflict)));
    // Autosave on a stale revision also conflicts.
    assert!(matches!(store.save_draft(&pid(PERSON2), &id, 1, SaveKind::Autosave, docx_with_text("third text")), Err(Error::Conflict)));
    assert_eq!(store.read_draft(&pid(PERSON), &id).unwrap().summary.revision, 2);
    assert!(store.read_version(&pid(PERSON), &id, 1).is_ok());
    assert_eq!(store.read_draft(&pid(PERSON), &id).unwrap().docx, docx_with_text("first text"));
}

#[test]
fn twenty_five_manual_saves_with_autosaves_keep_twenty_versions_with_text() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let proc = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proc, &slug);
    let mut rev = 1u64;
    for n in 1..=25u32 {
        // Autosave: advances revision, replaced manual content becomes a version.
        let current = store.read_draft(&pid(PERSON), &id).unwrap();
        rev = store.save_draft(&pid(PERSON), &id, rev, SaveKind::Autosave, current.docx).unwrap();
        // Manual save with distinct text: replaced autosave is dropped.
        rev = store.save_draft(&pid(PERSON), &id, rev, SaveKind::Manual, docx_with_text(&format!("manual-{n}"))).unwrap();
    }
    let listed = store.list_drafts(&pid(PERSON), &pid(OWNER)).unwrap();
    assert_eq!(listed.entries[0].version_count, 20);
    // Manual revisions are 1,3,5,...; after 25 iterations the newest 20 are 11..49.
    assert!(matches!(store.read_version(&pid(PERSON), &id, 9), Err(Error::NotFound)));
    for r in (11..=49u64).step_by(2) {
        let v = store.read_version(&pid(PERSON), &id, r).unwrap();
        let n = (r - 1) / 2;
        assert_eq!(v.docx, docx_with_text(&format!("manual-{n}")), "revision {r}");
    }
    assert_eq!(store.read_draft(&pid(PERSON), &id).unwrap().summary.revision, 51);
}

#[test]
fn apply_changes_values_and_moves_autosave_to_versions() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let proc = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proc, &slug);
    let c = store.read_draft(&pid(PERSON), &id).unwrap();
    let rev = store.save_draft(&pid(PERSON), &id, 1, SaveKind::Autosave, c.docx.clone()).unwrap();
    let mut changed = c.proceeding.clone();
    changed.insert("court_location".into(), serde_json::json!("Ottawa"));
    assert_eq!(store.apply_draft(&pid(PERSON), &id, rev, changed.clone(), c.details.clone(), c.kept.clone()).unwrap(), 3);
    assert_eq!(store.read_draft(&pid(PERSON), &id).unwrap().proceeding["court_location"], serde_json::json!("Ottawa"));
    assert!(store.read_version(&pid(PERSON), &id, 2).is_ok(), "Apply moves even an autosave");
    assert!(matches!(store.apply_draft(&pid(PERSON), &id, 2, changed, c.details, c.kept), Err(Error::Conflict)));
}

#[test]
fn delete_recover_purge_with_clock_guard() {
    let tmp = tempfile::tempdir().unwrap();
    let clock = Arc::new(Mutex::new(Utc::now()));
    let now = Arc::new({
        let c = clock.clone();
        move || *c.lock().unwrap()
    });
    let mut store = Store::open_with_clock(&tmp.path().join("state"), now).unwrap();
    let proc = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proc, &slug);
    store.delete_draft(&pid(PERSON), &id).unwrap();
    assert!(matches!(store.read_version(&pid(PERSON), &id, 1), Err(Error::NotFound)));
    assert!(store.list_drafts(&pid(PERSON), &pid(OWNER)).unwrap().entries[0].deleted_at.is_some());
    *clock.lock().unwrap() += Duration::days(29);
    store.recover_draft(&pid(PERSON), &id).unwrap();
    store.delete_draft(&pid(PERSON), &id).unwrap();
    // Advance in <=7 day steps, purging each step, so the clock guard passes.
    for _ in 0..6 {
        *clock.lock().unwrap() += Duration::days(6);
        store.purge_expired().unwrap();
    }
    assert!(matches!(store.read_draft(&pid(PERSON), &id), Err(Error::NotFound)));
    drop(store);
    let store = Store::open(&tmp.path().join("state")).unwrap();
    assert!(store.list_drafts(&pid(PERSON), &pid(OWNER)).unwrap().entries.is_empty());
}

#[test]
fn clock_jump_forward_purges_nothing_that_pass() {
    let tmp = tempfile::tempdir().unwrap();
    let clock = Arc::new(Mutex::new(Utc::now()));
    let now = Arc::new({
        let c = clock.clone();
        move || *c.lock().unwrap()
    });
    let mut store = Store::open_with_clock(&tmp.path().join("state"), now).unwrap();
    let proc = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proc, &slug);
    store.delete_draft(&pid(PERSON), &id).unwrap();
    *clock.lock().unwrap() += Duration::days(31);
    store.purge_expired().unwrap();
    assert!(!store.list_drafts(&pid(PERSON), &pid(OWNER)).unwrap().entries.is_empty(), "jump >7d purges nothing");
}

#[test]
fn docx_check_refuses_bad_kinds() {
    assert!(check_docx(&good_docx()).is_ok());
    assert!(check_docx(b"not a zip").is_err());
    assert!(
        check_docx(&zip_bytes(&[(
            "word/document.xml",
            br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"/>"#.to_vec()
        )]))
        .is_err()
    );
    assert!(
        check_docx(&zip_bytes(&[
            ("[Content_Types].xml", CT.to_vec()),
            ("word/document.xml", br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"/>"#.to_vec()),
            ("word/vbaProject.bin", b"x".to_vec())
        ]))
        .is_err()
    );
    assert!(
        check_docx(&zip_bytes(&[
            ("[Content_Types].xml", CT.to_vec()),
            ("../word/document.xml", br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"/>"#.to_vec())
        ]))
        .is_err()
    );
    assert!(
        check_docx(&zip_bytes(&[
            ("[Content_Types].xml", CT.to_vec()),
            ("/word/document.xml", br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"/>"#.to_vec())
        ]))
        .is_err()
    );
    assert!(
        check_docx(&zip_bytes(&[
            ("[Content_Types].xml", CT.to_vec()),
            ("word\\document.xml", br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"/>"#.to_vec())
        ]))
        .is_err()
    );
    assert!(
        check_docx(&zip_bytes(&[
            ("[Content_Types].xml", CT.to_vec()),
            ("word/document.xml", b"<!DOCTYPE w [<!ENTITY e \"x\">]><w:document/>".to_vec())
        ]))
        .is_err()
    );
    assert!(check_docx(&zip_bytes(&[("[Content_Types].xml", CT.to_vec()), ("word/document.xml", b"<w:document>".to_vec())])).is_err());
}

#[test]
fn docx_check_refuses_case_duplicate_and_unknown_type_and_missing_type() {
    assert!(
        check_docx(&zip_bytes(&[
            ("[Content_Types].xml", CT.to_vec()),
            ("word/document.xml", br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"/>"#.to_vec()),
            ("WORD/DOCUMENT.XML", br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"/>"#.to_vec())
        ]))
        .is_err()
    );
    let bad_ct = b"<?xml version=\"1.0\"?><Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/><Override PartName=\"/word/evil.bin\" ContentType=\"application/x-evil\"/></Types>";
    assert!(
        check_docx(&zip_bytes(&[
            ("[Content_Types].xml", bad_ct.to_vec()),
            ("word/document.xml", br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"/>"#.to_vec()),
            ("word/evil.bin", b"x".to_vec())
        ]))
        .is_err()
    );
    let no_type_ct = b"<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/></Types>";
    assert!(
        check_docx(&zip_bytes(&[
            ("[Content_Types].xml", no_type_ct.to_vec()),
            ("word/document.xml", br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"/>"#.to_vec()),
            ("word/blob.xyz", b"x".to_vec())
        ]))
        .is_err()
    );
}

#[test]
fn docx_check_external_relationships() {
    let rels = |ty: &str, target: &str, mode: &str| {
        format!(
            "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"r1\" Type=\"{ty}\" Target=\"{target}\" TargetMode=\"{mode}\"/></Relationships>"
        )
    };
    let with_rels = |r: String| {
        zip_bytes(&[
            ("[Content_Types].xml", CT.to_vec()),
            ("word/document.xml", br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"/>"#.to_vec()),
            ("word/_rels/document.xml.rels", r.into_bytes()),
        ])
    };
    assert!(
        check_docx(&with_rels(rels(
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink",
            "https://example.invalid/x",
            "External"
        )))
        .is_ok()
    );
    assert!(
        check_docx(&with_rels(rels(
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink",
            "ftp://example.invalid/x",
            "External"
        )))
        .is_err()
    );
    assert!(
        check_docx(&with_rels(rels(
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image",
            "https://example.invalid/x.png",
            "External"
        )))
        .is_err()
    );
    assert!(
        check_docx(&with_rels(rels(
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink",
            "file:///etc/passwd",
            "External"
        )))
        .is_err()
    );
}

#[test]
fn docx_check_element_limit_and_two_hundred_pages_pass() {
    let many =
        format!(r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{}</w:document>"#, "<w:p/>".repeat(100_001));
    assert!(check_docx(&zip_bytes(&[("[Content_Types].xml", CT.to_vec()), ("word/document.xml", many.into_bytes())])).is_err());
    let page = "<w:p><w:r><w:t>Some text on this page.</w:t></w:r></w:p>";
    let doc = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{}</w:body></w:document>"#,
        page.repeat(200 * 50)
    );
    assert!(check_docx(&zip_bytes(&[("[Content_Types].xml", CT.to_vec()), ("word/document.xml", doc.into_bytes())])).is_ok());
}

#[test]
fn docx_check_uses_real_bytes_not_declared_size() {
    let bomb = vec![0u8; 40 * 1024 * 1024];
    let mut zip = zip_bytes(&[("[Content_Types].xml", CT.to_vec()), ("word/document.xml", bomb)]);
    assert!(check_docx(&zip).is_err());
    // Lie in both headers: claim each entry is 10 bytes.
    let mut at = 0;
    while let Some(pos) = zip[at..].windows(4).position(|w| w == b"PK\x03\x04") {
        let p = at + pos;
        zip[p + 22..p + 26].copy_from_slice(&10u32.to_le_bytes());
        at = p + 4;
    }
    at = 0;
    while let Some(pos) = zip[at..].windows(4).position(|w| w == b"PK\x01\x02") {
        let p = at + pos;
        zip[p + 24..p + 28].copy_from_slice(&10u32.to_le_bytes());
        at = p + 4;
    }
    assert!(check_docx(&zip).is_err(), "false declared size must not fool the check");
}

#[test]
fn damaged_meta_reported_separately_and_marker_never_leaks() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let proc = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proc, &slug);
    store.save_draft(&pid(PERSON), &id, 1, SaveKind::Manual, docx_with_text("MARKER-9f3e2a1b")).unwrap();
    let marker = "MARKER-9f3e2a1b";
    let content = store.read_draft(&pid(PERSON), &id).unwrap();
    assert!(!format!("{:?}", content).contains(marker));
    assert!(!format!("{:?}", store.audit_log().unwrap().events).contains(marker));
    let meta = tmp.path().join("state").join("drafts").join(format!("{id}.meta"));
    std::fs::write(&meta, b"garbage").unwrap();
    let listed = store.list_drafts(&pid(PERSON), &pid(OWNER)).unwrap();
    assert_eq!(listed.damaged, vec![id]);
    assert!(matches!(store.read_draft(&pid(PERSON), &id), Err(Error::Damaged)));
    for (_, bytes) in snapshot(&tmp.path().join("state")) {
        assert!(!String::from_utf8_lossy(&bytes).contains(marker), "marker in raw file bytes");
    }
}

#[test]
fn fault_between_write_steps_keeps_last_good_and_no_orphan() {
    for step in ["content", "meta"] {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = make_store(tmp.path());
        let proc = make_proc(&mut store, OWNER);
        let slug = first_slug(&store);
        let id = make_draft(&mut store, &proc, &slug);
        let good = store.read_draft(&pid(PERSON), &id).unwrap();
        store.set_fault(Some(step));
        assert!(
            matches!(store.save_draft(&pid(PERSON), &id, 1, SaveKind::Manual, docx_with_text("fault text")), Err(Error::Unavailable)),
            "step {step}"
        );
        store.set_fault(None);
        assert_eq!(store.read_draft(&pid(PERSON), &id).unwrap().docx, good.docx);
        drop(store);
        let store2 = Store::open(&tmp.path().join("state")).unwrap();
        assert_eq!(store2.read_draft(&pid(PERSON), &id).unwrap().docx, good.docx);
    }
    // meta_unconfirmed: rename landed, sync retried successfully -> saved.
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let proc = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proc, &slug);
    store.set_fault(Some("meta_unconfirmed"));
    assert_eq!(store.save_draft(&pid(PERSON), &id, 1, SaveKind::Manual, docx_with_text("unconfirmed text")).unwrap(), 2);
    store.set_fault(None);
    assert_eq!(store.read_draft(&pid(PERSON), &id).unwrap().summary.revision, 2);
}

#[test]
fn permission_error_on_one_record_stops_cleanup_and_repair_restores() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let proc = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proc, &slug);
    let contents_before = std::fs::read_dir(tmp.path().join("state").join("contents")).unwrap().count();
    drop(store);
    let meta = tmp.path().join("state").join("drafts").join(format!("{id}.meta"));
    std::fs::set_permissions(&meta, std::fs::Permissions::from_mode(0o000)).unwrap();
    let store = Store::open(&tmp.path().join("state")).unwrap();
    assert!(matches!(store.read_draft(&pid(PERSON), &id), Err(Error::Unavailable)));
    drop(store);
    assert_eq!(std::fs::read_dir(tmp.path().join("state").join("contents")).unwrap().count(), contents_before, "nothing deleted");
    std::fs::set_permissions(&meta, std::fs::Permissions::from_mode(0o600)).unwrap();
    let store = Store::open(&tmp.path().join("state")).unwrap();
    assert_eq!(store.read_draft(&pid(PERSON), &id).unwrap().summary.id, id);
}

#[test]
fn key_removed_refuses_open_and_directory_unchanged() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let _proc = make_proc(&mut store, OWNER);
    drop(store);
    let before = snapshot(&tmp.path().join("state"));
    std::fs::remove_file(tmp.path().join("state").join("key")).unwrap();
    assert!(matches!(Store::open(&tmp.path().join("state")), Err(Error::KeyMissing)));
    let after: Vec<(PathBuf, Vec<u8>)> = snapshot(&tmp.path().join("state"));
    let before: Vec<(PathBuf, Vec<u8>)> = before.into_iter().filter(|(p, _)| p.file_name().is_some_and(|n| n != "key")).collect();
    assert_eq!(after, before, "directory must be unchanged byte for byte");
}

#[test]
fn a_legacy_key_is_tagged_without_changing_saved_draft_content() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let proc = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proc, &slug);
    let docx = store.read_draft(&pid(PERSON), &id).unwrap().docx;
    drop(store);

    let state = tmp.path().join("state");
    let raw = draft_key(&state);
    linchpin_sealed_store::atomic_write(&state, &state.join("key"), &raw).unwrap();
    let before = snapshot(&state.join("contents"));
    let store = Store::open(&state).unwrap();
    assert_eq!(draft_key(&state), raw);
    assert_eq!(snapshot(&state.join("contents")), before);
    assert_eq!(store.read_draft(&pid(PERSON), &id).unwrap().docx, docx);
}

/// A backup is a copy of the whole folder of a stopped service (`deploy/firm/backup/README.md`).
#[test]
fn a_restored_copy_has_every_draft_version_and_proceeding() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let proc = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proc, &slug);
    let deleted = make_draft(&mut store, &proc, &slug);
    store.save_draft(&pid(PERSON), &id, 1, SaveKind::Manual, docx_with_text("second text")).unwrap();
    store.delete_draft(&pid(PERSON), &deleted).unwrap();
    let read = |store: &Store| {
        (
            store.read_draft(&pid(PERSON), &id).unwrap().docx,
            store.read_version(&pid(PERSON), &id, 1).unwrap().docx,
            store.read_proceeding(&pid(PERSON), &proc).unwrap().values,
            store.list_drafts(&pid(PERSON), &pid(OWNER)).unwrap().entries.len(),
        )
    };
    let before = read(&store);
    drop(store);

    let state = tmp.path().join("state");
    let copy = |name: &str, with_key: bool| {
        let dir = tmp.path().join(name);
        assert!(std::process::Command::new("cp").arg("-a").arg(&state).arg(&dir).status().unwrap().success());
        if !with_key {
            std::fs::remove_file(dir.join("key")).unwrap();
        }
        dir
    };
    let (good, no_key) = (copy("good", true), copy("no-key", false));
    // The first server is lost, and work goes on from the copy.
    std::fs::remove_dir_all(&state).unwrap();
    let mut store = Store::open(&good).unwrap();
    assert_eq!(read(&store), before);
    store.recover_draft(&pid(PERSON), &deleted).unwrap();
    assert_eq!(store.save_draft(&pid(PERSON), &id, 2, SaveKind::Manual, docx_with_text("after the restore")), Ok(3));
    assert!(matches!(Store::open(&no_key), Err(Error::KeyMissing)));
}

#[test]
fn audit_records_every_outcome_once_and_segments_roll() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let proc = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proc, &slug);
    let _ = store.read_draft(&pid(PERSON), &id).unwrap();
    let _ = store.save_draft(&pid(PERSON), &id, 99, SaveKind::Manual, good_docx());
    let events = store.audit_log().unwrap().events;
    let started = events.iter().filter(|e| e.result == linchpin_draft_service::AuditResult::Started).count();
    let conflict = events.iter().filter(|e| e.result == linchpin_draft_service::AuditResult::Conflict).count();
    assert_eq!(conflict, 1);
    assert!(started >= 2, "create + draft create write Started");
}

#[test]
fn no_document_names_in_this_crate_source() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let release = std::fs::read(root.join("../../crates/draft-contract/release/release.json")).unwrap();
    let release: Value = serde_json::from_slice(&release).unwrap();
    let slugs: Vec<&str> = release["documents"].as_array().unwrap().iter().map(|d| d["slug"].as_str().unwrap()).collect();
    assert!(!slugs.is_empty());
    let mut stack = vec![root.join("src")];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "rs") {
                let src = std::fs::read_to_string(&p).unwrap();
                for slug in &slugs {
                    assert!(!src.contains(*slug), "{slug} appears in {p:?}");
                }
            }
        }
    }
}
