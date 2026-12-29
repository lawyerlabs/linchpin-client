//! The link between a draft and its proceeding (ADR 0026, decision 6).

use linchpin_draft_service::{AuditAction, AuditResult, LinkedProceeding, ProceedingLink};

use super::*;

fn link(id: Id, revision: u64) -> ProceedingLink {
    ProceedingLink { id, revision }
}

/// A proceeding with another place, to tell its values apart.
fn at_place(place: &str) -> Values {
    let mut values = proceeding_fixture();
    values.insert("court_location".into(), serde_json::json!(place));
    values
}

fn linked(store: &Store, id: &Id) -> Option<LinkedProceeding> {
    store.read_draft(&pid(PERSON), id).unwrap().summary.proceeding
}

fn place(store: &Store, id: &Id) -> Value {
    store.read_draft(&pid(PERSON), id).unwrap().proceeding.get("court_location").cloned().unwrap_or_default()
}

fn apply_link(store: &mut Store, id: &Id, expected: u64, to: ProceedingLink) -> Result<u64, Error> {
    let current = store.read_draft(&pid(PERSON), id)?;
    // The caller cannot choose the values: those of the proceeding replace them.
    let values = ContentValues { proceeding: at_place("Not this"), details: current.details, kept: current.kept, sources: vec![] };
    let mut job = store.apply_prepare(&pid(PERSON), id, expected, values, ValuesFrom::Proceeding(to))?;
    let rebuilt = runner().run(&mut job).map(|rebuilt| rebuilt.docx);
    store.apply_finish(job, rebuilt)
}

#[test]
fn every_document_can_start_empty_and_get_its_proceeding_later() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let proc = make_proc(&mut store, OWNER);
    let slugs: Vec<String> = store.release().offered().map(|d| d.template.slug.clone()).collect();
    for slug in slugs {
        let id = store.create_draft(&pid(OWNER), &pid(PERSON), None, &slug, Values::new(), BTreeSet::new()).unwrap();
        let empty = store.read_draft(&pid(PERSON), &id).unwrap();
        assert!(empty.proceeding.is_empty() && empty.summary.proceeding.is_none(), "{slug}");
        assert!(empty.summary.incomplete, "{slug}");

        assert_eq!(apply_link(&mut store, &id, 1, link(proc, 1)), Ok(2), "{slug}");
        let filled = store.read_draft(&pid(PERSON), &id).unwrap();
        assert_eq!(filled.proceeding, proceeding_fixture(), "{slug}");
        assert_eq!(filled.summary.proceeding, Some(LinkedProceeding { link: link(proc, 1), current: 1 }), "{slug}");
        assert!(filled.summary.missing < empty.summary.missing, "{slug}");
    }
}

#[test]
fn a_changed_proceeding_waits_until_staff_apply_or_keep_it() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let proc = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let (applied, kept) = (make_draft(&mut store, &proc, &slug), make_draft(&mut store, &proc, &slug));
    let person = pid(PERSON);
    store.save_proceeding(&person, &proc, 1, at_place("Ottawa")).unwrap();
    let changed = Some(LinkedProceeding { link: link(proc, 1), current: 2 });
    let decided = Some(LinkedProceeding { link: link(proc, 2), current: 2 });
    for id in [&applied, &kept] {
        assert_eq!((linked(&store, id), place(&store, id)), (changed, "Toronto".into()));
    }

    // Staff decide on the values that they saw, not on later ones.
    assert_eq!(apply_link(&mut store, &applied, 1, link(proc, 1)), Err(Error::Conflict));
    assert_eq!(store.keep_values(&person, &kept, 1, &link(proc, 1)), Err(Error::Conflict));

    assert_eq!(apply_link(&mut store, &applied, 1, link(proc, 2)), Ok(2));
    assert_eq!((linked(&store, &applied), place(&store, &applied)), (decided, "Ottawa".into()));

    let before = store.read_draft(&person, &kept).unwrap();
    assert_eq!(store.keep_values(&person, &kept, 1, &link(proc, 2)), Ok(()));
    let after = store.read_draft(&person, &kept).unwrap();
    assert_eq!((linked(&store, &kept), place(&store, &kept)), (decided, "Toronto".into()));
    // The open editor can still save.
    assert_eq!((after.summary.revision, after.docx), (before.summary.revision, before.docx));

    store.save_proceeding(&person, &proc, 2, at_place("London")).unwrap();
    assert_eq!(linked(&store, &kept).unwrap().current, 3, "the next change asks again");
}

