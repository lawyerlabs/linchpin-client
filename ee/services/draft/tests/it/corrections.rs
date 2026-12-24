//! Synthetic regressions for the corrections after the second review.
use super::*;
use linchpin_draft_service::records::{DraftMeta, ProceedingMeta};
use linchpin_draft_service::{AuditAction, AuditResult};
use linchpin_sealed_store::{self as sealed, Cipher};

type Clock = Arc<Mutex<chrono::DateTime<Utc>>>;

fn open_at(state: &Path, clock: &Clock) -> Store {
    let clock = clock.clone();
    Store::open_with_clock(state, Arc::new(move || *clock.lock().unwrap())).unwrap()
}
fn draft(store: &mut Store) -> (Id, Id) {
    let proceeding = make_proc(store, OWNER);
    let slug = first_slug(store);
    let id = make_draft(store, &proceeding, &slug);
    (proceeding, id)
}
fn cipher(state: &Path) -> Cipher {
    let key: [u8; 32] = std::fs::read(state.join("key")).unwrap().try_into().unwrap();
    Cipher::new(&key)
}
fn draft_count(store: &Store) -> usize {
    store.list_drafts(&pid(PERSON), &pid(OWNER)).unwrap().entries.len()
}

#[test]
fn a_missing_state_directory_refuses_open_and_changes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    let mut store = make_store(tmp.path());
    let (proceeding, id) = draft(&mut store);
    store.save_draft(&pid(PERSON), &id, 1, SaveKind::Manual, good_docx()).unwrap();
    drop(store);
    for sub in ["drafts", "contents", "proceedings", "audit", "state"] {
        let away = tmp.path().join("away");
        std::fs::rename(state.join(sub), &away).unwrap();
        let before = snapshot(&state);
        assert!(matches!(Store::open(&state), Err(Error::StateIncomplete)), "{sub}");
        assert_eq!(snapshot(&state), before, "{sub}");
        assert!(!state.join(sub).exists(), "{sub}");
        std::fs::rename(&away, state.join(sub)).unwrap();
        let store = Store::open(&state).unwrap();
        assert_eq!(store.read_draft(&pid(PERSON), &id).unwrap().docx, good_docx());
        assert!(store.read_version(&pid(PERSON), &id, 1).is_ok());
        assert!(store.read_proceeding(&pid(PERSON), &proceeding).is_ok());
    }
}

#[test]
fn a_first_start_that_stopped_before_the_key_still_opens() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    sealed::ensure_private_dir(&state).unwrap();
    std::fs::write(state.join("lock"), b"").unwrap();
    std::fs::write(state.join(".tmp-key-synthetic"), b"partial").unwrap();
    for sub in ["drafts", "contents"] {
        sealed::ensure_private_dir(&state.join(sub)).unwrap();
    }
    let mut store = Store::open(&state).unwrap();
    draft(&mut store);
}

#[test]
fn an_unknown_file_among_the_records_stops_cleanup() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    let mut store = make_store(tmp.path());
    let (_, id) = draft(&mut store);
    drop(store);
    // A copy tool or a person can leave a record under a name that does not end in ".meta".
    let record = state.join("drafts").join(format!("{id}.meta"));
    for name in [format!("{id}.meta.bak"), format!("{id}.META"), "copy".to_owned()] {
        let other = state.join("drafts").join(name);
        std::fs::rename(&record, &other).unwrap();
        let before = snapshot(&state.join("contents"));
        drop(Store::open(&state).unwrap());
        assert_eq!(snapshot(&state.join("contents")), before);
        std::fs::rename(&other, &record).unwrap();
        assert!(Store::open(&state).unwrap().read_draft(&pid(PERSON), &id).is_ok());
    }
}

#[test]
fn emptied_directories_do_not_look_like_purged_drafts() {
    // An unmounted disk or a copy that stopped leaves an empty directory.
    for emptied in [vec!["drafts"], vec!["drafts", "proceedings"], vec!["drafts", "audit"], vec!["drafts", "proceedings", "audit", "state"]] {
        let tmp = tempfile::tempdir().unwrap();
        let state = tmp.path().join("state");
        let mut store = make_store(tmp.path());
        let (_, id) = draft(&mut store);
        store.save_draft(&pid(PERSON), &id, 1, SaveKind::Manual, good_docx()).unwrap();
        drop(store);
        let before = snapshot(&state.join("contents"));
        let away = tmp.path().join("away");
        std::fs::create_dir(&away).unwrap();
        for sub in &emptied {
            std::fs::rename(state.join(sub), away.join(sub)).unwrap();
            sealed::ensure_private_dir(&state.join(sub)).unwrap();
        }
        drop(Store::open(&state).unwrap());
        assert_eq!(snapshot(&state.join("contents")), before, "{emptied:?}");
        for sub in &emptied {
            std::fs::remove_dir_all(state.join(sub)).unwrap();
            std::fs::rename(away.join(sub), state.join(sub)).unwrap();
        }
        assert_eq!(Store::open(&state).unwrap().read_draft(&pid(PERSON), &id).unwrap().docx, good_docx());
    }
}

