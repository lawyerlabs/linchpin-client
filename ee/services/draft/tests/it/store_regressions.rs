//! Synthetic store regressions for the decided phase-1b invariants.
use super::*;
use linchpin_draft_service::audit::{AuditAction, AuditKind, AuditResult};
use linchpin_draft_service::records::{ContentValues, DraftMeta, MAX_VALUES_BYTES, values_bytes};
use linchpin_sealed_store::{self as sealed, Cipher};
use std::io::Read;

fn draft_meta(dir: &Path, id: &Id) -> DraftMeta {
    let key: [u8; 32] = std::fs::read(dir.join("key")).unwrap().try_into().unwrap();
    let bytes = std::fs::read(dir.join("drafts").join(format!("{id}.meta"))).unwrap();
    let plain = Cipher::new(&key).open(&bytes, format!("draft:{id}").as_bytes()).unwrap();
    serde_json::from_slice(&plain).unwrap()
}

fn replace_meta(dir: &Path, meta: &DraftMeta) {
    let key: [u8; 32] = std::fs::read(dir.join("key")).unwrap().try_into().unwrap();
    let bytes = Cipher::new(&key).seal(&serde_json::to_vec(meta).unwrap(), format!("draft:{}", meta.id).as_bytes()).unwrap();
    sealed::atomic_write(&dir.join("drafts"), &dir.join("drafts").join(format!("{}.meta", meta.id)), &bytes).unwrap();
}

fn replace_document_text(docx: &[u8], before: &str, after: &str) -> Vec<u8> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(docx)).unwrap();
    let mut entries = Vec::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let name = entry.name().unwrap().into_owned();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        if name == "word/document.xml" {
            let xml = String::from_utf8(bytes).unwrap();
            assert!(xml.contains(before));
            bytes = xml.replace(before, after).into_bytes();
        }
        entries.push((name, bytes));
    }
    zip_bytes(&entries.iter().map(|(name, bytes)| (name.as_str(), bytes.clone())).collect::<Vec<_>>())
}

fn content_names(dir: &Path) -> Vec<PathBuf> {
    let mut paths = std::fs::read_dir(dir.join("contents")).unwrap().map(|e| e.unwrap().path()).collect::<Vec<_>>();
    paths.sort();
    paths
}

#[test]
fn editor_save_preserves_values_and_altered_lock_is_refused_only_on_apply() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let proceeding = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proceeding, &slug);
    let original = store.read_draft(&pid(PERSON), &id).unwrap();
    let edited = replace_document_text(&original.docx, "Toronto", "MARKER-locked-edit");
    assert_eq!(store.save_draft(&pid(PERSON), &id, 1, SaveKind::Manual, edited.clone()).unwrap(), 2);
    let saved = store.read_draft(&pid(PERSON), &id).unwrap();
    assert_eq!(saved.proceeding, original.proceeding);
    assert_eq!(saved.details, original.details);
    assert_eq!(saved.kept, original.kept);
    assert_eq!(saved.docx, edited);
    let error = store.apply_draft(&pid(PERSON), &id, 2, saved.proceeding, saved.details, saved.kept).unwrap_err();
    let Error::Refused { code, at } = &error else { panic!("expected Apply refusal") };
    assert_eq!(*code, "part_changed");
    let meta = draft_meta(&tmp.path().join("state"), &id);
    assert!(meta.layout.contains_key(at));
    assert!(!format!("{error:?} {error}").contains("MARKER-locked-edit"));
    let unchanged = store.read_draft(&pid(PERSON), &id).unwrap();
    assert_eq!(unchanged.summary.revision, 2);
    assert_eq!(unchanged.docx, edited);
}

