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
    assert!(store.create_draft(&pid(OWNER), &pid(PERSON), Some(&proceeding), &slug, details_for(&doc), kept_for(&doc)).is_err());
    store.set_fault(None);
    drop(store);
    let failed = snapshot(&state.join("contents"));
    assert_eq!(failed.len(), 1);
    // A crash leaves only the Started event. That proves nothing, so the content stays.
    let segments = snapshot(&state.join("audit"));
    let (path, bytes) = segments.last().unwrap();
    let mut frames = vec![0];
    while let Some(len) = bytes.get(*frames.last().unwrap()..).and_then(|b| b.first_chunk::<4>()) {
        frames.push(frames.last().unwrap() + 4 + u32::from_be_bytes(*len) as usize);
    }
    std::fs::write(path, &bytes[..frames[frames.len() - 2]]).unwrap();
    drop(Store::open(&state).unwrap());
    assert_eq!(snapshot(&state.join("contents")), failed);
    std::fs::write(path, bytes).unwrap();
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
    let trusted = *clock.lock().unwrap();
    for day in 0..30 {
        *clock.lock().unwrap() = trusted + Duration::days(day);
        store.purge_expired().unwrap();
        assert_eq!(draft_count(&store), 1, "day {day}");
    }
    *clock.lock().unwrap() = trusted + Duration::days(30);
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
    // The clock is put right on day 1. Daily passes must purge 30 days after that, not a year later.
    for day in 1..=30 {
        *clock.lock().unwrap() = start + Duration::days(day);
        store.purge_expired().unwrap();
        assert_eq!(draft_count(&store), 1, "day {day}");
    }
    *clock.lock().unwrap() = start + Duration::days(31);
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
    use AuditResult::{Committing, Conflict, NotFound, Ok, Started};
    let expected = [Started, Conflict, Started, NotFound, Started, Committing, Ok, Started, Committing, Ok, Started, NotFound];
    assert_eq!(results, expected);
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
        let orphan = state.join("contents").join(format!("{good}-1-{}.content", pid(PERSON2)));
        std::fs::write(&orphan, b"synthetic orphan").unwrap();
        let leftover = state.join("contents/.tmp-synthetic");
        std::fs::write(&leftover, b"synthetic interrupted write").unwrap();
        let mut store = open_at(&state, &clock);
        assert!(leftover.exists());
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
        assert!(!leftover.exists());
        assert!(orphan.exists(), "a draft with a record keeps every file");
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
    let Err(Error::Unconfirmed(id)) = store.create_draft(&pid(OWNER), &pid(PERSON), Some(&proceeding), &slug, details_for(&doc), kept_for(&doc))
    else {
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

/// The records and the contents of a draft at revision 2, then after two more saves.
fn two_times(tmp: &Path, second: SaveKind) -> (Id, [PathBuf; 2]) {
    let state = tmp.join("state");
    let mut store = make_store(tmp);
    let (_, id) = draft(&mut store);
    store.save_draft(&pid(PERSON), &id, 1, second, docx_with_text("text 2")).unwrap();
    let copies = [tmp.join("older"), tmp.join("newer")];
    copy_state(&state, &copies[0]);
    store.save_draft(&pid(PERSON), &id, 2, SaveKind::Manual, docx_with_text("text 3")).unwrap();
    store.save_draft(&pid(PERSON), &id, 3, SaveKind::Manual, docx_with_text("text 4")).unwrap();
    drop(store);
    copy_state(&state, &copies[1]);
    (id, copies)
}
fn copy_state(from: &Path, to: &Path) {
    let _ = std::fs::remove_dir_all(to);
    sealed::ensure_private_dir(to).unwrap();
    for (path, bytes) in snapshot(from) {
        let path = to.join(path.strip_prefix(from).unwrap());
        sealed::ensure_private_dir(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
}

#[test]
fn older_records_with_newer_contents_delete_nothing() {
    // A later save drops an autosave, so then the older record also lacks a file that it names.
    for kind in [SaveKind::Manual, SaveKind::Autosave] {
        let tmp = tempfile::tempdir().unwrap();
        let state = tmp.path().join("state");
        let (id, [older, newer]) = two_times(tmp.path(), kind);
        copy_state(&older.join("drafts"), &state.join("drafts"));
        let before = snapshot(&state.join("contents"));
        drop(Store::open(&state).unwrap());
        assert_eq!(snapshot(&state.join("contents")), before, "{kind:?}");
        copy_state(&newer.join("drafts"), &state.join("drafts"));
        let store = Store::open(&state).unwrap();
        assert_eq!(store.read_draft(&pid(PERSON), &id).unwrap().docx, docx_with_text("text 4"));
        assert_eq!(store.read_version(&pid(PERSON), &id, 3).unwrap().docx, docx_with_text("text 3"));
        assert!(store.read_version(&pid(PERSON), &id, 1).is_ok());
    }
}

#[test]
fn newer_records_with_older_contents_delete_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    let (id, [older, _]) = two_times(tmp.path(), SaveKind::Autosave);
    copy_state(&older.join("contents"), &state.join("contents"));
    let before = snapshot(&state.join("contents"));
    assert_eq!(before.len(), 2);
    drop(Store::open(&state).unwrap());
    assert_eq!(snapshot(&state.join("contents")), before);
    copy_state(&older.join("drafts"), &state.join("drafts"));
    assert_eq!(Store::open(&state).unwrap().read_draft(&pid(PERSON), &id).unwrap().docx, docx_with_text("text 2"));
}

/// The log says that the draft is purged, and a copy brought its record back.
#[test]
fn a_record_from_a_copy_keeps_its_text_after_a_purge_in_the_log() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, copy) = (tmp.path().join("state"), tmp.path().join("copy"));
    let clock: Clock = Arc::new(Mutex::new(Utc::now()));
    let mut store = open_at(&state, &clock);
    let (_, id) = draft(&mut store);
    let docx = store.read_draft(&pid(PERSON), &id).unwrap().docx;
    copy_state(&state, &copy);
    store.delete_draft(&pid(PERSON), &id).unwrap();
    pass_days(&mut store, &clock, 31);
    assert!(store.audit_log().unwrap().events.iter().any(|e| e.record_id == id && e.action == AuditAction::Purge));
    assert!(snapshot(&state.join("contents")).is_empty());
    drop(store);
    for dir in ["drafts", "contents"] {
        copy_state(&copy.join(dir), &state.join(dir));
    }
    assert_eq!(open_at(&state, &clock).read_draft(&pid(PERSON), &id).unwrap().docx, docx);
}

