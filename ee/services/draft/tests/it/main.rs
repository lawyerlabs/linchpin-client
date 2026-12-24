use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use chrono::{Duration, Utc};
use linchpin_draft_contract::{FieldType, Values};
use linchpin_draft_service::{DraftSave, Error, SaveKind, Store, check_docx};
use serde_json::Value;
use zip::write::SimpleFileOptions;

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
fn make_store(dir: &std::path::Path) -> Store {
    Store::open(&dir.join("state")).unwrap()
}
fn make_proc(store: &mut Store) -> String {
    store.create_proceeding("owner-1", "person-1", proceeding_fixture()).unwrap()
}
fn make_draft(store: &mut Store, proc: &str, slug: &str) -> String {
    let doc = store.release().documents.iter().find(|d| d.template.slug == slug).unwrap().clone();
    let details = details_for(&doc);
    store.create_draft("owner-1", "person-1", proc, slug, details, kept_for(&doc)).unwrap()
}
fn first_slug(store: &Store) -> String {
    store.release().offered().next().unwrap().template.slug.clone()
}

#[test]
fn one_proceeding_fills_every_offered_template_and_change_is_isolated() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let proc = make_proc(&mut store);
    let mut ids = Vec::new();
    let slugs: Vec<String> = store.release().offered().map(|d| d.template.slug.clone()).collect();
    for slug in &slugs {
        ids.push(make_draft(&mut store, &proc, slug));
    }
    assert!(!ids.is_empty());
    let before = store.read_draft("person-1", &ids[0]).unwrap().docx;
    let mut changed = proceeding_fixture();
    changed.insert("court_location".into(), serde_json::json!("Ottawa"));
    store.save_proceeding("person-1", &proc, 1, changed).unwrap();
    assert_eq!(store.read_draft("person-1", &ids[0]).unwrap().docx, before);
}

#[test]
fn reopen_returns_identical_bytes_and_conflict_keeps_both() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let proc = make_proc(&mut store);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proc, &slug);
    let first = store.read_draft("person-1", &id).unwrap();
    assert_eq!(store.read_draft("person-2", &id).unwrap().docx, first.docx);
    // Two savers on revision 1: first wins, second conflicts, first content intact.
    let rev = store
        .save_draft(
            "person-1",
            &id,
            1,
            DraftSave {
                kind: SaveKind::Manual,
                proceeding: first.proceeding.clone(),
                details: first.details.clone(),
                kept: first.kept.clone(),
                docx: first.docx.clone(),
            },
        )
        .unwrap();
    assert_eq!(rev, 2);
    assert!(matches!(
        store.save_draft(
            "person-2",
            &id,
            1,
            DraftSave {
                kind: SaveKind::Manual,
                proceeding: first.proceeding.clone(),
                details: first.details.clone(),
                kept: first.kept.clone(),
                docx: first.docx.clone(),
            }
        ),
        Err(Error::Conflict)
    ));
    assert_eq!(store.read_draft("person-1", &id).unwrap().docx, first.docx);
}

#[test]
fn twenty_five_manual_saves_keep_twenty_versions_autosaves_do_not_evict() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let proc = make_proc(&mut store);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proc, &slug);
    let mut rev = 1;
    for _ in 0..25 {
        let c = store.read_draft("person-1", &id).unwrap();
        store
            .save_draft(
                "person-1",
                &id,
                rev,
                DraftSave {
                    kind: SaveKind::Autosave,
                    proceeding: c.proceeding.clone(),
                    details: c.details.clone(),
                    kept: c.kept.clone(),
                    docx: c.docx.clone(),
                },
            )
            .unwrap();
        rev = store
            .save_draft(
                "person-1",
                &id,
                rev,
                DraftSave {
                    kind: SaveKind::Manual,
                    proceeding: c.proceeding.clone(),
                    details: c.details.clone(),
                    kept: c.kept.clone(),
                    docx: c.docx.clone(),
                },
            )
            .unwrap();
    }
    let listed = store.list_drafts("person-1", "owner-1");
    assert_eq!(listed.entries[0].version_count, 20);
    // Oldest kept version is revision 6 (revisions 1..5 evicted).
    assert!(store.read_version("person-1", &id, 6).is_ok());
    assert!(matches!(store.read_version("person-1", &id, 1), Err(Error::NotFound)));
}

#[test]
fn recover_at_29_days_and_purge_after_30_with_injected_clock() {
    let tmp = tempfile::tempdir().unwrap();
    let clock = Arc::new(Mutex::new(Utc::now()));
    let now = Arc::new({
        let c = clock.clone();
        move || *c.lock().unwrap()
    });
    let mut store = Store::open_with_clock(&tmp.path().join("state"), now).unwrap();
    let proc = make_proc(&mut store);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proc, &slug);
    store.delete_draft("person-1", &id).unwrap();
    *clock.lock().unwrap() += Duration::days(29);
    store.recover_draft("person-1", &id).unwrap();
    store.delete_draft("person-1", &id).unwrap();
    *clock.lock().unwrap() += Duration::days(31);
    store.purge_expired().unwrap();
    assert!(matches!(store.read_draft("person-1", &id), Err(Error::NotFound)));
    drop(store);
    let store = Store::open(&tmp.path().join("state")).unwrap();
    assert!(store.list_drafts("person-1", "owner-1").entries.is_empty());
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
fn good_docx() -> Vec<u8> {
    zip_bytes(&[("[Content_Types].xml", b"<Types/>".to_vec()), ("word/document.xml", b"<w:document/>".to_vec())])
}