#[test]
fn a_save_with_only_started_evidence_protects_the_text() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    let mut store = make_store(tmp.path());
    let proceeding = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    store.set_fault(Some("audit_final"));
    let id = make_draft(&mut store, &proceeding, &slug);
    store.set_fault(Some("audit_final"));
    store.save_draft(&pid(PERSON), &id, 1, SaveKind::Manual, good_docx()).unwrap();
    drop(store);
    std::fs::remove_file(state.join("drafts").join(format!("{id}.meta"))).unwrap();
    let before = snapshot(&state.join("contents"));
    drop(Store::open(&state).unwrap());
    assert_eq!(snapshot(&state.join("contents")), before);
}

#[test]
fn a_create_that_failed_is_cleaned_on_next_open() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    let mut store = make_store(tmp.path());
    let proceeding = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let doc = store.release().documents.iter().find(|d| d.template.slug == slug).unwrap().clone();
    store.set_fault(Some("after_content"));
    assert!(store.create_draft(&pid(OWNER), &pid(PERSON), &proceeding, &slug, details_for(&doc), kept_for(&doc)).is_err());
    store.set_fault(None);
    drop(store);
    assert_eq!(snapshot(&state.join("contents")).len(), 1);
    drop(Store::open(&state).unwrap());
    assert!(snapshot(&state.join("contents")).is_empty());
}

#[test]
fn absent_purge_state_purges_nothing_until_the_clock_is_trusted() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    let clock: Clock = Arc::new(Mutex::new(Utc::now()));
    let mut store = open_at(&state, &clock);
    let (_, id) = draft(&mut store);
    store.delete_draft(&pid(PERSON), &id).unwrap();
    drop(store);
    std::fs::remove_file(state.join("state/purge")).unwrap();
    *clock.lock().unwrap() += Duration::days(31);
    let mut store = open_at(&state, &clock);
    assert_eq!(draft_count(&store), 1);
    *clock.lock().unwrap() += Duration::hours(23);
    store.purge_expired().unwrap();
    assert_eq!(draft_count(&store), 1, "less than 24 hours");
    *clock.lock().unwrap() += Duration::hours(1);
    store.purge_expired().unwrap();
    assert_eq!(draft_count(&store), 0);
}

#[test]
fn a_clock_one_year_ahead_purges_nothing_and_purging_works_after_correction() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    let start = Utc::now();
    let clock: Clock = Arc::new(Mutex::new(start));
    let mut store = open_at(&state, &clock);
    let (_, id) = draft(&mut store);
    store.delete_draft(&pid(PERSON), &id).unwrap();
    *clock.lock().unwrap() = start + Duration::days(365);
    store.purge_expired().unwrap();
    store.purge_expired().unwrap();
    assert_eq!(draft_count(&store), 1, "an immediate second pass");
    drop(store);
    let mut store = open_at(&state, &clock);
    assert_eq!(draft_count(&store), 1, "a reopen");
    // The clock is put right. Daily passes must purge at 30 days, not a year later.
    for day in 1..=29 {
        *clock.lock().unwrap() = start + Duration::days(day);
        store.purge_expired().unwrap();
        assert_eq!(draft_count(&store), 1, "day {day}");
    }
    *clock.lock().unwrap() = start + Duration::days(30);
    store.purge_expired().unwrap();
    assert_eq!(draft_count(&store), 0);
}