#[test]
fn restoring_a_version_keeps_the_current_autosave_as_a_version() {
    for manual in [0, 20] {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = make_store(tmp.path());
        let (_, id) = draft(&mut store);
        for rev in 1..=manual {
            store.save_draft(&pid(PERSON), &id, rev, SaveKind::Manual, docx_with_text(&format!("manual {rev}"))).unwrap();
        }
        let autosaved = docx_with_text("synthetic autosave");
        let current = store.save_draft(&pid(PERSON), &id, manual + 1, SaveKind::Autosave, autosaved.clone()).unwrap();
        let oldest = if manual == 0 { 1 } else { 2 };
        let restored = store.read_version(&pid(PERSON), &id, oldest).unwrap().docx;
        store.restore_version(&pid(PERSON), &id, current, oldest).unwrap();
        assert_eq!(store.read_draft(&pid(PERSON), &id).unwrap().docx, restored);
        assert_eq!(store.read_version(&pid(PERSON), &id, current).unwrap().docx, autosaved);
        let versions = store.list_drafts(&pid(PERSON), &pid(OWNER)).unwrap().entries[0].version_count;
        assert_eq!(versions, if manual == 0 { 2 } else { 20 });
    }
}

#[test]
fn a_draft_with_newer_content_than_its_record_is_not_purged() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    let clock: Clock = Arc::new(Mutex::new(Utc::now()));
    let mut store = open_at(&state, &clock);
    let (_, old) = draft(&mut store);
    let (_, other) = draft(&mut store);
    store.delete_draft(&pid(PERSON), &old).unwrap();
    store.delete_draft(&pid(PERSON), &other).unwrap();
    let record = state.join("drafts").join(format!("{old}.meta"));
    let deleted = std::fs::read(&record).unwrap();
    store.recover_draft(&pid(PERSON), &old).unwrap();
    store.save_draft(&pid(PERSON), &old, 1, SaveKind::Manual, good_docx()).unwrap();
    let saved = std::fs::read(&record).unwrap();
    std::fs::write(&record, deleted).unwrap();
    for _ in 0..35 {
        *clock.lock().unwrap() += Duration::days(1);
        store.purge_expired().unwrap();
    }
    assert!(!state.join("drafts").join(format!("{other}.meta")).exists());
    assert!(record.exists());
    let of_old = format!("{old}-");
    let left = snapshot(&state.join("contents"));
    assert_eq!(left.len(), 2);
    assert!(left.iter().all(|(path, _)| path.file_name().unwrap().to_str().unwrap().starts_with(&of_old)));
    std::fs::write(&record, saved).unwrap();
    assert_eq!(store.read_draft(&pid(PERSON), &old).unwrap().docx, good_docx());
}