#[test]
fn values_cap_checks_serialized_bytes_and_large_proceeding_roundtrips() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let mut values = proceeding_fixture();
    let parties = (0..50).map(|_| Value::String("界".repeat(300))).collect::<Vec<_>>();
    values.insert("first_parties".into(), Value::Array(parties.clone()));
    values.insert("second_parties".into(), Value::Array(parties));
    // The first-party name in the fixture's lawyer reference must still exist.
    values["other_lawyers"][0]["acts_for"] = serde_json::json!({"side": "second"});
    assert!(serde_json::to_vec(&values).unwrap().len() > 64 * 1024);
    let id = store.create_proceeding(&pid(OWNER), &pid(PERSON), values.clone()).unwrap();
    assert_eq!(store.read_proceeding(&pid(PERSON), &id).unwrap().values, values);
    drop(store);
    let store = make_store(tmp.path());
    assert_eq!(store.read_proceeding(&pid(PERSON), &id).unwrap().values, values);
    let mut content = ContentValues { proceeding: values, details: Values::new(), kept: BTreeSet::new(), sources: vec![] };
    content.details.insert("synthetic".into(), Value::String("x".repeat(MAX_VALUES_BYTES)));
    assert!(matches!(values_bytes(&content), Err(Error::Refused { code: "values_too_large", .. })));
}

#[test]
fn oversized_proceeding_refuses_without_changing_last_revision() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let id = make_proc(&mut store, OWNER);
    let original = store.read_proceeding(&pid(PERSON), &id).unwrap();
    let path = tmp.path().join("state/proceedings").join(format!("{id}.meta"));
    let bytes = std::fs::read(&path).unwrap();
    let mut oversized = original.values.clone();
    oversized.insert("court_location".into(), Value::String("x".repeat(MAX_VALUES_BYTES)));
    assert!(matches!(store.save_proceeding(&pid(PERSON), &id, 1, oversized), Err(Error::Refused { .. })));
    assert_eq!(std::fs::read(path).unwrap(), bytes);
    assert_eq!(store.read_proceeding(&pid(PERSON), &id).unwrap().values, original.values);
}

#[test]
fn wrong_key_is_per_record_damage_and_lists_report_it() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let proceeding = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proceeding, &slug);
    drop(store);
    let path = tmp.path().join("state");
    let old_key = std::fs::read(path.join("key")).unwrap();
    std::fs::write(path.join("key"), [7u8; 32]).unwrap();
    let store = Store::open(&path).unwrap();
    assert!(matches!(store.read_draft(&pid(PERSON), &id), Err(Error::Damaged)));
    assert_eq!(store.list_drafts(&pid(PERSON), &pid(OWNER)).unwrap().damaged, vec![id]);
    assert_eq!(store.list_proceedings(&pid(PERSON), &pid(OWNER)).unwrap().damaged, vec![proceeding]);
    drop(store);
    std::fs::write(path.join("key"), old_key).unwrap();
    let store = Store::open(&path).unwrap();
    assert_eq!(store.read_draft(&pid(PERSON), &id).unwrap().summary.revision, 1);
}

#[test]
fn missing_key_with_content_or_audit_alone_changes_nothing() {
    for subdir in ["contents", "audit", "drafts", "proceedings"] {
        let tmp = tempfile::tempdir().unwrap();
        let state = tmp.path().join("state");
        sealed::ensure_private_dir(&state).unwrap();
        sealed::ensure_private_dir(&state.join(subdir)).unwrap();
        std::fs::write(state.join(subdir).join("synthetic-file"), b"synthetic state").unwrap();
        let before = snapshot(&state);
        assert!(matches!(Store::open(&state), Err(Error::KeyMissing)), "{subdir}");
        assert_eq!(snapshot(&state), before);
    }
}

