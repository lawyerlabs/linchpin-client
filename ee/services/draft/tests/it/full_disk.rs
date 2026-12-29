//! Saves on a disk that is really full (ADR 0026, criterion 8). Synthetic data only.
//!
//! The disk is a small tmpfs in the test's own mount namespace, so it has no effect outside.
use super::*;
use linchpin_draft_service::{AuditAction, AuditResult};
use std::os::unix::fs::OpenOptionsExt as _;
use std::process::Command;

const INSIDE: &str = "DRAFT_SMALL_DISK";
const BLOCK: usize = 4096;

/// Runs one test of this file again, with a full disk of its own for temporary files.
/// GitHub's runners do not permit a mount without `sudo`.
fn on_a_small_disk(test: &str, inside: fn()) {
    if std::env::var_os(INSIDE).is_some() {
        return inside();
    }
    let dir = tempfile::tempdir().unwrap();
    let ways: [&[&str]; 2] = [&["unshare", "--user", "--map-root-user", "--mount"], &["sudo", "-n", "unshare", "--mount"]];
    let way = ways.into_iter().find(|way| {
        let mount = Command::new(way[0]).args(&way[1..]).args(["mount", "-t", "tmpfs", "none"]).arg(dir.path()).output();
        mount.is_ok_and(|output| output.status.success())
    });
    let way = way.expect("this test needs `unshare` with user namespaces, or `sudo` without a password");
    let output = Command::new(way[0])
        .args(&way[1..])
        .args([
            "sh",
            "-ec",
            "mount -t tmpfs -o size=4m,mode=700 none \"$1\"; TMPDIR=\"$1\" DRAFT_SMALL_DISK=1 exec \"$2\" --exact \"$3\" --nocapture",
            "sh",
        ])
        .arg(dir.path())
        .arg(std::env::current_exe().unwrap())
        .arg(format!("full_disk::{test}"))
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&[output.stdout, output.stderr].concat()).into_owned();
    assert!(output.status.success() && text.contains("1 passed"), "{text}");
}

/// A file that takes all the space but `blocks` blocks. Dropping it gives the space back.
struct Ballast(PathBuf);

impl Ballast {
    fn leave(dir: &Path, blocks: u64) -> Self {
        let path = dir.join("ballast");
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path).unwrap();
        let mut size = 0;
        let error = loop {
            match file.write(&[1; BLOCK]) {
                Ok(n) => size += n as u64,
                Err(error) => break error,
            }
        };
        assert_eq!(error.kind(), std::io::ErrorKind::StorageFull);
        file.set_len(size - blocks * BLOCK as u64).unwrap();
        Self(path)
    }
}

impl Drop for Ballast {
    fn drop(&mut self) {
        std::fs::remove_file(&self.0).unwrap();
    }
}

/// A document of several blocks that compression does not make small.
fn long_docx(mark: u64) -> Vec<u8> {
    let mut x = mark.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    let text = (0..1500).map(|_| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        format!("{x:016x}")
    });
    docx_with_text(&text.collect::<String>())
}

/// Everything that staff can read, without a new audit event for each part.
fn readable(store: &Store, proc: &Id) -> Vec<String> {
    let person = pid(PERSON);
    let drafts = store.list_drafts(&person, &pid(OWNER)).unwrap();
    let proceedings = store.list_proceedings(&person, &pid(OWNER)).unwrap();
    assert!(drafts.damaged.is_empty() && drafts.unavailable.is_empty());
    assert!(proceedings.damaged.is_empty() && proceedings.unavailable.is_empty());
    let mut out = vec![format!("{} proceedings, {:?}", proceedings.entries.len(), store.read_proceeding(&person, proc).unwrap().values)];
    for draft in drafts.entries.iter().filter(|draft| draft.deleted_at.is_none()) {
        let now = store.read_draft(&person, &draft.id).unwrap();
        out.push(format!("{} {} {:?}", draft.id, now.summary.revision, now.docx));
        for version in &draft.versions {
            out.push(format!("{} {version} {:?}", draft.id, store.read_version(&person, &draft.id, *version).unwrap().docx));
        }
    }
    out
}

fn files(dir: &Path, sub: &str) -> usize {
    std::fs::read_dir(dir.join("state").join(sub)).unwrap().count()
}