#[test]
fn restore_brings_back_values_and_text_as_a_new_manual_revision() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let (_, id) = draft(&mut store);
    let first = store.read_draft(&pid(PERSON), &id).unwrap();
    let mut changed = first.proceeding.clone();
    changed.insert("court_location".into(), serde_json::json!("Ottawa"));
    store.apply_draft(&pid(PERSON), &id, 1, changed.clone(), first.details.clone(), BTreeSet::new()).unwrap();
    let second = store.read_draft(&pid(PERSON), &id).unwrap();
    assert_ne!(second.docx, first.docx);
    assert_ne!(second.kept, first.kept);

    assert!(matches!(store.restore_version(&pid(PERSON2), &id, 1, 1), Err(Error::Conflict)));
    assert!(matches!(store.restore_version(&pid(PERSON2), &id, 2, 99), Err(Error::NotFound)));
    assert_eq!(store.read_draft(&pid(PERSON), &id).unwrap().summary.revision, 2);
    assert_eq!(store.restore_version(&pid(PERSON2), &id, 2, 1).unwrap(), 3);

    let restored = store.read_draft(&pid(PERSON), &id).unwrap();
    assert_eq!((&restored.proceeding, &restored.details, &restored.kept), (&first.proceeding, &first.details, &first.kept));
    assert_eq!(restored.docx, first.docx);
    assert_eq!(restored.summary.last_person, pid(PERSON2));
    assert_eq!(store.read_version(&pid(PERSON), &id, 1).unwrap().docx, first.docx);
    assert_eq!(store.read_version(&pid(PERSON), &id, 2).unwrap().docx, second.docx);
    store.apply_draft(&pid(PERSON), &id, 3, changed, first.details, first.kept).unwrap();
    store.restore_version(&pid(PERSON), &id, 4, 1).unwrap();
    store.save_draft(&pid(PERSON), &id, 5, SaveKind::Autosave, good_docx()).unwrap();
    assert!(store.read_version(&pid(PERSON), &id, 5).is_ok(), "an autosave does not drop a restored revision");

    store.delete_draft(&pid(PERSON), &id).unwrap();
    assert!(matches!(store.restore_version(&pid(PERSON), &id, 6, 1), Err(Error::NotFound)));
    let results: Vec<_> = store.audit_log().unwrap().events.iter().filter(|e| e.action == AuditAction::Restore).map(|e| e.result).collect();
    use AuditResult::{Conflict, NotFound, Ok, Started};
    assert_eq!(results, [Started, Conflict, Started, NotFound, Started, Ok, Started, Ok, Started, NotFound]);
}

#[test]
fn restoring_the_oldest_of_twenty_versions_keeps_its_text() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let (_, id) = draft(&mut store);
    for rev in 1..=20 {
        store.save_draft(&pid(PERSON), &id, rev, SaveKind::Manual, docx_with_text(&format!("manual-{}", rev + 1))).unwrap();
    }
    let oldest = store.read_version(&pid(PERSON), &id, 1).unwrap().docx;
    store.restore_version(&pid(PERSON), &id, 21, 1).unwrap();
    assert_eq!(store.read_draft(&pid(PERSON), &id).unwrap().docx, oldest);
    assert_eq!(store.read_version(&pid(PERSON), &id, 21).unwrap().docx, docx_with_text("manual-21"));
}

#[test]
fn one_unreadable_record_does_not_stop_open_or_purge_and_skips_cleanup() {
    use std::os::unix::fs::PermissionsExt;
    for kind in ["drafts", "proceedings"] {
        let tmp = tempfile::tempdir().unwrap();
        let state = tmp.path().join("state");
        let clock: Clock = Arc::new(Mutex::new(Utc::now()));
        let mut store = open_at(&state, &clock);
        let (proceeding, bad) = draft(&mut store);
        let (_, good) = draft(&mut store);
        let (_, expired) = draft(&mut store);
        store.delete_draft(&pid(PERSON), &expired).unwrap();
        drop(store);
        let unreadable = if kind == "drafts" { bad } else { proceeding };
        let path = state.join(kind).join(format!("{unreadable}.meta"));
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        let orphan = state.join("contents").join(format!("{good}-99-{}.content", pid(PERSON2)));
        std::fs::write(&orphan, b"synthetic orphan").unwrap();
        let mut store = open_at(&state, &clock);
        assert!(orphan.exists());
        assert!(store.read_draft(&pid(PERSON), &good).is_ok());
        let result = if kind == "drafts" {
            store.read_draft(&pid(PERSON), &bad).map(|_| ())
        } else {
            store.read_proceeding(&pid(PERSON), &proceeding).map(|_| ())
        };
        assert_eq!(result, Err(Error::Unavailable));
        for _ in 0..5 {
            *clock.lock().unwrap() += Duration::days(6);
            store.purge_expired().unwrap();
        }
        assert!(!state.join("drafts").join(format!("{expired}.meta")).exists(), "other records are still purged");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        drop(store);
        let store = open_at(&state, &clock);
        assert!(!orphan.exists());
        assert!(store.read_draft(&pid(PERSON), &bad).is_ok());
    }
}

#[test]
fn an_unconfirmed_create_returns_the_id() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    store.set_fault(Some("meta_unsynced"));
    let Err(Error::Unconfirmed(proceeding)) = store.create_proceeding(&pid(OWNER), &pid(PERSON), proceeding_fixture()) else {
        panic!("expected an unconfirmed proceeding")
    };
    let slug = first_slug(&store);
    let doc = store.release().documents.iter().find(|d| d.template.slug == slug).unwrap().clone();
    let Err(Error::Unconfirmed(id)) = store.create_draft(&pid(OWNER), &pid(PERSON), &proceeding, &slug, details_for(&doc), kept_for(&doc)) else {
        panic!("expected an unconfirmed draft")
    };
    store.set_fault(None);
    drop(store);
    let store = make_store(tmp.path());
    assert_eq!(store.read_proceeding(&pid(PERSON), &proceeding).unwrap().values, proceeding_fixture());
    assert!(store.read_draft(&pid(PERSON), &id).is_ok());
}