#[test]
fn copied_state_opens_every_draft_version_and_proceeding() {
    let source = tempfile::tempdir().unwrap();
    let target = tempfile::tempdir().unwrap();
    let mut store = make_store(source.path());
    let proceeding = make_proc(&mut store, OWNER);
    let expected_proceeding = store.read_proceeding(&pid(PERSON), &proceeding).unwrap().values;
    let slugs = store.release().offered().map(|d| d.template.slug.clone()).collect::<Vec<_>>();
    let mut expected = Vec::new();
    for slug in slugs {
        let id = make_draft(&mut store, &proceeding, &slug);
        let first = store.read_draft(&pid(PERSON), &id).unwrap().docx;
        let second = docx_with_text("synthetic saved revision");
        store.save_draft(&pid(PERSON), &id, 1, SaveKind::Manual, second.clone()).unwrap();
        expected.push((id, first, second));
    }
    drop(store);
    let original = source.path().join("state");
    let copy = target.path().join("state");
    sealed::ensure_private_dir(&copy).unwrap();
    for sub in ["drafts", "contents", "proceedings", "audit", "state"] {
        sealed::ensure_private_dir(&copy.join(sub)).unwrap();
    }
    for (path, _) in snapshot(&original) {
        let to = copy.join(path.strip_prefix(&original).unwrap());
        std::fs::copy(path, to).unwrap();
    }
    let restored = Store::open(&copy).unwrap();
    assert_eq!(restored.read_proceeding(&pid(PERSON), &proceeding).unwrap().values, expected_proceeding);
    for (id, first, second) in expected {
        assert_eq!(restored.read_draft(&pid(PERSON), &id).unwrap().docx, second);
        assert_eq!(restored.read_version(&pid(PERSON), &id, 1).unwrap().docx, first);
    }
}

#[test]
fn missing_template_or_layout_refuses_apply_but_keeps_read_delete_recover() {
    for missing in ["template", "layout"] {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = make_store(tmp.path());
        let proceeding = make_proc(&mut store, OWNER);
        let slug = first_slug(&store);
        let id = make_draft(&mut store, &proceeding, &slug);
        let saved = store.read_draft(&pid(PERSON), &id).unwrap();
        store.save_draft(&pid(PERSON), &id, 1, SaveKind::Manual, saved.docx.clone()).unwrap();
        let state = tmp.path().join("state");
        let mut meta = draft_meta(&state, &id);
        if missing == "template" {
            meta.template_version = u32::MAX;
        } else {
            *meta.layout.values_mut().next().unwrap() = u32::MAX;
        }
        replace_meta(&state, &meta);
        assert_eq!(store.read_draft(&pid(PERSON), &id).unwrap().docx, saved.docx);
        assert!(store.read_version(&pid(PERSON), &id, 1).is_ok());
        let error = store.apply_draft(&pid(PERSON), &id, 2, saved.proceeding, saved.details, saved.kept).unwrap_err();
        assert!(matches!(error, Error::Refused { code, .. } if code == format!("{missing}_version")));
        store.delete_draft(&pid(PERSON), &id).unwrap();
        store.recover_draft(&pid(PERSON), &id).unwrap();
        assert_eq!(store.read_draft(&pid(PERSON), &id).unwrap().summary.revision, 2);
    }
}

#[test]
fn directory_failure_is_audited_and_unavailable_ids_are_separate() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let proceeding = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proceeding, &slug);
    let meta = tmp.path().join("state/drafts").join(format!("{id}.meta"));
    std::fs::set_permissions(&meta, std::fs::Permissions::from_mode(0o000)).unwrap();
    let listing = store.list_drafts(&pid(PERSON), &pid(OWNER)).unwrap();
    assert_eq!(listing.unavailable, vec![id]);
    assert!(listing.damaged.is_empty());
    std::fs::set_permissions(&meta, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::rename(tmp.path().join("state/drafts"), tmp.path().join("state/drafts-away")).unwrap();
    assert!(matches!(store.list_drafts(&pid(PERSON), &pid(OWNER)), Err(Error::Unavailable)));
    let events = store.audit_log().unwrap().events;
    assert!(events.iter().any(|e| e.action == AuditAction::List && e.kind == AuditKind::Draft && e.result == AuditResult::Unavailable));
    std::fs::rename(tmp.path().join("state/drafts-away"), tmp.path().join("state/drafts")).unwrap();
}