#[cfg(feature = "test-faults")]
#[test]
fn a_failed_save_does_not_stop_the_purge_but_a_later_save_does() {
    for saved_later in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let state = tmp.path().join("state");
        let clock: Clock = Arc::new(Mutex::new(Utc::now()));
        let mut store = open_at(&state, &clock);
        let (_, id) = draft(&mut store);
        store.set_fault(Some("after_content"));
        store.save_draft(&pid(PERSON), &id, 1, SaveKind::Manual, good_docx()).unwrap_err();
        store.set_fault(None);
        store.delete_draft(&pid(PERSON), &id).unwrap();
        assert_eq!(snapshot(&state.join("contents")).len(), 2);
        let record = state.join("drafts").join(format!("{id}.meta"));
        if saved_later {
            // The later save has the same revision as the failed one. Then the old record comes back.
            let deleted = std::fs::read(&record).unwrap();
            store.recover_draft(&pid(PERSON), &id).unwrap();
            store.save_draft(&pid(PERSON), &id, 1, SaveKind::Manual, good_docx()).unwrap();
            std::fs::write(&record, deleted).unwrap();
        }
        for _ in 0..35 {
            *clock.lock().unwrap() += Duration::days(1);
            store.purge_expired().unwrap();
        }
        assert_eq!(record.exists(), saved_later);
        assert_eq!(snapshot(&state.join("contents")).len(), if saved_later { 3 } else { 0 });
    }
}

#[test]
fn a_delete_while_the_clock_was_behind_counts_from_the_correction() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    let right = Utc::now();
    let clock: Clock = Arc::new(Mutex::new(right - Duration::days(300)));
    let mut store = open_at(&state, &clock);
    let (proceeding, id) = draft(&mut store);
    store.delete_draft(&pid(PERSON), &id).unwrap();
    store.delete_proceeding(&pid(PERSON), &proceeding).unwrap();
    let left = |store: &Store| (draft_count(store), store.list_proceedings(&pid(PERSON), &pid(OWNER)).unwrap().entries.len());
    for day in 0..30 {
        *clock.lock().unwrap() = right + Duration::days(day);
        store.purge_expired().unwrap();
        assert_eq!(left(&store), (1, 1), "day {day}");
    }
    *clock.lock().unwrap() = right + Duration::days(30);
    store.purge_expired().unwrap();
    assert_eq!(left(&store), (0, 0));
}

