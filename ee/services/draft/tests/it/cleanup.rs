//! Synthetic cleanup regressions: foreign names and damaged record filenames.
use super::*;

#[test]
fn cleanup_preserves_noncanonical_content_names() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let proceeding = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let kept = make_draft(&mut store, &proceeding, &slug);
    let expected = store.read_draft(&pid(PERSON), &kept).unwrap().docx;
    // Only the content of a draft that is known to be gone is cleaned.
    let doc = store.release().documents.iter().find(|d| d.template.slug == slug).unwrap().clone();
    store.set_fault(Some("after_content"));
    store.create_draft(&pid(OWNER), &pid(PERSON), Some(&proceeding), &slug, details_for(&doc), kept_for(&doc)).unwrap_err();
    let id = store.audit_log().unwrap().events.last().unwrap().record_id;
    drop(store);
    let state = tmp.path().join("state");
    let contents = state.join("contents");
    let foreign = [contents.join(format!("{id}-+7-{}.content", pid(PERSON2))), contents.join(format!("{id}-007-{}.content", pid(PERSON2)))];
    for path in &foreign {
        std::fs::write(path, b"synthetic foreign file").unwrap();
    }
    let orphan = contents.join(format!("{id}-1-{}.content", pid(PERSON2)));
    std::fs::write(&orphan, b"synthetic orphan").unwrap();
    let store = Store::open(&state).unwrap();
    for path in &foreign {
        assert_eq!(std::fs::read(path).unwrap(), b"synthetic foreign file");
    }
    assert!(!orphan.exists());
    assert_eq!(snapshot(&contents).len(), 3);
    assert_eq!(store.read_draft(&pid(PERSON), &kept).unwrap().docx, expected);
}

#[test]
fn invalid_meta_filename_blocks_all_cleanup_until_repaired() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let proceeding = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let healthy = make_draft(&mut store, &proceeding, &slug);
    let renamed = make_draft(&mut store, &proceeding, &slug);
    let expected = store.read_draft(&pid(PERSON), &renamed).unwrap().docx;
    drop(store);
    let state = tmp.path().join("state");
    let original = state.join("drafts").join(format!("{renamed}.meta"));
    let damaged_name = state.join("drafts/corrupted.meta");
    std::fs::rename(&original, &damaged_name).unwrap();
    let orphan = state.join("contents").join(format!("{healthy}-1-{}.content", pid(PERSON2)));
    std::fs::write(&orphan, b"synthetic orphan").unwrap();
    let before = snapshot(&state.join("contents"));
    let mut leftovers = Vec::new();
    for sub in ["", "drafts", "contents", "proceedings", "audit", "state"] {
        let path = state.join(sub).join(".tmp-synthetic-review");
        std::fs::write(&path, b"synthetic unfinished write").unwrap();
        leftovers.push(path);
    }
    if let Ok(reopened) = Store::open(&state) {
        assert!(reopened.read_draft(&pid(PERSON), &healthy).is_ok());
        assert!(reopened.list_drafts(&pid(PERSON), &pid(OWNER)).unwrap().entries.iter().any(|entry| entry.id == healthy));
        drop(reopened);
    }
    for (path, bytes) in before {
        assert_eq!(std::fs::read(path).unwrap(), bytes, "one damaged name must stop all orphan deletion");
    }
    for path in &leftovers {
        assert_eq!(std::fs::read(path).unwrap(), b"synthetic unfinished write");
    }
    std::fs::rename(damaged_name, original).unwrap();
    let store = Store::open(&state).unwrap();
    assert_eq!(store.read_draft(&pid(PERSON), &renamed).unwrap().docx, expected);
    assert!(store.read_draft(&pid(PERSON), &healthy).is_ok());
    assert!(orphan.exists());
    for path in leftovers {
        assert!(!path.exists());
    }
}