#[test]
fn damaged_proceeding_stops_cleanup_until_repaired() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let proceeding = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proceeding, &slug);
    let original = store.read_draft(&pid(PERSON), &id).unwrap().docx;
    drop(store);
    let state = tmp.path().join("state");
    let path = state.join("proceedings").join(format!("{proceeding}.meta"));
    let bytes = std::fs::read(&path).unwrap();
    std::fs::write(&path, b"damage").unwrap();
    let orphan = state.join("contents").join(format!("{id}-1-{}.content", pid(PERSON2)));
    std::fs::write(&orphan, b"synthetic orphan").unwrap();
    let leftover = state.join("contents/.tmp-synthetic");
    std::fs::write(&leftover, b"synthetic interrupted write").unwrap();
    if let Ok(store) = Store::open(&state) {
        assert!(matches!(store.read_proceeding(&pid(PERSON), &proceeding), Err(Error::Damaged)));
        drop(store);
    }
    assert!(orphan.exists() && leftover.exists(), "all records must be read before cleanup");
    std::fs::write(path, bytes).unwrap();
    let store = Store::open(&state).unwrap();
    assert!(!leftover.exists());
    assert!(orphan.exists(), "a draft with a record keeps every file");
    assert_eq!(store.read_draft(&pid(PERSON), &id).unwrap().docx, original);
}

#[test]
fn marker_never_appears_in_debug_errors_names_audit_or_raw_files() {
    const MARKER: &str = "MARKER-private-synthetic-9f3e";
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let mut values = proceeding_fixture();
    values.insert("court_location".into(), Value::String(MARKER.into()));
    let proceeding = store.create_proceeding(&pid(OWNER), &pid(PERSON), values).unwrap();
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proceeding, &slug);
    let docx = docx_with_text(MARKER);
    store.save_draft(&pid(PERSON), &id, 1, SaveKind::Manual, docx.clone()).unwrap();
    let content = store.read_draft(&pid(PERSON), &id).unwrap();
    let version = store.read_version(&pid(PERSON), &id, 1).unwrap();
    let proc = store.read_proceeding(&pid(PERSON), &proceeding).unwrap();
    for text in [format!("{content:?}"), format!("{version:?}"), format!("{proc:?}"), format!("{:?}", store.audit_log().unwrap().events)] {
        assert!(!text.contains(MARKER));
    }
    for invalid in [MARKER.to_string(), format!("{MARKER}.docx"), format!("{MARKER}/person")] {
        let error = Id::parse(&invalid).unwrap_err();
        assert_eq!(error, Error::NotFound);
        assert!(!format!("{error:?} {error}").contains(MARKER));
    }
    let error = store.save_draft(&pid(PERSON), &id, 999, SaveKind::Manual, docx).unwrap_err();
    assert!(!format!("{error:?} {error}").contains(MARKER));
    for (path, bytes) in snapshot(&tmp.path().join("state")) {
        assert!(!path.to_string_lossy().contains(MARKER));
        assert!(!bytes.windows(MARKER.len()).any(|w| w == MARKER.as_bytes()));
    }
}

#[test]
fn fault_content_meta_and_unconfirmed_keep_referenced_files() {
    for step in ["content", "after_content", "meta", "meta_unsynced"] {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = make_store(tmp.path());
        let proceeding = make_proc(&mut store, OWNER);
        let slug = first_slug(&store);
        let id = make_draft(&mut store, &proceeding, &slug);
        let original = store.read_draft(&pid(PERSON), &id).unwrap().docx;
        let replacement = docx_with_text("synthetic fault save");
        store.set_fault(Some(step));
        let result = store.save_draft(&pid(PERSON), &id, 1, SaveKind::Manual, replacement.clone());
        if step == "meta_unsynced" {
            assert!(matches!(result, Err(Error::Unconfirmed(_))), "{step}: {result:?}");
            assert!(content_names(&tmp.path().join("state")).len() >= 2);
        } else {
            assert!(matches!(result, Err(Error::Unavailable)), "{step}: {result:?}");
        }
        store.set_fault(None);
        drop(store);
        let restored = Store::open(&tmp.path().join("state")).unwrap();
        let current = restored.read_draft(&pid(PERSON), &id).unwrap();
        if step == "meta_unsynced" {
            assert_eq!(current.docx, replacement);
            assert_eq!(restored.read_version(&pid(PERSON), &id, 1).unwrap().docx, original);
        } else {
            assert_eq!(current.docx, original);
        }
        drop(restored);
        // A save that a crash stopped leaves its content for good. One that failed for certain removes it.
        let state = tmp.path().join("state");
        let meta = draft_meta(&state, &id);
        let orphans = usize::from(step == "after_content");
        assert_eq!(content_names(&state).len(), 1 + meta.versions.len() + orphans, "{step}");
        let mut store = Store::open(&state).unwrap();
        let retried = docx_with_text("synthetic retry");
        assert_eq!(store.save_draft(&pid(PERSON), &id, meta.revision, SaveKind::Manual, retried.clone()).unwrap(), meta.revision + 1);
        drop(store);
        let store = Store::open(&state).unwrap();
        assert_eq!(store.read_draft(&pid(PERSON), &id).unwrap().docx, retried);
        assert_eq!(store.read_version(&pid(PERSON), &id, 1).unwrap().docx, original);
        assert_eq!(content_names(&state).len(), 2 + meta.versions.len() + orphans, "{step}");
    }
}