#[test]
fn daily_passes_and_restarts_purge_after_thirty_days() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    let start = Utc::now();
    let clock: Clock = Arc::new(Mutex::new(start));
    let mut store = open_at(&state, &clock);
    let (_, id) = draft(&mut store);
    *clock.lock().unwrap() = start + Duration::days(1);
    store.delete_draft(&pid(PERSON), &id).unwrap();
    for day in 1..=31 {
        *clock.lock().unwrap() = start + Duration::days(day);
        store.purge_expired().unwrap();
        drop(store);
        store = open_at(&state, &clock);
        assert_eq!(draft_count(&store), usize::from(day < 31), "day {day}");
    }
}

#[test]
fn a_damaged_audit_segment_protects_content_without_a_record() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    let mut store = make_store(tmp.path());
    let proceeding = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let doc = store.release().documents.iter().find(|d| d.template.slug == slug).unwrap().clone();
    store.set_fault(Some("after_content"));
    assert!(store.create_draft(&pid(OWNER), &pid(PERSON), Some(&proceeding), &slug, details_for(&doc), kept_for(&doc)).is_err());
    store.set_fault(None);
    drop(store);
    // The good events say that the create failed, but a lost event could say that the draft exists.
    let damaged = state.join("audit/0000009999.log");
    std::fs::write(&damaged, [0, 0, 0, 40].into_iter().chain([7; 80]).collect::<Vec<u8>>()).unwrap();
    let before = snapshot(&state.join("contents"));
    assert_eq!(before.len(), 1);
    let store = Store::open(&state).unwrap();
    assert_eq!(store.audit_log().unwrap().damaged, [9999]);
    drop(store);
    assert_eq!(snapshot(&state.join("contents")), before);
    std::fs::remove_file(damaged).unwrap();
    drop(Store::open(&state).unwrap());
    assert!(snapshot(&state.join("contents")).is_empty());
}

fn record_path(state: &Path, id: &Id) -> PathBuf {
    state.join("drafts").join(format!("{id}.meta"))
}
fn unfinished(state: &Path, id: &Id) -> usize {
    let plain = cipher(state).open(&std::fs::read(record_path(state, id)).unwrap(), format!("draft:{id}").as_bytes()).unwrap();
    serde_json::from_slice::<DraftMeta>(&plain).unwrap().unfinished.len()
}
/// Daily purge passes.
fn pass_days(store: &mut Store, clock: &Clock, days: usize) {
    for _ in 0..days {
        *clock.lock().unwrap() += Duration::days(1);
        store.purge_expired().unwrap();
    }
}
fn crashed_save(store: &mut Store, id: &Id, revision: u64) {
    store.set_fault(Some("after_content"));
    store.save_draft(&pid(PERSON), id, revision, SaveKind::Autosave, docx_with_text("crashed")).unwrap_err();
    store.set_fault(None);
}

#[test]
fn saves_on_an_old_record_do_not_delete_the_newer_history() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    let (id, [older, newer]) = two_times(tmp.path(), SaveKind::Manual);
    copy_state(&older.join("drafts"), &state.join("drafts"));
    let mut store = Store::open(&state).unwrap();
    for revision in 2..=4 {
        store.save_draft(&pid(PERSON), &id, revision, SaveKind::Manual, docx_with_text(&format!("other {revision}"))).unwrap();
    }
    drop(store);
    let all = snapshot(&state.join("contents"));
    assert_eq!(all.len(), 7);
    let store = Store::open(&state).unwrap();
    assert_eq!(snapshot(&state.join("contents")), all);
    assert_eq!(store.read_draft(&pid(PERSON), &id).unwrap().docx, docx_with_text("other 4"));
    drop(store);
    copy_state(&newer.join("drafts"), &state.join("drafts"));
    let store = Store::open(&state).unwrap();
    assert_eq!(store.read_draft(&pid(PERSON), &id).unwrap().docx, docx_with_text("text 4"));
    assert_eq!(store.read_version(&pid(PERSON), &id, 3).unwrap().docx, docx_with_text("text 3"));
}