/// Does one change with 0, 1, 2 and more free blocks, until it succeeds. Each failure must be an
/// error, and must leave everything as it was. Returns the audited actions of the failed changes.
#[track_caller]
fn until_it_fits(dir: &Path, proc: &Id, change: &dyn Fn(&mut Store, u64) -> Result<(), Error>) -> Vec<Vec<AuditResult>> {
    let mut failures = Vec::new();
    for blocks in 0..64 {
        let mut store = make_store(dir);
        let before = (readable(&store, proc), files(dir, "contents"));
        let events = store.audit_log().unwrap().events.len();
        let full = Ballast::leave(dir, blocks);
        let result = change(&mut store, blocks);
        // A read on the full disk gives the good text or an error.
        let read = store.read_proceeding(&pid(PERSON), proc);
        assert!(matches!(read, Ok(_) | Err(Error::Unavailable)), "{blocks}");
        drop(store);
        // A start on the full disk loses nothing.
        let started = Store::open(&dir.join("state"));
        assert!(matches!(started, Ok(_) | Err(Error::Unavailable)), "{blocks}");
        if blocks == 0 {
            // Its audit log needs a new file, so the change stops before its first step.
            assert_eq!(change(&mut started.unwrap(), blocks), Err(Error::Unavailable));
        } else {
            drop(started);
        }
        drop(full);

        let store = make_store(dir);
        let log = store.audit_log().unwrap();
        assert!(log.damaged.is_empty(), "{blocks}: {:?}", log.damaged);
        let after = (readable(&store, proc), files(dir, "contents"));
        if result == Ok(()) {
            assert_ne!(after.0, before.0, "{blocks}: a save that is reported is there");
            return failures;
        }
        assert_eq!(result, Err(Error::Unavailable), "{blocks}");
        assert!(after == before, "{blocks}: a failed change left a trace");
        let steps = log.events[events..].iter();
        let steps: Vec<_> =
            steps.filter(|e| !matches!(e.action, AuditAction::Read | AuditAction::List | AuditAction::Purge)).map(|e| e.result).collect();
        assert!(!steps.contains(&AuditResult::Ok), "{blocks}: {steps:?}");
        assert_eq!(steps.iter().filter(|step| **step == AuditResult::Started).count(), 1, "{blocks}: {steps:?}");
        failures.push(steps);
    }
    panic!("the change never succeeded");
}

#[test]
fn a_full_disk_keeps_the_last_good_version_and_never_reports_a_save() {
    on_a_small_disk("a_full_disk_keeps_the_last_good_version_and_never_reports_a_save", || {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let person = pid(PERSON);
        let mut store = make_store(dir);
        let proc = make_proc(&mut store, OWNER);
        let slug = first_slug(&store);
        let id = make_draft(&mut store, &proc, &slug);
        let doc = store.release().documents.iter().find(|d| d.template.slug == slug).unwrap().clone();
        store.save_draft(&person, &id, 1, SaveKind::Manual, long_docx(1)).unwrap();
        drop(store);

        let save = |kind| {
            move |store: &mut Store, blocks: u64| {
                let revision = 2 + u64::from(kind == SaveKind::Autosave);
                store.save_draft(&person, &id, revision, kind, long_docx(100 + blocks)).map(|_| ())
            }
        };
        let failed = until_it_fits(dir, &proc, &save(SaveKind::Manual));
        // The disk was full in the document, and in the record after it.
        assert!(failed.iter().any(|steps| !steps.contains(&AuditResult::Committing)), "{failed:?}");
        assert!(failed.iter().any(|steps| steps.contains(&AuditResult::Committing)), "{failed:?}");
        assert!(!until_it_fits(dir, &proc, &save(SaveKind::Autosave)).is_empty());

        let create =
            |store: &mut Store, _| store.create_draft(&pid(OWNER), &person, Some(&proc), &slug, details_for(&doc), kept_for(&doc)).map(|_| ());
        assert!(!until_it_fits(dir, &proc, &create).is_empty());
        let create = |store: &mut Store, _| store.create_proceeding(&pid(OWNER), &person, proceeding_fixture()).map(|_| ());
        assert!(!until_it_fits(dir, &proc, &create).is_empty());
        let mut changed = proceeding_fixture();
        let name = changed.iter().find(|(_, value)| value.is_string()).unwrap().0.clone();
        changed.insert(name, "Changed".into());
        let save = |store: &mut Store, _| store.save_proceeding(&person, &proc, 1, changed.clone()).map(|_| ());
        assert!(!until_it_fits(dir, &proc, &save).is_empty());
        assert!(!until_it_fits(dir, &proc, &|store, _| store.delete_draft(&person, &id)).is_empty());
        assert!(!until_it_fits(dir, &proc, &|store, _| store.recover_draft(&person, &id)).is_empty());
    });
}

#[test]
fn a_new_service_on_a_full_disk_does_not_start_and_starts_later() {
    on_a_small_disk("a_new_service_on_a_full_disk_does_not_start_and_starts_later", || {
        let tmp = tempfile::tempdir().unwrap();
        let full = Ballast::leave(tmp.path(), 0);
        // A short key file could never open a document again.
        assert!(matches!(Store::open(&tmp.path().join("state")), Err(Error::Unavailable)));
        assert!(!tmp.path().join("state").join("key").exists());
        drop(full);
        let mut store = make_store(tmp.path());
        make_proc(&mut store, OWNER);
    });
}