#[test]
fn failed_retirement_keeps_the_file_until_the_purge() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let proceeding = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proceeding, &slug);
    let docx = docx_with_text("synthetic autosave");
    store.save_draft(&pid(PERSON), &id, 1, SaveKind::Autosave, docx.clone()).unwrap();
    store.set_fault(Some("retire"));
    store.save_draft(&pid(PERSON), &id, 2, SaveKind::Autosave, docx.clone()).unwrap();
    assert_eq!(content_names(&tmp.path().join("state")).len(), 3);
    store.set_fault(None);
    drop(store);
    let restored = Store::open(&tmp.path().join("state")).unwrap();
    assert_eq!(restored.read_draft(&pid(PERSON), &id).unwrap().docx, docx);
    assert_eq!(content_names(&tmp.path().join("state")).len(), 3);
}

#[test]
fn purge_sync_and_content_failures_leave_safe_files_then_reopen_cleans() {
    for step in ["purge_meta_sync", "purge_content"] {
        let tmp = tempfile::tempdir().unwrap();
        let clock = Arc::new(Mutex::new(Utc::now()));
        let now = Arc::new({
            let clock = clock.clone();
            move || *clock.lock().unwrap()
        });
        let state = tmp.path().join("state");
        let mut store = Store::open_with_clock(&state, now.clone()).unwrap();
        let proceeding = make_proc(&mut store, OWNER);
        let slug = first_slug(&store);
        let id = make_draft(&mut store, &proceeding, &slug);
        store.save_draft(&pid(PERSON), &id, 1, SaveKind::Manual, good_docx()).unwrap();
        store.delete_draft(&pid(PERSON), &id).unwrap();
        for days in [7, 7, 7, 7, 1] {
            *clock.lock().unwrap() += Duration::days(days);
            store.purge_expired().unwrap();
        }
        let files = content_names(&state);
        *clock.lock().unwrap() += Duration::days(2);
        store.set_fault(Some(step));
        assert!(matches!(store.purge_expired(), Err(Error::Unavailable)), "{step}");
        assert!(!state.join("drafts").join(format!("{id}.meta")).exists());
        if step == "purge_meta_sync" {
            assert_eq!(content_names(&state), files, "no content removal without durable meta deletion");
        }
        store.set_fault(None);
        drop(store);
        let restored = Store::open_with_clock(&state, now).unwrap();
        assert!(matches!(restored.read_draft(&pid(PERSON), &id), Err(Error::NotFound)));
        assert!(content_names(&state).is_empty());
    }
}

#[test]
fn backward_clock_and_damaged_purge_state_prevent_deletion() {
    let tmp = tempfile::tempdir().unwrap();
    let start = Utc::now();
    let clock = Arc::new(Mutex::new(start));
    let now = Arc::new({
        let clock = clock.clone();
        move || *clock.lock().unwrap()
    });
    let state = tmp.path().join("state");
    let mut store = Store::open_with_clock(&state, now).unwrap();
    let proceeding = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proceeding, &slug);
    store.delete_draft(&pid(PERSON), &id).unwrap();
    *clock.lock().unwrap() = start + Duration::days(31);
    store.purge_expired().unwrap();
    assert_eq!(store.list_drafts(&pid(PERSON), &pid(OWNER)).unwrap().entries.len(), 1);
    *clock.lock().unwrap() = start + Duration::days(30);
    store.purge_expired().unwrap();
    assert_eq!(store.list_drafts(&pid(PERSON), &pid(OWNER)).unwrap().entries.len(), 1);
    std::fs::write(state.join("state/purge"), b"damaged clock state").unwrap();
    *clock.lock().unwrap() = start + Duration::days(32);
    store.purge_expired().unwrap();
    assert_eq!(store.list_drafts(&pid(PERSON), &pid(OWNER)).unwrap().entries.len(), 1);
    assert!(store.audit_log().unwrap().events.iter().filter(|event| event.action == AuditAction::Purge).all(|event| event.person == Id::SYSTEM));
}