#[test]
fn only_a_save_that_failed_for_certain_removes_its_content() {
    for (step, left) in [("meta", 1), ("audit_committing", 1), ("meta_unsynced", 2), ("meta_damaged", 2)] {
        let tmp = tempfile::tempdir().unwrap();
        let state = tmp.path().join("state");
        let mut store = make_store(tmp.path());
        let (_, id) = draft(&mut store);
        let record = std::fs::read(record_path(&state, &id)).unwrap();
        let tries = if step == "meta" { 5 } else { 1 };
        for _ in 0..tries {
            store.set_fault(Some(step));
            let result = store.save_draft(&pid(PERSON), &id, 1, SaveKind::Autosave, docx_with_text("synthetic try"));
            let expected = if step == "meta_unsynced" { Error::Unconfirmed(id) } else { Error::Unavailable };
            assert_eq!(result, Err(expected), "{step}");
        }
        store.set_fault(None);
        assert_eq!(snapshot(&state.join("contents")).len(), left, "{step}");
        if step == "meta_damaged" {
            std::fs::write(record_path(&state, &id), record).unwrap();
        }
        let revision = if step == "meta_unsynced" { 2 } else { 1 };
        store.save_draft(&pid(PERSON), &id, revision, SaveKind::Manual, good_docx()).unwrap();
        assert_eq!(store.read_draft(&pid(PERSON), &id).unwrap().docx, good_docx());
        assert!(store.read_version(&pid(PERSON), &id, 1).is_ok());
    }
}

#[test]
fn a_delete_on_an_old_record_does_not_take_real_saves_as_failed() {
    // The number of attempts must not matter: a crash before the content leaves an attempt without a file.
    for (old_audit, crashes) in [(false, false), (true, false), (false, true)] {
        let tmp = tempfile::tempdir().unwrap();
        let state = tmp.path().join("state");
        let clock: Clock = Arc::new(Mutex::new(Utc::now()));
        let mut store = open_at(&state, &clock);
        let (_, id) = draft(&mut store);
        if crashes {
            store.set_fault(Some("content"));
            for _ in 0..3 {
                store.save_draft(&pid(PERSON), &id, 1, SaveKind::Manual, good_docx()).unwrap_err();
            }
            store.set_fault(None);
        }
        drop(store);
        let older = tmp.path().join("older");
        copy_state(&state, &older);
        let mut store = open_at(&state, &clock);
        store.save_draft(&pid(PERSON), &id, 1, SaveKind::Manual, docx_with_text("real 2")).unwrap();
        // The final event of this save is lost, but its text is real.
        store.set_fault(Some("audit_final"));
        store.save_draft(&pid(PERSON), &id, 2, SaveKind::Manual, docx_with_text("real 3")).unwrap();
        store.set_fault(None);
        drop(store);
        let newer = std::fs::read(record_path(&state, &id)).unwrap();
        copy_state(&older.join("drafts"), &state.join("drafts"));
        if old_audit {
            copy_state(&older.join("audit"), &state.join("audit"));
        }
        let mut store = open_at(&state, &clock);
        store.delete_draft(&pid(PERSON), &id).unwrap();
        assert_eq!(unfinished(&state, &id), 0);
        pass_days(&mut store, &clock, 35);
        assert_eq!(snapshot(&state.join("contents")).len(), 3);
        std::fs::write(record_path(&state, &id), newer).unwrap();
        assert_eq!(store.read_draft(&pid(PERSON), &id).unwrap().docx, docx_with_text("real 3"));
        assert_eq!(store.read_version(&pid(PERSON), &id, 2).unwrap().docx, docx_with_text("real 2"));
    }
}