#[test]
fn old_content_survives_until_the_new_record_is_committed() {
    for step in ["meta", "meta_unsynced"] {
        let tmp = tempfile::tempdir().unwrap();
        let state = tmp.path().join("state");
        let mut store = make_store(tmp.path());
        let (_, id) = draft(&mut store);
        let autosave = docx_with_text("synthetic autosave");
        // The next save drops this autosave instead of moving it to the versions.
        store.save_draft(&pid(PERSON), &id, 1, SaveKind::Autosave, autosave.clone()).unwrap();
        let before = snapshot(&state.join("contents"));
        store.set_fault(Some(step));
        assert!(store.save_draft(&pid(PERSON), &id, 2, SaveKind::Autosave, good_docx()).is_err());
        store.set_fault(None);
        for (path, bytes) in before {
            assert_eq!(std::fs::read(path).unwrap(), bytes, "{step}");
        }
        if step == "meta" {
            assert_eq!(store.read_draft(&pid(PERSON), &id).unwrap().docx, autosave);
        }
    }
}

#[test]
fn save_proceeding_needs_the_current_revision() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let id = make_proc(&mut store, OWNER);
    let mut first = proceeding_fixture();
    first.insert("court_location".into(), serde_json::json!("Ottawa"));
    assert_eq!(store.save_proceeding(&pid(PERSON), &id, 1, first.clone()).unwrap(), 2);
    for stale in [1, 3] {
        assert!(matches!(store.save_proceeding(&pid(PERSON2), &id, stale, proceeding_fixture()), Err(Error::Conflict)));
    }
    assert_eq!(store.read_proceeding(&pid(PERSON), &id).unwrap().values, first);
}

#[test]
fn a_deleted_draft_cannot_be_saved_applied_or_read_by_version() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let (_, id) = draft(&mut store);
    let c = store.read_draft(&pid(PERSON), &id).unwrap();
    store.save_draft(&pid(PERSON), &id, 1, SaveKind::Manual, c.docx.clone()).unwrap();
    store.delete_draft(&pid(PERSON), &id).unwrap();
    for kind in [SaveKind::Manual, SaveKind::Autosave] {
        assert!(matches!(store.save_draft(&pid(PERSON), &id, 2, kind, c.docx.clone()), Err(Error::NotFound)));
    }
    assert!(matches!(store.apply_draft(&pid(PERSON), &id, 2, c.proceeding, c.details, c.kept), Err(Error::NotFound)));
    assert!(matches!(store.read_version(&pid(PERSON), &id, 1), Err(Error::NotFound)));
    store.recover_draft(&pid(PERSON), &id).unwrap();
    assert_eq!(store.read_draft(&pid(PERSON), &id).unwrap().summary.revision, 2);
}

#[test]
fn content_is_bound_to_its_revision() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    let mut store = make_store(tmp.path());
    let (_, id) = draft(&mut store);
    // The same DOCX in both revisions, so that its digest cannot find the swap.
    let docx = store.read_draft(&pid(PERSON), &id).unwrap().docx;
    store.save_draft(&pid(PERSON), &id, 1, SaveKind::Manual, docx).unwrap();
    let files = snapshot(&state.join("contents"));
    assert_eq!(files.len(), 2);
    std::fs::write(&files[0].0, &files[1].1).unwrap();
    std::fs::write(&files[1].0, &files[0].1).unwrap();
    assert!(matches!(store.read_draft(&pid(PERSON), &id), Err(Error::Damaged)));
    assert!(matches!(store.read_version(&pid(PERSON), &id, 1), Err(Error::Damaged)));
}

#[test]
fn draft_and_proceeding_records_have_different_bindings() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    let mut store = make_store(tmp.path());
    let (proceeding, id) = draft(&mut store);
    let cipher = cipher(&state);
    let reseal = |dir: &str, id: &Id, own: &str, other: &str| {
        let path = state.join(dir).join(format!("{id}.meta"));
        let plain = cipher.open(&std::fs::read(&path).unwrap(), format!("{own}:{id}").as_bytes()).unwrap();
        std::fs::write(path, cipher.seal(&plain, format!("{other}:{id}").as_bytes()).unwrap()).unwrap();
        plain
    };
    serde_json::from_slice::<DraftMeta>(&reseal("drafts", &id, "draft", "proceeding")).unwrap();
    serde_json::from_slice::<ProceedingMeta>(&reseal("proceedings", &proceeding, "proceeding", "draft")).unwrap();
    assert!(matches!(store.read_draft(&pid(PERSON), &id), Err(Error::Damaged)));
    assert!(matches!(store.read_proceeding(&pid(PERSON), &proceeding), Err(Error::Damaged)));
}