#[test]
fn delete_time_is_the_clock_and_updated_never_goes_back() {
    let tmp = tempfile::tempdir().unwrap();
    let start = Utc::now();
    let clock = Arc::new(Mutex::new(start));
    let now = Arc::new({
        let clock = clock.clone();
        move || *clock.lock().unwrap()
    });
    let mut store = Store::open_with_clock(&tmp.path().join("state"), now).unwrap();
    let proceeding = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proceeding, &slug);
    *clock.lock().unwrap() = start - Duration::days(20);
    store.delete_draft(&pid(PERSON), &id).unwrap();
    store.delete_proceeding(&pid(PERSON), &proceeding).unwrap();
    let deleted = Some(start - Duration::days(20));
    let entry = &store.list_drafts(&pid(PERSON), &pid(OWNER)).unwrap().entries[0];
    assert_eq!((entry.deleted_at, entry.updated), (deleted, start));
    let entry = &store.list_proceedings(&pid(PERSON), &pid(OWNER)).unwrap().entries[0];
    assert_eq!((entry.deleted_at, entry.updated), (deleted, start));
    *clock.lock().unwrap() = start + Duration::days(100);
    store.recover_draft(&pid(PERSON), &id).unwrap();
    store.recover_proceeding(&pid(PERSON), &proceeding).unwrap();
    assert!(store.read_draft(&pid(PERSON), &id).is_ok());
    assert!(store.read_proceeding(&pid(PERSON), &proceeding).is_ok());
}

#[test]
fn refusals_not_found_and_conflicts_have_exactly_one_final_audit_outcome() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let proceeding = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proceeding, &slug);
    let count = |store: &Store| store.audit_log().unwrap().events.iter().filter(|event| event.result != AuditResult::Started).count();
    let before = count(&store);
    let missing = pid(PERSON2);
    assert!(matches!(store.read_draft(&pid(PERSON), &missing), Err(Error::NotFound)));
    assert_eq!(count(&store), before + 1);
    assert!(matches!(store.save_draft(&pid(PERSON), &id, 1, SaveKind::Manual, b"MARKER-invalid-docx".to_vec()), Err(Error::Refused { .. })));
    assert_eq!(count(&store), before + 2);
    assert!(matches!(store.save_draft(&pid(PERSON), &id, 99, SaveKind::Autosave, good_docx()), Err(Error::Conflict)));
    assert_eq!(count(&store), before + 3);
    let mut invalid = proceeding_fixture();
    invalid.insert("not_a_field".into(), serde_json::json!("MARKER-invalid-value"));
    assert!(matches!(store.create_proceeding(&pid(OWNER), &pid(PERSON), invalid), Err(Error::Refused { .. })));
    assert_eq!(count(&store), before + 4);
    assert!(matches!(store.read_version(&pid(PERSON), &id, 999), Err(Error::NotFound)));
    assert_eq!(count(&store), before + 5);
}