#[test]
fn an_unconfirmed_save_is_not_proven_failed() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    let clock: Clock = Arc::new(Mutex::new(Utc::now()));
    let mut store = open_at(&state, &clock);
    let (_, id) = draft(&mut store);
    let old = std::fs::read(record_path(&state, &id)).unwrap();
    store.set_fault(Some("meta_unsynced"));
    assert_eq!(store.save_draft(&pid(PERSON), &id, 1, SaveKind::Manual, good_docx()), Err(Error::Unconfirmed(id)));
    store.set_fault(None);
    // The disk lost the rename.
    std::fs::write(record_path(&state, &id), old).unwrap();
    store.delete_draft(&pid(PERSON), &id).unwrap();
    pass_days(&mut store, &clock, 35);
    assert_eq!(snapshot(&state.join("contents")).len(), 2);
    assert_eq!(draft_count(&store), 1);
}

#[test]
fn a_delete_works_with_a_damaged_audit_log_but_proves_nothing() {
    for damaged in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let state = tmp.path().join("state");
        let clock: Clock = Arc::new(Mutex::new(Utc::now()));
        let mut store = open_at(&state, &clock);
        let (_, id) = draft(&mut store);
        crashed_save(&mut store, &id, 1);
        if damaged {
            std::fs::write(state.join("audit/0000009999.log"), [0, 0, 0, 40].into_iter().chain([7; 80]).collect::<Vec<u8>>()).unwrap();
        }
        store.delete_draft(&pid(PERSON), &id).unwrap();
        assert_eq!(unfinished(&state, &id), usize::from(!damaged));
        pass_days(&mut store, &clock, 31);
        assert_eq!(draft_count(&store), usize::from(damaged));
        assert_eq!(snapshot(&state.join("contents")).len(), if damaged { 2 } else { 0 });
    }
}

#[test]
fn a_lost_failed_file_does_not_stop_the_purge() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    let clock: Clock = Arc::new(Mutex::new(Utc::now()));
    let mut store = open_at(&state, &clock);
    let (_, id) = draft(&mut store);
    crashed_save(&mut store, &id, 1);
    crashed_save(&mut store, &id, 1);
    store.delete_draft(&pid(PERSON), &id).unwrap();
    // With a clock that stands still, the second attempt has another name and is not proven.
    assert_eq!(unfinished(&state, &id), 0);
    store.recover_draft(&pid(PERSON), &id).unwrap();
    let of_two = snapshot(&state.join("contents")).into_iter().map(|(path, _)| path).filter(|p| p.to_str().unwrap().contains(&format!("{id}-2-")));
    of_two.for_each(|path| std::fs::remove_file(path).unwrap());
    for _ in 0..2 {
        *clock.lock().unwrap() += Duration::seconds(1);
        crashed_save(&mut store, &id, 1);
    }
    store.delete_draft(&pid(PERSON), &id).unwrap();
    assert_eq!(unfinished(&state, &id), 2);
    let failed = snapshot(&state.join("contents")).into_iter().map(|(path, _)| path).find(|p| p.to_str().unwrap().contains(&format!("{id}-2-")));
    std::fs::remove_file(failed.unwrap()).unwrap();
    pass_days(&mut store, &clock, 31);
    assert_eq!(draft_count(&store), 0);
    assert!(snapshot(&state.join("contents")).is_empty());
}

#[test]
fn too_many_failed_files_for_the_record_are_not_recorded() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    let start = Utc::now();
    let clock: Clock = Arc::new(Mutex::new(start));
    let mut store = open_at(&state, &clock);
    let (_, id) = draft(&mut store);
    for n in 1..=900 {
        *clock.lock().unwrap() = start + Duration::seconds(n);
        crashed_save(&mut store, &id, 1);
        if n == 700 {
            store.delete_draft(&pid(PERSON), &id).unwrap();
            assert_eq!(unfinished(&state, &id), 700);
            store.recover_draft(&pid(PERSON), &id).unwrap();
        }
    }
    store.delete_draft(&pid(PERSON), &id).unwrap();
    assert_eq!(unfinished(&state, &id), 0);
    pass_days(&mut store, &clock, 31);
    assert_eq!(draft_count(&store), 1);
}