#[test]
fn an_older_version_comes_back_with_its_own_link() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let (first, second) = (make_proc(&mut store, OWNER), make_proc(&mut store, OWNER));
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &first, &slug);
    let person = pid(PERSON);
    let docx = store.read_draft(&person, &id).unwrap().docx;
    assert_eq!(apply_link(&mut store, &id, 1, link(second, 1)), Ok(2));
    // A save of the text keeps the link.
    assert_eq!(store.save_draft(&person, &id, 2, SaveKind::Manual, docx.clone()), Ok(3));
    assert_eq!(linked(&store, &id).unwrap().link, link(second, 1));

    let copy = store.copy_draft(&person, &id, 1, docx, vec![]).unwrap();
    assert_eq!(linked(&store, &copy).unwrap().link, link(first, 1), "the copy has the values of revision 1");
    store.restore_version(&person, &id, 3, 1).unwrap();
    assert_eq!(linked(&store, &id).unwrap().link, link(first, 1));
}

#[test]
fn a_deleted_proceeding_leaves_its_documents_and_cannot_be_chosen() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let proc = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proc, &slug);
    let other = store.create_draft(&pid(OWNER), &pid(PERSON), None, &slug, Values::new(), BTreeSet::new()).unwrap();
    let person = pid(PERSON);
    store.delete_proceeding(&person, &proc).unwrap();
    assert_eq!((linked(&store, &id), place(&store, &id)), (None, "Toronto".into()));
    assert_eq!(store.keep_values(&person, &id, 1, &link(proc, 1)), Err(Error::NotFound));
    assert_eq!(apply_link(&mut store, &other, 1, link(proc, 1)), Err(Error::NotFound));
    store.recover_proceeding(&person, &proc).unwrap();
    assert_eq!(linked(&store, &id).unwrap().link, link(proc, 1), "a recovered proceeding has its documents");
}

#[test]
fn a_proceeding_of_another_owner_is_not_found() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let (own, other) = (make_proc(&mut store, OWNER), make_proc(&mut store, OWNER2));
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &own, &slug);
    assert_eq!(apply_link(&mut store, &id, 1, link(other, 1)), Err(Error::NotFound));
    assert_eq!(store.keep_values(&pid(PERSON), &id, 1, &link(other, 1)), Err(Error::Conflict));
    assert_eq!(linked(&store, &id).unwrap().link, link(own, 1));
}

#[test]
fn the_audit_log_names_the_proceeding_of_each_link() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let (first, second) = (make_proc(&mut store, OWNER), make_proc(&mut store, OWNER));
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &first, &slug);
    apply_link(&mut store, &id, 1, link(second, 1)).unwrap();
    store.save_proceeding(&pid(PERSON), &second, 1, at_place("Ottawa")).unwrap();
    store.keep_values(&pid(PERSON), &id, 2, &link(second, 2)).unwrap();
    let events = store.audit_log().unwrap().events;
    let linked: Vec<_> = events
        .iter()
        .filter(|e| e.record_id == id && e.result == AuditResult::Ok && e.proceeding.is_some())
        .map(|e| (e.action, e.proceeding.unwrap()))
        .collect();
    assert_eq!(linked, [(AuditAction::Create, first), (AuditAction::Apply, second), (AuditAction::Save, second)]);
}