#[test]
fn audit_intent_failure_changes_nothing_and_read_failure_releases_no_content() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let proceeding = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proceeding, &slug);
    let original = store.read_draft(&pid(PERSON), &id).unwrap().docx;
    let version = make_draft(&mut store, &proceeding, &slug);
    store.save_draft(&pid(PERSON), &version, 1, SaveKind::Manual, good_docx()).unwrap();
    let state = tmp.path().join("state");
    let before_files = content_names(&state);
    store.set_fault(Some("audit_started"));
    assert!(matches!(store.save_draft(&pid(PERSON), &id, 1, SaveKind::Manual, good_docx()), Err(Error::Unavailable)));
    store.set_fault(None);
    assert_eq!(content_names(&state), before_files);
    assert_eq!(store.read_draft(&pid(PERSON), &id).unwrap().docx, original);
    // The fault is used up by one append, so set it again for each read.
    store.set_fault(Some("audit_final"));
    assert!(matches!(store.read_draft(&pid(PERSON), &id), Err(Error::Unavailable)));
    store.set_fault(Some("audit_final"));
    assert!(matches!(store.read_version(&pid(PERSON), &version, 1), Err(Error::Unavailable)));
    store.set_fault(Some("audit_final"));
    assert!(matches!(store.read_proceeding(&pid(PERSON), &proceeding), Err(Error::Unavailable)));
    store.set_fault(Some("audit_final"));
    assert!(matches!(store.list_drafts(&pid(PERSON), &pid(OWNER)), Err(Error::Unavailable)));
    store.set_fault(None);
}

#[test]
fn failed_final_audit_append_reports_true_save_result_with_started_evidence() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let proceeding = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proceeding, &slug);
    let before = store.audit_log().unwrap().events;
    store.set_fault(Some("audit_final"));
    let saved = docx_with_text("synthetic audited save");
    assert_eq!(store.save_draft(&pid(PERSON), &id, 1, SaveKind::Manual, saved.clone()).unwrap(), 2);
    store.set_fault(None);
    let after = store.audit_log().unwrap().events;
    let [event, committing] = &after[before.len()..] else { panic!("two events without a final one") };
    assert_eq!((event.result, committing.result), (AuditResult::Started, AuditResult::Committing));
    assert_eq!(event.action, AuditAction::Save);
    assert_eq!(event.record_id, id);
    assert_eq!(store.read_draft(&pid(PERSON), &id).unwrap().docx, saved);
}

#[test]
fn swapping_sealed_contents_between_drafts_is_damage() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let proceeding = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let first = make_draft(&mut store, &proceeding, &slug);
    let second = make_draft(&mut store, &proceeding, &slug);
    let state = tmp.path().join("state");
    let first_meta = draft_meta(&state, &first);
    let second_meta = draft_meta(&state, &second);
    let first_path = state.join("contents").join(first_meta.current.file);
    let second_path = state.join("contents").join(second_meta.current.file);
    let first_bytes = std::fs::read(&first_path).unwrap();
    let second_bytes = std::fs::read(&second_path).unwrap();
    std::fs::write(&first_path, second_bytes).unwrap();
    std::fs::write(&second_path, first_bytes).unwrap();
    assert!(matches!(store.read_draft(&pid(PERSON), &first), Err(Error::Damaged)));
    assert!(matches!(store.read_draft(&pid(PERSON), &second), Err(Error::Damaged)));
}

#[test]
fn purge_removes_all_owned_content_files_and_leaves_foreign_names() {
    let tmp = tempfile::tempdir().unwrap();
    let start = Utc::now();
    let clock = Arc::new(Mutex::new(start));
    let now = Arc::new({
        let clock = clock.clone();
        move || *clock.lock().unwrap()
    });
    let state = tmp.path().join("state");
    let mut store = Store::open_with_clock(&state, now).unwrap();
    let proceeding = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proceeding, &slug);
    store.delete_draft(&pid(PERSON), &id).unwrap();
    store.delete_proceeding(&pid(PERSON), &proceeding).unwrap();
    let orphan = state.join("contents").join(format!("{id}-1-{}.content", pid(PERSON2)));
    let foreign = state.join("contents").join(format!("{id}-keep.txt"));
    std::fs::write(&orphan, b"synthetic orphan").unwrap();
    std::fs::write(&foreign, b"synthetic unrelated file").unwrap();
    for days in [7, 7, 7, 7, 3] {
        *clock.lock().unwrap() += Duration::days(days);
        store.purge_expired().unwrap();
    }
    assert!(!orphan.exists());
    assert!(foreign.exists());
    assert_eq!(content_names(&state), vec![foreign]);
    assert!(matches!(store.read_proceeding(&pid(PERSON), &proceeding), Err(Error::NotFound)));
    assert!(store.audit_log().unwrap().events.iter().filter(|event| event.action == AuditAction::Purge).all(|event| event.person == Id::SYSTEM));
}