#[test]
fn a_save_while_the_clock_was_ahead_does_not_delay_the_purge() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    let right = Utc::now();
    let clock: Clock = Arc::new(Mutex::new(right + Duration::days(365)));
    let mut store = open_at(&state, &clock);
    let (proceeding, id) = draft(&mut store);
    store.save_draft(&pid(PERSON), &id, 1, SaveKind::Manual, good_docx()).unwrap();
    *clock.lock().unwrap() = right;
    store.delete_draft(&pid(PERSON), &id).unwrap();
    store.delete_proceeding(&pid(PERSON), &proceeding).unwrap();
    let left = |store: &Store| (draft_count(store), store.list_proceedings(&pid(PERSON), &pid(OWNER)).unwrap().entries.len());
    pass_days(&mut store, &clock, 29);
    assert_eq!(left(&store), (1, 1));
    pass_days(&mut store, &clock, 1);
    assert_eq!(left(&store), (0, 0));
}

#[test]
fn a_delete_during_a_short_clock_error_is_not_purged_early() {
    // One delete at a time: each kind must show the wrong clock by itself.
    for (kind, after) in [("draft", (0, 1)), ("proceeding", (1, 0))] {
        let tmp = tempfile::tempdir().unwrap();
        let state = tmp.path().join("state");
        let right = Utc::now();
        let clock: Clock = Arc::new(Mutex::new(right));
        let mut store = open_at(&state, &clock);
        let (proceeding, id) = draft(&mut store);
        pass_days(&mut store, &clock, 40);
        // The clock is wrong only between two passes, so no pass sees it.
        *clock.lock().unwrap() = right - Duration::days(300);
        if kind == "draft" { store.delete_draft(&pid(PERSON), &id) } else { store.delete_proceeding(&pid(PERSON), &proceeding) }.unwrap();
        *clock.lock().unwrap() = right + Duration::days(40);
        let left = |store: &Store| (draft_count(store), store.list_proceedings(&pid(PERSON), &pid(OWNER)).unwrap().entries.len());
        pass_days(&mut store, &clock, 30);
        assert_eq!(left(&store), (1, 1), "{kind}");
        pass_days(&mut store, &clock, 1);
        assert_eq!(left(&store), after, "{kind}");
    }
}

#[test]
fn a_small_clock_step_back_keeps_trust_and_a_larger_one_does_not() {
    for (step, purged) in [(Duration::milliseconds(5), true), (Duration::minutes(5), true), (Duration::minutes(6), false)] {
        let tmp = tempfile::tempdir().unwrap();
        let state = tmp.path().join("state");
        let clock: Clock = Arc::new(Mutex::new(Utc::now()));
        let mut store = open_at(&state, &clock);
        let (_, id) = draft(&mut store);
        store.delete_draft(&pid(PERSON), &id).unwrap();
        for period in 1..=3 {
            pass_days(&mut store, &clock, 29);
            *clock.lock().unwrap() -= step;
            store.purge_expired().unwrap();
            assert_eq!(draft_count(&store), usize::from(!purged || period == 1), "{step}, period {period}");
        }
    }
}

#[test]
fn small_clock_steps_back_are_added_up() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    let clock: Clock = Arc::new(Mutex::new(Utc::now()));
    let mut store = open_at(&state, &clock);
    let (_, id) = draft(&mut store);
    store.delete_draft(&pid(PERSON), &id).unwrap();
    pass_days(&mut store, &clock, 29);
    for _ in 0..2 {
        *clock.lock().unwrap() -= Duration::minutes(4);
        store.purge_expired().unwrap();
    }
    pass_days(&mut store, &clock, 2);
    assert_eq!(draft_count(&store), 1, "eight minutes back is no small step");
}