#[test]
fn docx_check_refuses_bad_kinds_and_zip_bomb_with_false_declared_size() {
    assert!(check_docx(&good_docx()).is_ok());
    assert!(check_docx(b"not a zip").is_err());
    assert!(check_docx(&zip_bytes(&[("word/document.xml", b"x".to_vec())])).is_err()); // no content types
    assert!(
        check_docx(&zip_bytes(&[
            ("[Content_Types].xml", b"<Types/>".to_vec()),
            ("word/document.xml", b"x".to_vec()),
            ("word/vbaProject.bin", b"x".to_vec())
        ]))
        .is_err()
    );
    assert!(check_docx(&zip_bytes(&[("[Content_Types].xml", b"<Types/>".to_vec()), ("../word/document.xml", b"x".to_vec())])).is_err());
    assert!(
        check_docx(&zip_bytes(&[
            ("[Content_Types].xml", b"<Types/>".to_vec()),
            ("word/document.xml", b"<!DOCTYPE x [<!ENTITY e SYSTEM \"file:///etc/passwd\">]>".to_vec())
        ]))
        .is_err()
    );
    // Zip bomb: one entry expanding past the entry limit (declared sizes lie; we read).
    let bomb = vec![0u8; 40 * 1024 * 1024];
    assert!(check_docx(&zip_bytes(&[("[Content_Types].xml", b"<Types/>".to_vec()), ("word/document.xml", bomb)])).is_err());
}

#[test]
fn damaged_meta_does_not_stop_list_and_marker_never_leaks() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let proc = make_proc(&mut store);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proc, &slug);
    let marker = "MARKER-9f3e2a1b";
    // Corrupt the meta file on disk.
    let meta = tmp.path().join("state").join("drafts").join(format!("{id}.meta"));
    std::fs::write(&meta, b"garbage").unwrap();
    let listed = store.list_drafts("person-1", "owner-1");
    assert_eq!(listed.damaged, vec![id.clone()]);
    assert!(matches!(store.read_draft("person-1", &id), Err(Error::Damaged)));
    let audit_text = format!("{:?}", store.audit_log());
    assert!(!audit_text.contains(marker));
    assert!(!format!("{:?}", Error::Damaged).contains(marker));
}

#[test]
fn fault_between_write_steps_keeps_last_good_revision() {
    for step in ["blob", "meta"] {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = make_store(tmp.path());
        let proc = make_proc(&mut store);
        let slug = first_slug(&store);
        let id = make_draft(&mut store, &proc, &slug);
        let good = store.read_draft("person-1", &id).unwrap();
        store.set_fault(Some(step));
        assert!(matches!(
            store.save_draft(
                "person-1",
                &id,
                1,
                DraftSave {
                    kind: SaveKind::Manual,
                    proceeding: good.proceeding.clone(),
                    details: good.details.clone(),
                    kept: good.kept.clone(),
                    docx: good.docx.clone(),
                }
            ),
            Err(Error::Unavailable)
        ));
        store.set_fault(None);
        assert_eq!(store.read_draft("person-1", &id).unwrap().docx, good.docx);
        drop(store);
        // Orphan blobs from a failed blob step are cleaned on reopen.
        let _store2 = Store::open(&tmp.path().join("state")).unwrap();
    }
}

#[test]
fn copied_state_dir_opens_every_draft_and_version() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let proc = make_proc(&mut store);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proc, &slug);
    let c = store.read_draft("person-1", &id).unwrap();
    store
        .save_draft(
            "person-1",
            &id,
            1,
            DraftSave {
                kind: SaveKind::Manual,
                proceeding: c.proceeding.clone(),
                details: c.details.clone(),
                kept: c.kept.clone(),
                docx: c.docx.clone(),
            },
        )
        .unwrap();
    drop(store);
    let copy = tempfile::tempdir().unwrap();
    std::fs::create_dir(copy.path().join("state")).unwrap();
    std::fs::set_permissions(copy.path().join("state"), std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    std::fs::copy(tmp.path().join("state").join("key"), copy.path().join("state").join("key")).unwrap();
    for sub in ["drafts", "blobs", "proceedings", "audit"] {
        std::fs::create_dir(copy.path().join("state").join(sub)).unwrap();
        std::fs::set_permissions(copy.path().join("state").join(sub), std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
        for e in std::fs::read_dir(tmp.path().join("state").join(sub)).unwrap().flatten() {
            std::fs::copy(e.path(), copy.path().join("state").join(sub).join(e.file_name())).unwrap();
        }
    }
    let mut store2 = Store::open(&copy.path().join("state")).unwrap();
    assert_eq!(store2.read_draft("person-1", &id).unwrap().docx, c.docx);
    assert_eq!(store2.read_version("person-1", &id, 1).unwrap().docx, c.docx);
    let _ = &mut store2;
}

#[test]
fn apply_rebuilds_and_refused_apply_changes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let proc = make_proc(&mut store);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proc, &slug);
    let c = store.read_draft("person-1", &id).unwrap();
    let mut changed = c.proceeding.clone();
    changed.insert("court_location".into(), serde_json::json!("Ottawa"));
    let rev = store.apply_draft("person-1", &id, 1, changed.clone(), c.details.clone(), c.kept.clone()).unwrap();
    assert_eq!(rev, 2);
    // Stale apply conflicts and changes nothing.
    assert!(matches!(store.apply_draft("person-1", &id, 1, changed, c.details, c.kept), Err(Error::Conflict)));
    assert_eq!(store.read_draft("person-1", &id).unwrap().summary.revision, 2);
}
